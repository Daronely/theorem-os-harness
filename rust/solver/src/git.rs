//! Byte-oriented Git execution shared by source reads, checkpoints, and integration.
use std::{
    collections::HashMap,
    io,
    os::unix::process::ExitStatusExt,
    process::{ExitStatus, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
};

#[derive(Default)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub status: Option<ExitStatus>,
    pub error: Option<io::Error>,
}

async fn capture(
    mut reader: impl AsyncRead + Unpin,
    bytes: &mut Vec<u8>,
    remaining: &AtomicUsize,
) -> io::Result<()> {
    let mut buf = vec![0_u8; 16384];
    loop {
        let n = reader.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        // The streams are joined in one task and share the output limit.
        let left = remaining.load(Ordering::Relaxed);
        let accepted = left.min(n);
        bytes.extend_from_slice(&buf[..accepted]);
        remaining.store(left - accepted, Ordering::Relaxed);
        if accepted != n {
            return Err(io::Error::from_raw_os_error(libc::ENOBUFS));
        }
    }
}

/// A zero timeout or buffer quota disables the respective limit.
pub async fn run(
    root: &str,
    args: &[String],
    environment: &HashMap<String, String>,
    input: &[u8],
    max_bytes: usize,
    timeout: Duration,
) -> Output {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .env_clear()
        .envs(environment);
    bounded(command, input, max_bytes, timeout).await
}

pub(crate) async fn bounded(
    mut command: Command,
    input: &[u8],
    max_bytes: usize,
    timeout: Duration,
) -> Output {
    let mut result = Output::default();
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            result.error = Some(error);
            return result;
        }
    };
    let pid = child.id().expect("spawned child has a PID") as i32;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let remaining = AtomicUsize::new(if max_bytes == 0 {
        usize::MAX
    } else {
        max_bytes
    });
    let communicate = async {
        tokio::try_join!(
            capture(stdout, &mut result.stdout, &remaining),
            capture(stderr, &mut result.stderr, &remaining),
            async move {
                let written = stdin.write_all(input).await;
                drop(stdin);
                match written {
                    Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                    other => other,
                }
            },
        )?;
        child.wait().await
    };
    let waited = if timeout.is_zero() {
        communicate.await
    } else {
        tokio::time::timeout(timeout, communicate)
            .await
            .unwrap_or_else(|_| Err(io::Error::from_raw_os_error(libc::ETIMEDOUT)))
    };
    match waited {
        Ok(status) => result.status = Some(status),
        Err(error) => {
            result.error = Some(error);
            // The child has not been reaped. Its group still belongs to this invocation,
            // including descendants that may continue after their parent exits.
            unsafe {
                libc::kill(-pid, libc::SIGTERM);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
            result.status = child.wait().await.ok();
        }
    }
    result
}

impl Output {
    pub fn signal(&self) -> Option<i32> {
        self.status.and_then(|s| s.signal())
    }
}
