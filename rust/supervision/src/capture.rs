//! Run a detached compiler and hash both output streams even after their preview fills.
use crate::{group, namespace, session};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{net::UnixStream, process::ExitStatusExt},
    },
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{io::AsyncReadExt, process::Command};

struct Capture {
    preview: Vec<u8>,
    tail: bool,
    hash: Sha256,
}
impl Capture {
    fn new(tail: bool) -> Self {
        Self {
            preview: Vec::new(),
            tail,
            hash: Sha256::new(),
        }
    }
    fn push(&mut self, chunk: &[u8], limit: usize) {
        self.hash.update(chunk);
        if self.tail {
            let keep = limit.saturating_sub(chunk.len());
            self.preview
                .drain(..self.preview.len().saturating_sub(keep));
            self.preview
                .extend_from_slice(&chunk[chunk.len().saturating_sub(limit)..]);
            return;
        }
        let len = chunk.len().min(limit.saturating_sub(self.preview.len()));
        self.preview.extend_from_slice(&chunk[..len]);
    }
    fn finish(self, limit: usize) -> (String, String) {
        // The JS decoder leaves an incomplete final UTF-8 sequence out of a full preview.
        let bytes = if self.tail || self.preview.len() == limit {
            let mut end = self.preview.len();
            for n in 1..=3.min(end) {
                let start = self.preview.len() - n;
                if let Err(e) = std::str::from_utf8(&self.preview[start..])
                    && e.valid_up_to() == 0
                    && e.error_len().is_none()
                {
                    end = start;
                    break;
                }
            }
            &self.preview[..end]
        } else {
            &self.preview
        };
        let skip = if self.tail {
            bytes.iter().take_while(|b| **b & 0xc0 == 0x80).count()
        } else {
            0
        };
        (
            String::from_utf8_lossy(&bytes[skip..]).into_owned(),
            format!("{:x}", self.hash.finalize()),
        )
    }
}
struct Owner {
    pid: u32,
    exited: Option<u64>,
    active: bool,
    namespace: Option<Value>,
}
impl Owner {
    fn kill(&self) {
        if let Some(identity) = &self.namespace {
            namespace::reap(identity);
        }
        if !group::signal(self.pid, "SIGKILL", self.exited)
            && let Some(ticks) = session::exit_ticks()
        {
            let _ = session::sweep(self.pid, ticks);
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        if self.active {
            self.kill();
        }
    }
}
pub async fn run(
    cmd: Command,
    limit: usize,
    timeout: Option<Duration>,
    cancelled: impl Future<Output = ()>,
) -> io::Result<Value> {
    capture(cmd, limit, timeout, cancelled, None).await
}

/// Observe the complete stdout stream while retaining only bounded output previews.
pub async fn run_with_stdout(
    cmd: Command,
    limit: usize,
    timeout: Option<Duration>,
    cancelled: impl Future<Output = ()>,
    stdout: impl FnMut(&[u8]),
) -> io::Result<Value> {
    capture_preview(cmd, limit, timeout, cancelled, None, false, stdout).await
}

/// Pass an already-open mount or namespace report descriptor to the child. Keep it
/// close-on-exec in the parent, including while other threads start subprocesses.
pub fn inherit(cmd: &mut Command, fd: OwnedFd) -> i32 {
    let number = fd.as_raw_fd();
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    number
}
/// Return the --info-fd for Bubblewrap and the stream on which it reports the namespace init.
pub fn namespace_pipe(cmd: &mut Command) -> io::Result<(i32, tokio::net::UnixStream)> {
    let (reader, writer) = UnixStream::pair()?;
    reader.set_nonblocking(true)?;
    Ok((
        inherit(cmd, writer.into()),
        tokio::net::UnixStream::from_std(reader)?,
    ))
}

pub async fn capture(
    cmd: Command,
    limit: usize,
    timeout: Option<Duration>,
    cancelled: impl Future<Output = ()>,
    namespace_pipe: Option<tokio::net::UnixStream>,
) -> io::Result<Value> {
    capture_preview(
        cmd,
        limit,
        timeout,
        cancelled,
        namespace_pipe,
        false,
        |_| {},
    )
    .await
}

/// The external evaluator reports its trailing output and hashes both complete streams.
pub async fn capture_tail(
    cmd: Command,
    limit: usize,
    namespace_pipe: tokio::net::UnixStream,
) -> io::Result<Value> {
    capture_preview(
        cmd,
        limit,
        None,
        std::future::pending(),
        Some(namespace_pipe),
        true,
        |_| {},
    )
    .await
}

async fn capture_preview(
    mut cmd: Command,
    limit: usize,
    timeout: Option<Duration>,
    cancelled: impl Future<Output = ()>,
    namespace_pipe: Option<tokio::net::UnixStream>,
    tail: bool,
    mut observe_stdout: impl FnMut(&[u8]),
) -> io::Result<Value> {
    let started = Instant::now();
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    // A separate session lets cancellation also clean descendants in a different process group.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
    let mut child = cmd.spawn()?;
    drop(cmd);
    let mut owner = Owner {
        pid: child.id().unwrap(),
        exited: None,
        active: true,
        namespace: None,
    };
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (mut out_open, mut err_open) = (true, true);
    let (mut out, mut err) = (Capture::new(tail), Capture::new(tail));
    let (mut obuf, mut ebuf) = ([0; 16384], [0; 16384]);
    let deadline = async {
        if let Some(t) = timeout {
            tokio::time::sleep(t).await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::pin!(deadline, cancelled);
    let info = async {
        let mut reader = namespace_pipe?;
        let mut bytes = Vec::new();
        let mut buffer = [0; 1024];
        while bytes.len() < 8192 {
            let n = reader.read(&mut buffer).await.ok()?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buffer[..n]);
            if let Ok(info) = serde_json::from_slice(&bytes) {
                return namespace::identify(info).ok();
            }
        }
        None
    };
    let mut info_pending = true;
    tokio::pin!(info);
    let mut status = None;
    let (mut aborted, mut timed_out) = (false, false);
    let mut expire = None;
    while out_open || err_open || status.is_none() {
        let stopping = aborted || timed_out;
        let cleanup = async {
            if let Some(t) = expire {
                tokio::time::sleep_until(t).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            identity=&mut info, if info_pending=>{
                info_pending=false;
                owner.namespace=identity;
                if stopping {owner.kill();}
            }
            n=stdout.read(&mut obuf), if out_open=>{
                let n=n?;
                out_open=n>0;
                out.push(&obuf[..n],limit);
                if out_open { observe_stdout(&obuf[..n]); }
            }
            n=stderr.read(&mut ebuf), if err_open=>{let n=n?;err_open=n>0;err.push(&ebuf[..n],limit);}
            waited=child.wait(), if status.is_none()=>{status=Some(waited?);owner.exited=session::exit_ticks();if stopping{owner.kill();}}
            _=&mut deadline, if !stopping=>{timed_out=true;}
            _=&mut cancelled, if !stopping=>{aborted=true;}
            _=cleanup=>{break;}
        }
        if !stopping && (timed_out || aborted) {
            owner.kill();
            expire = Some(tokio::time::Instant::now() + Duration::from_secs(3));
        }
    }
    if aborted || timed_out {
        owner.kill();
    }
    owner.active = false;
    let sig = status.and_then(|s| s.signal()).map(|sig| match sig {
        libc::SIGKILL => "SIGKILL",
        libc::SIGTERM => "SIGTERM",
        libc::SIGABRT => "SIGABRT",
        libc::SIGINT => "SIGINT",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGBUS => "SIGBUS",
        libc::SIGHUP => "SIGHUP",
        _ => "UNKNOWN",
    });
    let (stdout, oh) = out.finish(limit);
    let (stderr, eh) = err.finish(limit);
    Ok(
        json!({"started":true,"stdout":stdout,"stderr":stderr,"stdoutSha256":oh,"stderrSha256":eh,"timedOut":timed_out,
        "aborted":aborted,"exitCode":status.and_then(|s|s.code()),"signal":sig,"durationMs":started.elapsed().as_millis() as u64}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unicode_preview_truncation_preserves_the_hash_of_the_whole_stream() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "printf 'A数学'; printf '𝕏Z' >&2"]);
        let output = run(command, 5, None, std::future::pending()).await.unwrap();
        assert_eq!(output["exitCode"], 0);
        assert_eq!(output["stdout"], "A数");
        assert_eq!(output["stderr"], "𝕏Z");
        assert_eq!(
            output["stdoutSha256"],
            format!("{:x}", Sha256::digest("A数学"))
        );
    }

    #[tokio::test]
    async fn deadline_reaps_a_descendant_holding_the_pipe_after_the_leader_exits() {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "sleep 45 & echo $!"]);
        let output = run(
            command,
            256,
            Some(Duration::from_millis(200)),
            std::future::pending(),
        )
        .await
        .unwrap();
        assert_eq!(output["timedOut"], true);
        assert_eq!(output["aborted"], false);
        let pid: u32 = output["stdout"].as_str().unwrap().trim().parse().unwrap();
        assert!(
            !session::stat(std::path::Path::new("/proc"), pid).is_ok_and(|p| session::live(&p))
        );
    }
}
