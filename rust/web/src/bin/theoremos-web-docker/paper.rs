//! Render one paper with the separate networkless TeX image and return its bounded output.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use std::sync::LazyLock;

const MAX_PDF_BYTES: usize = 16 * 1024 * 1024;
const MAX_OUTPUT_BYTES: u64 = 2 * MAX_PDF_BYTES as u64;
const MAX_LOG_UNITS: usize = 64 * 1024;
const INVALID_OUTPUT: &str = "paper_pdf_invalid_output";
const COMPILE_FAILED: &str = "paper_pdf_compile_failed";
static LOCATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\n)([^\n:]{1,256}):([0-9]+):").unwrap());
static DETAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|\n)(?:!\s*|(?:LaTeX|Package)[^\n]*Error:\s*)([^\n]{1,240})").unwrap()
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Paper {
    id: String,
    image: String,
    script: String,
    payload: String,
    max_run_seconds: u64,
}

fn decode(bytes: &[u8]) -> Result<Value> {
    let packet: Value = serde_json::from_slice(bytes).map_err(|_| INVALID_OUTPUT)?;
    let packet = packet.as_object().ok_or(INVALID_OUTPUT)?;
    if packet.get("ok") == Some(&Value::Bool(true))
        && let Some(encoded) = packet.get("pdf").and_then(Value::as_str)
    {
        let pdf = STANDARD.decode(encoded).map_err(|_| INVALID_OUTPUT)?;
        if pdf.len() > MAX_PDF_BYTES || !pdf.starts_with(b"%PDF-") {
            return Err("paper_pdf_missing_output");
        }
        return Ok(json!({"pdfBase64":encoded}));
    }
    let Some(log) = packet.get("log").and_then(Value::as_str) else {
        return Err(COMPILE_FAILED);
    };
    let tail_start = log
        .char_indices()
        .rev()
        .scan(0, |units, (index, ch)| {
            *units += ch.len_utf16();
            (*units <= MAX_LOG_UNITS).then_some(index)
        })
        .last()
        .unwrap_or(log.len());
    let tail = log[tail_start..].replace('\r', "");
    let location = LOCATION.captures(&tail);
    let file = location.as_ref().and_then(|v| v.get(1)).map(|v| v.as_str());
    let line = location
        .as_ref()
        .and_then(|v| v.get(2))
        .and_then(|v| v.as_str().parse::<u64>().ok())
        .filter(|line| *line < 1u64 << 53);
    let detail = DETAIL.captures(&tail);
    let detail = detail
        .as_ref()
        .and_then(|v| v.get(1))
        .map(|v| v.as_str().trim());
    Ok(json!({"error":{"code":COMPILE_FAILED,"file":file,"line":line,"detail":detail}}))
}

fn create(paper: &Paper, name: &str) -> Command {
    let mut cmd = docker();
    cmd.args([
        "create",
        "--interactive",
        "--pull=never",
        "--name",
        name,
        "--network=none",
        "--log-driver=none",
        "--read-only",
        "--user",
        "10001:10001",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--cpus=2",
        "--memory=1g",
        "--memory-swap=1g",
        "--pids-limit=128",
        "--ulimit",
        "nofile=1024:1024",
        "--env",
        "HOME=/tmp",
        "--tmpfs",
        "/work:rw,nosuid,nodev,size=67108864,uid=10001,gid=10001,mode=0700",
        "--tmpfs",
        "/tmp:rw,exec,nosuid,nodev,size=268435456,mode=1777",
        "--entrypoint",
        "sh",
        &paper.image,
        "-c",
        &paper.script,
    ]);
    cmd
}

async fn render(paper: Paper, name: &str, controls: &mut mpsc::Receiver<String>) -> Result<()> {
    send(&json!({"kind":"created"}))?;
    if control(controls).await.as_deref() != Some("start") {
        return Err("paper_pdf_cancelled");
    }
    let mut child = docker()
        .args(["start", "--attach", "--interactive", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "paper_pdf_container_failed")?;
    let mut stdin = child.stdin.take().unwrap();
    tokio::spawn(async move {
        let _ = stdin.write_all(paper.payload.as_bytes()).await;
    });
    let mut stdout = child.stdout.take().unwrap().take(MAX_OUTPUT_BYTES + 1);
    let collect = async {
        let mut bytes = Vec::new();
        stdout
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "paper_pdf_container_failed")?;
        if bytes.len() as u64 > MAX_OUTPUT_BYTES {
            return Err("paper_pdf_output_too_large");
        }
        let status = child
            .wait()
            .await
            .map_err(|_| "paper_pdf_container_failed")?;
        if !status.success() {
            return Err(COMPILE_FAILED);
        }
        send(&json!({"kind":"value","value":decode(&bytes)?}))
    };
    tokio::select! {
        result=tokio::time::timeout(Duration::from_secs(paper.max_run_seconds),collect) => {
            result.map_err(|_|"paper_pdf_timeout")?
        }
        _=control(controls) => Err("paper_pdf_cancelled"),
    }
}

pub(super) async fn run() -> Result<()> {
    let (paper, mut controls) = launch::<Paper>()?;
    let name = format!("theoremos-paper-{}", run_id(&paper.id)?);
    if paper.image.is_empty() || paper.image.starts_with('-') {
        return Err("paper_pdf_container_failed");
    }
    let result = if ok(create(&paper, &name), 30).await {
        render(paper, &name, &mut controls).await
    } else {
        Err("paper_pdf_container_failed")
    };
    remove(&name).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_pdf_bytes_before_returning_them() {
        let compile = |bytes: &[u8]| {
            let encoded = STANDARD.encode(bytes);
            let job = json!({"ok":true,"pdf":encoded});
            (decode(job.to_string().as_bytes()), encoded)
        };
        let (result, encoded) = compile(b"%PDF-1.5\nopaque PDF bytes");
        assert_eq!(result.unwrap(), json!({"pdfBase64":encoded}));
        for invalid in [b"".as_slice(), b"no PDF here"] {
            assert_eq!(compile(invalid).0, Err("paper_pdf_missing_output"));
        }
        let mut over_limit = vec![0; MAX_PDF_BYTES + 1];
        over_limit[..5].copy_from_slice(b"%PDF-");
        assert_eq!(compile(&over_limit).0, Err("paper_pdf_missing_output"));
    }

    #[test]
    fn rejects_invalid_container_packets() {
        for invalid in [
            b"not JSON".as_slice(),
            b"[]",
            br#"{"ok":true,"pdf":"%%bad%%"}"#,
        ] {
            assert_eq!(decode(invalid), Err(INVALID_OUTPUT));
        }
        assert_eq!(decode(br#"{"ok":false}"#), Err(COMPILE_FAILED));
    }

    #[test]
    fn exports_the_latex_diagnostic_without_the_full_log() {
        let log = "/old.tex:10: private discarded line\n".to_owned()
            + &"😀".repeat(MAX_LOG_UNITS / 2)
            + "\r\n/work/main.tex:27: details\r\n! Undefined control sequence.\r\nother log lines\n";
        assert_eq!(
            decode(json!({"ok":false,"log":log}).to_string().as_bytes()).unwrap(),
            json!({"error":{"code":COMPILE_FAILED,"detail":"Undefined control sequence.","file":"/work/main.tex","line":27}}),
        );
        assert_eq!(
            decode(br#"{"ok":false,"log":"Package sample Error: Bad option."}"#).unwrap(),
            json!({"error":{"code":COMPILE_FAILED,"detail":"Bad option.","file":null,"line":null}}),
        );
    }
}
