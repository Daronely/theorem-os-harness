//! Drive a language worker over the Docker helper's private pipes.
use serde::Serialize;
use serde_json::Value;
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{self, AsyncBufRead, AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    sync::oneshot,
    time::{Instant, timeout_at},
};

const MAX_WORKER_LINE: usize = 32 * 1024 * 1024;
// A valid worker JSON line can double in size when the helper quotes it in its envelope.
const MAX_HELPER_LINE: usize = 2 * MAX_WORKER_LINE + 256;

#[derive(Serialize)]
struct Launch<'a> {
    image: &'a str,
    request: &'a Value,
}

#[derive(Clone, Copy)]
pub(super) enum Language {
    Explanation,
    Formalization,
}

impl Language {
    fn command(self) -> &'static str {
        match self {
            Self::Explanation => "explain",
            Self::Formalization => "formalize",
        }
    }
    fn cancelled(self) -> &'static str {
        match self {
            Self::Explanation => "explanation_cancelled",
            Self::Formalization => "formalization_cancelled",
        }
    }
    fn failed(self) -> &'static str {
        match self {
            Self::Explanation => "explanation_container_failed",
            Self::Formalization => "formalization_container_failed",
        }
    }
    fn missing(self) -> &'static str {
        match self {
            Self::Explanation => "explanation_worker_exited",
            Self::Formalization => "formalization_worker_exited",
        }
    }
    fn too_large(self) -> &'static str {
        match self {
            Self::Explanation => "explanation_output_too_large",
            Self::Formalization => "formalization_output_too_large",
        }
    }
    fn timeout(self) -> &'static str {
        match self {
            Self::Explanation => "explanation_timeout",
            Self::Formalization => "formalization_timeout",
        }
    }
}

async fn next_packet(
    reader: &mut (impl AsyncBufRead + Unpin),
    role: Language,
) -> Result<Option<Value>, &'static str> {
    let mut line = Vec::new();
    loop {
        let chunk = reader.fill_buf().await.map_err(|_| role.failed())?;
        if chunk.is_empty() && line.is_empty() {
            return Ok(None);
        }
        let end = chunk.iter().position(|byte| *byte == b'\n');
        let size = end.unwrap_or(chunk.len());
        if line.len() + size > MAX_HELPER_LINE {
            return Err(role.too_large());
        }
        line.extend_from_slice(&chunk[..size]);
        reader.consume(size + usize::from(end.is_some()));
        if end.is_some() || size == 0 {
            return serde_json::from_slice(&line)
                .map(Some)
                .map_err(|_| role.failed());
        }
    }
}

async fn exchange(
    stdin: &mut ChildStdin,
    stdout: &mut (impl AsyncBufRead + Unpin),
    request: &[u8],
    role: Language,
    parse: impl Fn(&str) -> Option<Value>,
    mut on_message: impl FnMut(Value),
) -> Result<(), &'static str> {
    stdin.write_all(request).await.map_err(|_| role.failed())?;
    let (mut received_value, mut received_result) = (false, false);
    let mut deadline = None;
    loop {
        let packet = match deadline {
            Some(at) => timeout_at(at, next_packet(stdout, role))
                .await
                .map_err(|_| role.timeout())?,
            None => next_packet(stdout, role).await,
        }?;
        let Some(packet) = packet else { break };
        match packet["kind"].as_str() {
            Some("created") => stdin
                .write_all(b"start\n")
                .await
                .map_err(|_| role.failed())?,
            Some("attached") => {
                deadline = packet["timeoutMs"]
                    .as_u64()
                    .filter(|ms| *ms != 0)
                    .and_then(|ms| Instant::now().checked_add(Duration::from_millis(ms)));
            }
            Some("worker") if !received_result => {
                if let Some(raw) = packet["line"].as_str() {
                    if raw.len() > MAX_WORKER_LINE {
                        return Err(role.too_large());
                    }
                    if let Some(message) = parse(raw) {
                        received_result = matches!(
                            message["type"].as_str(),
                            Some("result" | "audit-result" | "audit-error")
                        );
                        on_message(message);
                    }
                }
            }
            Some("failure") => {
                return Err(match packet["message"].as_str() {
                    Some(message) if message == role.cancelled() => role.cancelled(),
                    Some(message) if message == role.too_large() => role.too_large(),
                    Some(message) if message == role.timeout() => role.timeout(),
                    _ => role.failed(),
                });
            }
            Some("value") if packet.get("value").is_some() => {
                received_value = true;
                // The helper is removing the container. Its operation budget is settled.
                deadline = None;
            }
            _ => {}
        }
    }
    if received_value && received_result {
        Ok(())
    } else {
        Err(role.missing())
    }
}

pub(super) async fn run(
    role: Language,
    helper: &Path,
    image: &str,
    request: &Value,
    mut cancel: oneshot::Receiver<()>,
    parse: impl Fn(&str) -> Option<Value>,
    on_message: impl FnMut(Value),
) -> Result<(), &'static str> {
    if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
        return Err(role.cancelled());
    }
    let mut payload = serde_json::to_vec(&Launch { image, request }).map_err(|_| role.failed())?;
    payload.push(b'\n');
    let mut child = Command::new(helper)
        .arg(role.command())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| role.failed())?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let result = tokio::select! {
        biased;
        _ = &mut cancel => Err(role.cancelled()),
        result = exchange(&mut stdin, &mut stdout, &payload, role, parse, on_message) => result,
    };
    let (_, status) = tokio::join!(
        async {
            match result {
                Err(reason) if reason == role.timeout() => {
                    let _ = stdin.write_all(b"timeout\n").await;
                }
                Err(reason) if reason == role.cancelled() => {
                    let _ = stdin.write_all(b"cancel\n").await;
                }
                _ => {}
            }
            // EOF also cancels the operation if the protocol or the workbench closes unexpectedly.
            drop(stdin);
        },
        async {
            let _ = io::copy(&mut stdout, &mut io::sink()).await;
            child.wait().await
        }
    );
    result?;
    if status.is_ok_and(|status| status.success()) {
        Ok(())
    } else {
        Err(role.failed())
    }
}
