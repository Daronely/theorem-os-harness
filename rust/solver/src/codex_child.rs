//! Own a detached Codex app-server or its Bubblewrap launcher and confirm that its writers
//! have stopped before the host reads their proof files.
mod namespace;
use std::{
    collections::HashMap,
    io,
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
        unix::process::{CommandExt, ExitStatusExt},
    },
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use theoremos_supervision::{group, session};

#[derive(Clone, Copy)]
struct Exited {
    ticks: Option<u64>,
}

pub type NamespaceReporter = Box<dyn FnOnce(Result<serde_json::Value, String>) + Send>;

pub struct Launch<'a> {
    pub args: &'a [String],
    // Target descriptors are contiguous from 3, followed by the optional --info-fd.
    pub descriptors: &'a [i32],
    pub namespace: Option<NamespaceReporter>,
}

pub struct CodexChild {
    namespace: Option<namespace::Watch>,
    pid: u32,
    exited: Arc<(Mutex<Option<Exited>>, Condvar)>,
}
impl CodexChild {
    /// stdin and stdout belong to the caller, and are duplicated into the child.
    pub fn spawn(
        program: &str,
        env: &HashMap<String, String>,
        stdin: BorrowedFd<'_>,
        stdout: BorrowedFd<'_>,
        notify: impl FnOnce(Option<i32>, Option<i32>) + Send + 'static,
    ) -> io::Result<Self> {
        Self::launch(program, env, stdin, stdout, None, notify)
    }
    pub fn launch(
        program: &str,
        env: &HashMap<String, String>,
        stdin: BorrowedFd<'_>,
        stdout: BorrowedFd<'_>,
        launch: Option<Launch<'_>>,
        notify: impl FnOnce(Option<i32>, Option<i32>) + Send + 'static,
    ) -> io::Result<Self> {
        let mut cmd = Command::new(program);
        let mut mapped = Vec::new();
        let mut namespace = None;
        if let Some(launch) = launch {
            cmd.args(launch.args);
            let (reader, writer) = if launch.namespace.is_some() {
                let (r, w) = UnixStream::pair()?;
                (Some(r), Some(w))
            } else {
                (None, None)
            };
            let sources = launch
                .descriptors
                .iter()
                .copied()
                .chain(writer.as_ref().map(AsRawFd::as_raw_fd));
            let above = 3 + i32::try_from(sources.clone().count())
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            for source in sources {
                // Duplicate above every destination before fork so crossed or repeated sources are safe.
                let fd = unsafe { libc::fcntl(source, libc::F_DUPFD_CLOEXEC, above) };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                mapped.push(unsafe { OwnedFd::from_raw_fd(fd) });
            }
            if let (Some(reader), Some(notify)) = (reader, launch.namespace) {
                namespace = Some(namespace::Watch::open(reader, notify)?);
            }
        } else {
            cmd.args(["app-server", "--listen", "stdio://"]);
        }
        cmd.env_clear()
            .envs(env)
            .stdin(Stdio::from(stdin.as_fd().try_clone_to_owned()?))
            .stdout(Stdio::from(stdout.as_fd().try_clone_to_owned()?))
            .stderr(Stdio::null());
        let parent = std::process::id() as i32;
        let max_fd = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
        unsafe {
            cmd.pre_exec(move || {
                // The effect host may hold the run lock and scheduler socket
                // across its own exec. Only stdio belongs to the app-server.
                if libc::syscall(
                    libc::SYS_close_range,
                    3_u32,
                    u32::MAX,
                    libc::CLOSE_RANGE_CLOEXEC,
                ) < 0
                {
                    if max_fd <= 0 {
                        return Err(io::Error::last_os_error());
                    }
                    for fd in 3..max_fd as i32 {
                        if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0
                            && io::Error::last_os_error().raw_os_error() != Some(libc::EBADF)
                        {
                            return Err(io::Error::last_os_error());
                        }
                    }
                }
                for (i, source) in mapped.iter().enumerate() {
                    if libc::dup2(source.as_raw_fd(), 3 + i as i32) < 0 {
                        return Err(io::Error::last_os_error());
                    }
                }
                if libc::setsid() < 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::getppid() != parent {
                    return Err(io::Error::from_raw_os_error(libc::ECANCELED));
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        drop(cmd);
        let pid = child.id();
        let exited = Arc::new((Mutex::new(None), Condvar::new()));
        let wait = Arc::clone(&exited);
        let watch = namespace.clone();
        let monitor = thread::Builder::new()
            .name("codex-exit".into())
            .spawn(move || {
                let result = loop {
                    match child.wait() {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        value => break value.ok(),
                    }
                };
                let ticks = session::exit_ticks();
                *wait.0.lock().unwrap() = Some(Exited { ticks });
                if let Some(watch) = watch {
                    watch.reap(true);
                }
                wait.1.notify_all();
                if let Some(ticks) = ticks {
                    let _ = session::sweep(pid, ticks);
                }
                notify(
                    result.and_then(|s| s.code()),
                    result.and_then(|s| s.signal()),
                );
            });
        if let Err(e) = monitor {
            group::signal(pid, "SIGKILL", None);
            unsafe {
                libc::waitpid(pid as i32, std::ptr::null_mut(), 0);
            }
            if let Some(watch) = &namespace {
                watch.reap(true);
            }
            return Err(e);
        }
        Ok(Self {
            pid,
            exited,
            namespace,
        })
    }
    fn wait(&self, d: Duration) -> Option<Exited> {
        *self
            .exited
            .1
            .wait_timeout_while(self.exited.0.lock().unwrap(), d, |e| e.is_none())
            .unwrap()
            .0
    }
    fn sweep(&self, e: Exited) -> Option<usize> {
        e.ticks
            .and_then(|ticks| session::sweep(self.pid, ticks).ok())
    }
    pub fn stop(&self) {
        if let Some(watch) = &self.namespace {
            watch.before_stop();
        }
        let mut status = self.wait(Duration::ZERO);
        if status.is_none() {
            group::signal(self.pid, "SIGTERM", None);
            status = self.wait(Duration::from_secs(3));
        }
        if status.is_none() {
            group::signal(self.pid, "SIGKILL", None);
            status = self.wait(Duration::from_secs(1));
        }
        if let Some(e) = status {
            self.sweep(e);
        }
        if let Some(watch) = &self.namespace {
            watch.reap(status.is_some());
        }
    }
    pub fn confirm(&self) -> Result<(), &'static str> {
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let e = self.wait(Duration::ZERO);
            let group = group::probe(self.pid);
            let reason = match (e, group) {
                (_, "unavailable") => return Err("process-group-unavailable"),
                (None, _) => "process-exit-unconfirmed",
                (Some(e), "absent") => match self.sweep(e) {
                    Some(0) => match &self.namespace {
                        Some(watch) if !watch.stopped()? => {
                            watch.reap(true);
                            "process-session-active"
                        }
                        _ => return Ok(()),
                    },
                    Some(_) => "process-session-active",
                    None => return Err("process-group-unavailable"),
                },
                (Some(e), _) => {
                    self.sweep(e);
                    "process-group-active"
                }
            };
            if Instant::now() >= deadline {
                return Err(reason);
            }
            thread::sleep(Duration::from_millis(25));
        }
    }
}
impl Drop for CodexChild {
    fn drop(&mut self) {
        if let Some(e) = self.wait(Duration::ZERO) {
            self.sweep(e);
        } else {
            group::signal(self.pid, "SIGKILL", None);
        }
    }
}
