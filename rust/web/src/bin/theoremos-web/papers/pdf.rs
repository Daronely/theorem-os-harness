//! Admission and supervision for the isolated paper compiler.
use super::super::{Resp, error};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::{io::ErrorKind, path::PathBuf, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Semaphore, oneshot, watch},
    time::timeout,
};

const CONCURRENCY: usize = 2;
const MAX_SOURCE_BYTES: usize = 512 * 1024;
const MAX_PDF_BYTES: usize = 16 * 1024 * 1024;
const MAX_FRAME_BYTES: u64 = (MAX_PDF_BYTES.div_ceil(3) * 4 + 1024) as u64;
const MAX_RUN_SECONDS: u64 = 120;
// The helper allows 30 seconds for Docker creation and 15 seconds for removal.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(170);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(50);

const SCRIPT: &str = r#"set -eu
python3 -c 'import json,pathlib,sys; p=json.load(sys.stdin); pathlib.Path("/work/template.tex").write_text(p["template"],encoding="utf-8"); pathlib.Path("/work/main.tex").write_text(p["main"],encoding="utf-8")'
if latexmk -pdfxe -xelatex -no-shell-escape -interaction=nonstopmode -halt-on-error -file-line-error -outdir=/work /work/template.tex >/work/latexmk.log 2>&1; then
  python3 -c 'import base64,json,pathlib; p=pathlib.Path("/work/template.pdf"); print(json.dumps({"ok":True,"pdf":base64.b64encode(p.read_bytes()).decode("ascii")}))'
else
  python3 -c 'import json,pathlib; p=pathlib.Path("/work/latexmk.log"); print(json.dumps({"ok":False,"log":p.read_text(encoding="utf-8",errors="replace")[-65536:]}))'
fi
"#;

#[derive(Clone)]
pub(crate) struct Pdf {
    helper: PathBuf,
    image: String,
    slots: Arc<Semaphore>,
    closing: watch::Sender<bool>,
}

#[derive(Debug)]
pub(crate) struct PdfError {
    status: u16,
    message: String,
}

impl PdfError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    fn from_code(code: &str) -> Self {
        match code {
            "paper_pdf_busy" => Self::new(429, "PDF 编译任务较多，请稍后重试。"),
            "paper_pdf_runtime_unavailable" => Self::new(503, "PDF 编译环境尚未配置。"),
            "paper_pdf_timeout" => Self::new(504, "PDF 编译超时，请稍后重试。"),
            "paper_pdf_source_too_large" => Self::new(413, "论文源稿过大。"),
            "paper_pdf_output_too_large" => Self::new(413, "PDF 编译产物过大。"),
            "paper_pdf_cancelled" => Self::new(499, "PDF 编译已取消。"),
            "paper_pdf_container_failed" => Self::new(503, "PDF 编译容器不可用。"),
            "paper_pdf_missing_output" => Self::new(422, "PDF 编译未生成产物。"),
            "paper_pdf_compile_failed" => Diagnostic::default().into_error(),
            _ => Self::new(502, "PDF 编译结果无效。"),
        }
    }

    pub(crate) fn response(self) -> Resp {
        error(self.status, &self.message)
    }
}

#[derive(Default, Deserialize)]
struct Diagnostic {
    code: String,
    file: Option<String>,
    line: Option<u64>,
    detail: Option<String>,
}

