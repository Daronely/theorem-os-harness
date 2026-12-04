use serde_json::{Value, json};
use std::{
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::net::{UnixListener, UnixStream},
    },
    process::Child,
    time::{Duration, Instant},
};

const HANDSHAKE_BYTES: usize = 4096;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Stats {
    active: usize,
    maximum: usize,
    starts: u64,
    ends: u64,
    overlap: Duration,
    overlap_started: Option<Instant>,
}

impl Stats {
    fn acquire(&mut self) {
        self.active += 1;
        self.starts += 1;
        self.maximum = self.maximum.max(self.active);
        if self.active == 2 {
            self.overlap_started = Some(Instant::now());
        }
    }

    fn release(&mut self) {
        if self.active == 2
            && let Some(start) = self.overlap_started.take()
        {
            self.overlap += start.elapsed();
        }
        self.active -= 1;
        self.ends += 1;
    }

    fn status(&self, image_bytes: u64, server_pid: u32) -> Value {
        let overlap = self.overlap
            + self
                .overlap_started
                .map_or(Duration::ZERO, |start| start.elapsed());
        json!({
            "ok": true, "publications": 1, "activeLeaseCount": self.active, "maxLeaseCount": self.maximum,
            "leaseStarts": self.starts, "leaseEnds": self.ends,
            "overlapMilliseconds": overlap.as_secs_f64() * 1000.0, "ownerReleased": false,
            "seals": 0, "imageBytes": image_bytes, "serverPid": server_pid
        })
    }
}

struct Client {
    stream: UnixStream,
    started: Instant,
    handshake: Vec<u8>,
    active: bool,
}

impl Client {
    fn readable(
        &mut self,
        token: &str,
        stats: &mut Stats,
        image_bytes: u64,
        server_pid: u32,
    ) -> io::Result<bool> {
        let mut bytes = [0; HANDSHAKE_BYTES];
        let count = match self.stream.read(&mut bytes) {
            Ok(0) => return Ok(false),
            Ok(n) => n,
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::Interrupted =>
            {
                return Ok(true);
            }
            Err(e) => return Err(e),
        };
        if self.active {
            return Ok(true);
        }
        if self.handshake.len() + count > HANDSHAKE_BYTES {
            return Ok(false);
        }
        self.handshake.extend_from_slice(&bytes[..count]);
        let Some(end) = self.handshake.iter().position(|&b| b == b'\n') else {
            return Ok(true);
        };
        let Ok(message) = serde_json::from_slice::<Value>(&self.handshake[..end]) else {
            return Ok(false);
        };
        if message["token"].as_str() != Some(token) {
            return Ok(false);
        }
        if message["action"] == "status" {
            let mut reply = stats.status(image_bytes, server_pid).to_string();
            reply.push('\n');
            self.stream.write_all(reply.as_bytes())?;
            return Ok(false);
        }
        if !message["action"].is_null() && message["action"] != "acquire" {
            return Ok(false);
        }
        self.stream.write_all(b"{\"ok\":true}\n")?;
        stats.acquire();
        self.active = true;
        self.handshake = Vec::new();
        Ok(true)
    }
}

pub(super) fn hold(
    listener: UnixListener,
    token: &str,
    image_bytes: u64,
    server: &mut Child,
    mut released: impl FnMut() -> io::Result<bool>,
) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let mut listener = Some(listener);
    let mut clients = Vec::<Client>::new();
    let mut stats = Stats::default();
    while server.try_wait()?.is_none() {
        let pollfd = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds: Vec<_> = clients
            .iter()
            .map(|c| pollfd(c.stream.as_raw_fd()))
            .collect();
        if let Some(socket) = &listener {
            fds.push(pollfd(socket.as_raw_fd()));
        }
        // Check child liveness, owner release and incomplete handshakes between waits.
        let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 100) };
        if result < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e);
        }
        if listener.is_some() && released()? {
            listener.take();
        }
        let accept = listener.is_some() && fds[clients.len()].revents != 0;
        let mut events = fds.iter();
        clients.retain_mut(|client| {
            let ready = events.next().unwrap().revents != 0;
            let keep = (client.active || listener.is_some())
                && (!ready
                    || client
                        .readable(token, &mut stats, image_bytes, server.id())
                        .unwrap_or(false))
                && (client.active || client.started.elapsed() <= HANDSHAKE_TIMEOUT);
            if !keep && client.active {
                stats.release();
            }
            keep
        });
        if accept {
            match listener.as_ref().unwrap().accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(true)?;
                    clients.push(Client {
                        stream,
                        started: Instant::now(),
                        handshake: Vec::new(),
                        active: false,
                    });
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e),
            }
        }
        if listener.is_none() && clients.is_empty() {
            return Ok(());
        }
    }
    Err(io::Error::other(
        "immutable filesystem server exited while its lease was active",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::Command,
        sync::mpsc,
        thread,
    };

    #[test]
    fn status_counts_concurrent_leases_and_owner_eof_drains_only_active_clients() {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("test.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let mut child = Command::new("sleep").arg("10").spawn().unwrap();
        let (release_tx, release_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let task = thread::spawn(move || {
            let result = hold(listener, "test", 123, &mut child, || {
                Ok(release_rx.try_recv().is_ok())
            });
            let _ = child.kill();
            child.wait().unwrap();
            done_tx.send(result).unwrap();
        });
        let connect = || {
            let s = UnixStream::connect(&socket).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            s
        };
        let exchange = |line: &[u8]| {
            let mut s = connect();
            s.write_all(line).unwrap();
            let mut reply = String::new();
            BufReader::new(&s).read_line(&mut reply).unwrap();
            (s, reply)
        };
        assert!(exchange(b"{\"token\":\"invalid\"}\n").1.is_empty());
        let (a, ok) = exchange(b"{\"token\":\"test\"}\n");
        assert_eq!(ok, "{\"ok\":true}\n");
        let (b, _) = exchange(b"{\"token\":\"test\",\"action\":\"acquire\"}\n");
        let status = || {
            serde_json::from_str::<Value>(
                &exchange(b"{\"token\":\"test\",\"action\":\"status\"}\n").1,
            )
            .unwrap()
        };
        let both = status();
        assert_eq!(both["activeLeaseCount"], 2);
        assert_eq!(both["maxLeaseCount"], 2);
        assert_eq!(both["leaseStarts"], 2);
        assert_eq!(both["imageBytes"], 123);
        drop(a);
        // The server can answer a status request before its poll loop observes the EOF.
        let deadline = Instant::now() + Duration::from_secs(2);
        let one = loop {
            let current = status();
            if current["leaseEnds"] != 0 || Instant::now() >= deadline {
                break current;
            }
            thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(one["leaseEnds"], 1);
        assert_eq!(one["activeLeaseCount"], 1);
        assert!(one["overlapMilliseconds"].as_f64().unwrap() > 0.0);
        let mut incomplete = connect();
        incomplete.write_all(b"{").unwrap();
        release_tx.send(()).unwrap();
        let mut byte = [0];
        match incomplete.read(&mut byte) {
            Ok(0) => {}
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => {}
            result => panic!("pending handshake after release: {result:?}"),
        }
        assert!(matches!(done_rx.try_recv(), Err(mpsc::TryRecvError::Empty)));
        drop(b);
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        task.join().unwrap();
    }
}
