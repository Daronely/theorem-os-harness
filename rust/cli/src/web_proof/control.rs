//! Read the hosted proof request and watch its Docker attach connection.
use serde_json::Value;
use std::{
    env,
    fs::File,
    future::pending,
    io::{self, Read},
    os::fd::{AsFd, AsRawFd, RawFd},
    time::{Duration, Instant},
};
use tokio::sync::watch;

const MAX_REQUEST_BYTES: usize = 16 * 1024 * 1024;
const GRACE_MS: u64 = 30_000;
const INPUT_INVALID: &str = "web_worker_input_invalid";
const DISCONNECTED: &str = "math_host_disconnected";
const CLOSED: libc::c_short = libc::POLLERR | libc::POLLHUP | libc::POLLNVAL;

pub(super) struct Control(watch::Receiver<bool>);

impl Control {
    pub(super) fn is_disconnected(&self) -> bool {
        *self.0.borrow()
    }

    pub(super) async fn disconnected(&self) {
        let mut receiver = self.0.clone();
        if receiver.wait_for(|value| *value).await.is_err() {
            pending::<()>().await;
        }
    }
}

pub(super) fn read_request() -> Result<(Value, Control), String> {
    let controlled = env::var("THEOREMOS_WORKER_CONTROL").as_deref() == Ok("1");
    let grace = Duration::from_millis(
        env::var("THEOREMOS_WORKER_DISCONNECT_GRACE_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|value| (1..=i32::MAX as u64).contains(value))
            .unwrap_or(GRACE_MS),
    );
    let input = io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|_| INPUT_INVALID)?;
    let mut input = File::from(input);
    let request = read_frame(&mut input, controlled, grace)?;
    let (sender, receiver) = watch::channel(false);
    std::thread::Builder::new()
        .name("theoremos-web-control".into())
        .spawn(move || watch_attach(input, libc::STDOUT_FILENO, controlled, grace, sender))
        .map_err(|_| "web_worker_control_unavailable")?;
    Ok((request, Control(receiver)))
}

fn read_frame(input: &mut File, controlled: bool, grace: Duration) -> Result<Value, String> {
    let deadline = Instant::now() + grace;
    let mut bytes = Vec::new();
    let mut buffer = [0; 8192];
    loop {
        if controlled {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero()
                || !poll(&mut [input_interest(input.as_raw_fd())], left)
                    .map_err(|_| INPUT_INVALID)?
            {
                return Err(DISCONNECTED.into());
            }
        }
        let count = match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(INPUT_INVALID.into()),
        };
        let chunk = &buffer[..count];
        let newline = controlled
            .then(|| chunk.iter().position(|byte| *byte == b'\n'))
            .flatten();
        let to = newline.unwrap_or(count);
        if bytes.len() + to > MAX_REQUEST_BYTES {
            return Err("web_worker_input_too_large".into());
        }
        bytes.extend_from_slice(&chunk[..to]);
        if newline.is_some() {
            break;
        }
    }
    let body = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    serde_json::from_slice(body).map_err(|_| INPUT_INVALID.into())
}