impl Diagnostic {
    fn into_error(self) -> PdfError {
        let location = match (self.file, self.line) {
            (Some(file), Some(line)) => format!("（{file}:{line}）"),
            _ => String::new(),
        };
        let detail = self.detail.filter(|detail| !detail.is_empty()).map_or_else(
            || "请检查 LaTeX 源码。".into(),
            |detail| format!(" {detail}"),
        );
        PdfError::new(422, format!("PDF 编译失败{location}。{detail}"))
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Frame {
    Created,
    Value { value: Output },
    Failure { message: String },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Output {
    Pdf {
        #[serde(rename = "pdfBase64")]
        encoded: String,
    },
    Error {
        error: Diagnostic,
    },
}

type Result<T> = std::result::Result<T, PdfError>;

async fn frame(lines: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> Result<Frame> {
    let mut line = Vec::new();
    let len = lines
        .take(MAX_FRAME_BYTES + 1)
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| PdfError::from_code("paper_pdf_container_failed"))?;
    if len as u64 > MAX_FRAME_BYTES {
        return Err(PdfError::from_code("paper_pdf_output_too_large"));
    }
    if len == 0 {
        return Err(PdfError::from_code("paper_pdf_container_failed"));
    }
    if line.last() == Some(&b'\n')
        && let Ok(value) = serde_json::from_slice(&line)
    {
        return Ok(value);
    }
    Err(PdfError::from_code("paper_pdf_invalid_output"))
}

impl Pdf {
    pub(crate) fn new(helper: PathBuf, image: String) -> Self {
        Self {
            helper,
            image,
            slots: Arc::new(Semaphore::new(CONCURRENCY)),
            closing: watch::channel(false).0,
        }
    }

    pub(crate) async fn close(&self) {
        self.closing.send_replace(true);
        // Every in-flight task keeps its permit until the Docker helper exits.
        let _permits = self.slots.acquire_many(CONCURRENCY as u32).await;
    }

    pub(crate) async fn compile(&self, template: &str, main: &str) -> Result<Vec<u8>> {
        if template.len().saturating_add(main.len()) > MAX_SOURCE_BYTES {
            return Err(PdfError::from_code("paper_pdf_source_too_large"));
        }
        let permit = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| PdfError::from_code("paper_pdf_busy"))?;
        if *self.closing.borrow() {
            return Err(PdfError::from_code("paper_pdf_cancelled"));
        }
        let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
            .map_err(|_| PdfError::from_code("paper_pdf_runtime_unavailable"))?;
        let payload = json!({ "template": template, "main": main }).to_string();
        let request = json!({
            "id": id.trim(),
            "image": self.image,
            "script": SCRIPT,
            "payload": payload,
            "maxRunSeconds": MAX_RUN_SECONDS,
        });
        let job = self.clone();
        let (mut response, result) = oneshot::channel();
        tokio::spawn(async move {
            let outcome = job.run(format!("{request}\n"), &mut response).await;
            // Keep this slot even when the HTTP request is cancelled, until Docker cleanup finishes.
            drop(permit);
            let _ = response.send(outcome);
        });
        result
            .await
            .map_err(|_| PdfError::from_code("paper_pdf_container_failed"))?
    }

    async fn run(
        &self,
        request: String,
        response: &mut oneshot::Sender<Result<Vec<u8>>>,
    ) -> Result<Vec<u8>> {
        let mut closing = self.closing.subscribe();
        let mut child = Command::new(&self.helper)
            .arg("paper")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|err| match err.kind() {
                ErrorKind::NotFound => PdfError::from_code("paper_pdf_runtime_unavailable"),
                _ => PdfError::from_code("paper_pdf_container_failed"),
            })?;
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap());
        let exchange = async {
            stdin
                .write_all(request.as_bytes())
                .await
                .map_err(|_| PdfError::from_code("paper_pdf_container_failed"))?;
            match frame(&mut lines).await? {
                Frame::Created => stdin
                    .write_all(b"start\n")
                    .await
                    .map_err(|_| PdfError::from_code("paper_pdf_container_failed"))?,
                Frame::Failure { message } => return Err(PdfError::from_code(&message)),
                Frame::Value { .. } => return Err(PdfError::from_code("paper_pdf_invalid_output")),
            }
            match frame(&mut lines).await? {
                Frame::Value {
                    value: Output::Pdf { encoded },
                } => {
                    let pdf = STANDARD
                        .decode(encoded)
                        .map_err(|_| PdfError::from_code("paper_pdf_invalid_output"))?;
                    if pdf.len() > MAX_PDF_BYTES || !pdf.starts_with(b"%PDF-") {
                        return Err(PdfError::from_code("paper_pdf_missing_output"));
                    }
                    Ok(pdf)
                }
                Frame::Value {
                    value: Output::Error { error },
                } if error.code == "paper_pdf_compile_failed" => Err(error.into_error()),
                Frame::Failure { message } => Err(PdfError::from_code(&message)),
                _ => Err(PdfError::from_code("paper_pdf_invalid_output")),
            }
        };
        let outcome = tokio::select! {
            _ = response.closed() => Err(PdfError::from_code("paper_pdf_cancelled")),
            _ = closing.wait_for(|closing| *closing) => Err(PdfError::from_code("paper_pdf_cancelled")),
            outcome = timeout(EXCHANGE_TIMEOUT, exchange) => {
                outcome.unwrap_or_else(|_| Err(PdfError::from_code("paper_pdf_timeout")))
            }
        };
        // Closing the private input signals cancellation if the helper is still rendering.
        drop(stdin);
        drop(lines);
        let status = timeout(CLEANUP_TIMEOUT, child.wait()).await;
        let pdf = outcome?;
        if status.is_ok_and(|r| r.is_ok_and(|s| s.success())) {
            Ok(pdf)
        } else {
            Err(PdfError::from_code("paper_pdf_container_failed"))
        }
    }
}
