use std::{
    io,
    os::fd::{BorrowedFd, OwnedFd},
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use theoremos_solver::codex_stdio::{CodexStdin, CodexStdout};

fn inherited(fd: i32) -> OwnedFd {
    // The endpoint retains the source descriptor until spawned() below.
    unsafe { BorrowedFd::borrow_raw(fd) }
        .try_clone_to_owned()
        .unwrap()
}

#[test]
fn duplex_transport_delivers_large_frames_in_order_and_drains_before_eof() {
    let (sender, receiver) = mpsc::channel();
    let mut input = CodexStdin::open(|errno| panic!("write failed: {errno}")).unwrap();
    let mut output = CodexStdout::open(move |bytes| sender.send(bytes).is_ok()).unwrap();
    let mut child = Command::new("/bin/sh")
        .args([
            "-c",
            "IFS= read -r a; IFS= read -r b; printf '%s\\n%s\\n' \"$a\" \"$b\"",
        ])
        .stdin(Stdio::from(inherited(input.child_fd().unwrap())))
        .stdout(Stdio::from(inherited(output.child_fd().unwrap())))
        .spawn()
        .unwrap();
    input.spawned();
    output.spawned();
    let first = format!(r#"{{"id":1,"data":"{}"}}"#, "数".repeat(180_000));
    let second = r#"{"id":2,"method":"turn/interrupt"}"#.to_string();
    input.write(first.clone()).unwrap();
    input.write(second.clone()).unwrap();
    let mut received = Vec::new();
    loop {
        let bytes = receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        if bytes.is_empty() {
            break;
        }
        received.extend_from_slice(&bytes);
    }
    assert!(child.wait().unwrap().success());
    assert_eq!(received, format!("{first}\n{second}\n").as_bytes());
    input.close();
    output.close();
}

#[test]
fn peer_exit_and_intentional_close_are_distinct() {
    let (failed, failure) = mpsc::channel();
    let mut writer = CodexStdin::open(move |errno| {
        failed.send(errno).unwrap();
    })
    .unwrap();
    // The other test forks a child. Until exec closes its inherited descriptors,
    // a concurrent fork can briefly keep this socket alive after the local close.
    let peer = std::os::unix::net::UnixStream::from(inherited(writer.child_fd().unwrap()));
    peer.shutdown(std::net::Shutdown::Both).unwrap();
    drop(peer);
    writer.spawned();
    writer.write("{}".into()).unwrap();
    assert_eq!(
        failure.recv_timeout(Duration::from_secs(3)).unwrap(),
        libc::EPIPE
    );
    let (failed, failure) = mpsc::channel();
    let mut writer = CodexStdin::open(move |errno| {
        failed.send(errno).unwrap();
    })
    .unwrap();
    let idle_peer = inherited(writer.child_fd().unwrap());
    writer.spawned();
    writer.write("x".repeat(4 * 1024 * 1024)).unwrap();
    writer.close();
    assert!(matches!(
        failure.recv_timeout(Duration::from_secs(3)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    ));
    assert_eq!(
        writer.write("{}".into()).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
    drop(idle_peer);
}