fn input_interest(fd: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

fn poll(fds: &mut [libc::pollfd], duration: Duration) -> io::Result<bool> {
    let deadline = Instant::now() + duration;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let timeout = left.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        // poll only borrows the array for the duration of this call.
        let result = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if result >= 0 {
            return Ok(result > 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn watch_attach(
    mut input: File,
    output: RawFd,
    controlled: bool,
    grace: Duration,
    sender: watch::Sender<bool>,
) {
    let mut deadline = controlled.then(|| Instant::now() + grace);
    let mut fds = [
        input_interest(if controlled { input.as_raw_fd() } else { -1 }),
        libc::pollfd {
            fd: output,
            events: 0,
            revents: 0,
        },
    ];
    let mut buffer = [0; 8192];
    while !sender.is_closed() {
        let interval = Duration::from_secs(1);
        let wait = deadline
            .map(|at| at.saturating_duration_since(Instant::now()).min(interval))
            .unwrap_or(interval);
        if wait.is_zero() {
            sender.send_replace(true);
            break;
        }
        if !poll(&mut fds, wait).unwrap_or_else(|_| {
            fds[1].revents = CLOSED;
            true
        }) {
            continue;
        }
        if fds[1].revents & CLOSED != 0 {
            fds[0].fd = -1;
            fds[1].fd = -1;
            deadline.get_or_insert_with(|| Instant::now() + grace);
        } else if fds[0].revents & (libc::POLLIN | CLOSED) != 0 {
            match input.read(&mut buffer) {
                Ok(0) => fds[0].fd = -1,
                Ok(_) => deadline = Some(Instant::now() + grace),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => (),
                Err(_) => fds[0].fd = -1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::fd::OwnedFd, os::unix::net::UnixStream};

    fn attach() -> (UnixStream, File) {
        let (peer, file) = UnixStream::pair().unwrap();
        (peer, File::from(OwnedFd::from(file)))
    }

    #[test]
    fn reads_the_framed_and_legacy_requests() {
        let (mut host, mut file) = attach();
        host.write_all(b"\xef\xbb\xbf{\"id\":\"fixture\"}\n\n")
            .unwrap();
        let packet = read_frame(&mut file, true, Duration::from_secs(1)).unwrap();
        assert_eq!(packet["id"], "fixture");

        let (mut host, mut file) = attach();
        host.write_all(b"{\n  \"id\":\"fixture\"\n}\n").unwrap();
        drop(host);
        let packet = read_frame(&mut file, false, Duration::ZERO).unwrap();
        assert_eq!(packet["id"], "fixture");
    }

    #[test]
    fn rejects_an_overlong_or_stalled_request() {
        let mut input = tempfile::tempfile().unwrap();
        input.set_len(MAX_REQUEST_BYTES as u64 + 1).unwrap();
        assert_eq!(
            read_frame(&mut input, false, Duration::ZERO).unwrap_err(),
            "web_worker_input_too_large"
        );

        let (mut host, mut file) = attach();
        host.write_all(b"{\"id\":\"partial\"").unwrap();
        assert_eq!(
            read_frame(&mut file, true, Duration::from_millis(10)).unwrap_err(),
            DISCONNECTED
        );
    }

    #[tokio::test]
    async fn heartbeats_extend_the_control_deadline_and_eof_arms_shutdown() {
        let (mut host, input) = attach();
        let (_reader, output) = attach();
        let (sender, receiver) = watch::channel(false);
        let control = Control(receiver);
        let grace = Duration::from_millis(150);
        let watcher = std::thread::spawn(move || {
            watch_attach(input, output.as_raw_fd(), true, grace, sender)
        });
        for _ in 0..20 {
            host.write_all(b"\n").unwrap();
            tokio::time::sleep(Duration::from_millis(10)).await;
            assert!(!control.is_disconnected());
        }
        drop(host);
        tokio::time::timeout(Duration::from_secs(3), control.disconnected())
            .await
            .unwrap();
        assert!(control.is_disconnected());
        watcher.join().unwrap();
    }

    #[tokio::test]
    async fn loss_of_stdout_starts_the_grace_period_for_legacy_runs() {
        let (host, input) = attach();
        drop(host);
        let (reader, output) = io::pipe().unwrap();
        let (sender, receiver) = watch::channel(false);
        let control = Control(receiver);
        let grace = Duration::from_millis(50);
        let watcher = std::thread::spawn(move || {
            watch_attach(input, output.as_raw_fd(), false, grace, sender)
        });
        assert!(
            tokio::time::timeout(grace * 2, control.disconnected())
                .await
                .is_err()
        );
        drop(reader);
        tokio::time::timeout(Duration::from_secs(3), control.disconnected())
            .await
            .unwrap();
        assert!(control.is_disconnected());
        watcher.join().unwrap();
    }
}
