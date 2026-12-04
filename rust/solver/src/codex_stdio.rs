//! Duplex stdio for a single app-server. Writers preserve request order while
//! the reader delivers notifications and replies independently.
use std::{
    io::{self, Write},
    net::Shutdown,
    os::unix::{io::AsRawFd, net::UnixStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

pub struct CodexStdin {
    child: Option<UnixStream>,
    control: Option<UnixStream>,
    queue: Option<mpsc::Sender<Vec<u8>>>,
    closed: Arc<AtomicBool>,
}

impl CodexStdin {
    pub fn open(on_error: impl FnOnce(i32) + Send + 'static) -> io::Result<Self> {
        let (control, child) = UnixStream::pair()?;
        let mut writer = control.try_clone()?;
        let (send, receive) = mpsc::channel::<Vec<u8>>();
        let closed = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&closed);
        thread::Builder::new()
            .name("codex-stdin".into())
            .spawn(move || {
                for line in receive {
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    if let Err(error) = writer.write_all(&line) {
                        if !stopping.load(Ordering::Acquire) {
                            on_error(error.raw_os_error().unwrap_or(libc::EIO));
                        }
                        break;
                    }
                }
            })?;
        Ok(Self {
            child: Some(child),
            control: Some(control),
            queue: Some(send),
            closed,
        })
    }

    /// Pass this descriptor directly as the child's stdin. The parent releases
    /// its duplicate as soon as spawn returns.
    pub fn child_fd(&self) -> Option<i32> {
        self.child.as_ref().map(AsRawFd::as_raw_fd)
    }
    pub fn spawned(&mut self) {
        self.child.take();
    }

    pub fn write(&self, json: String) -> io::Result<()> {
        let mut bytes = json.into_bytes();
        bytes.push(b'\n');
        let queue = self
            .queue
            .as_ref()
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EPIPE))?;
        queue
            .send(bytes)
            .map_err(|_| io::Error::from_raw_os_error(libc::EPIPE))
    }

    pub fn close(&mut self) {
        self.closed.store(true, Ordering::Release);
        if let Some(socket) = self.control.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.child.take();
        self.queue.take();
    }
}
impl Drop for CodexStdin {
    fn drop(&mut self) {
        self.close();
    }
}

/// Read app-server stdout in a dedicated thread. The callback may wait for the
/// host to drain the preceding chunk, keeping a slow consumer bounded.
pub struct CodexStdout {
    child: Option<UnixStream>,
    control: Option<UnixStream>,
}
impl CodexStdout {
    pub fn open(
        mut emit: impl FnMut(io::Result<Vec<u8>>) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        use std::io::Read;
        let (control, child) = UnixStream::pair()?;
        let mut reader = control.try_clone()?;
        thread::Builder::new()
            .name("codex-stdout".into())
            .spawn(move || {
                let mut bytes = [0; 65536];
                loop {
                    match reader.read(&mut bytes) {
                        Ok(0) => {
                            emit(Ok(Vec::new()));
                            break;
                        }
                        Ok(n) => {
                            if !emit(Ok(bytes[..n].to_vec())) {
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(e) => {
                            emit(Err(e));
                            break;
                        }
                    }
                }
            })?;
        Ok(Self {
            child: Some(child),
            control: Some(control),
        })
    }
    pub fn child_fd(&self) -> Option<i32> {
        self.child.as_ref().map(AsRawFd::as_raw_fd)
    }
    pub fn spawned(&mut self) {
        self.child.take();
    }
    pub fn close(&mut self) {
        if let Some(socket) = self.control.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.child.take();
    }
}
impl Drop for CodexStdout {
    fn drop(&mut self) {
        self.close();
    }
}
