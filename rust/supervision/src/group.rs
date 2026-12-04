use crate::namespace::pidfd_open;
use crate::session::{live, stat, sweep};
use std::{
    fs, io,
    os::fd::{AsRawFd, OwnedFd},
    path::Path,
};

fn valid_group(pid: u32) -> bool {
    pid > 1
        && pid <= i32::MAX as u32
        && pid != std::process::id()
        && pid != unsafe { libc::getppid() } as u32
        && pid != unsafe { libc::getpgrp() } as u32
        && pid != unsafe { libc::getsid(0) } as u32
}

/// kill(0) only probes. A visible zombie still makes its process group present.
pub fn probe(pid: u32) -> &'static str {
    if !valid_group(pid) {
        return "unavailable";
    }
    if unsafe { libc::kill(-(pid as i32), 0) } == 0 {
        "active"
    } else if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
        "absent"
    } else {
        "unavailable"
    }
}

fn send(handle: &OwnedFd, signal: i32, flags: u32) -> io::Result<()> {
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            flags,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn is_running(handle: &OwnedFd) -> bool {
    let mut pollfd = libc::pollfd {
        fd: handle.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // A readable pidfd means the pinned task has exited, regardless of any PID reuse.
    unsafe { libc::poll(&mut pollfd, 1, 0) == 0 }
}

pub fn signal(pid: u32, signal_name: &str, exit_ticks: Option<u64>) -> bool {
    let sig = match signal_name {
        "SIGTERM" => libc::SIGTERM,
        "SIGKILL" => libc::SIGKILL,
        _ => return false,
    };
    if !valid_group(pid) {
        return false;
    }
    if let Some(ticks) = exit_ticks {
        return sig == libc::SIGKILL && sweep(pid, ticks).is_ok_and(|count| count != 0);
    }
    let proc = Path::new("/proc");
    let Ok(leader) = pidfd_open(pid as i32) else {
        return false;
    };
    if !stat(proc, pid)
        .is_ok_and(|m| m.ppid == std::process::id() && m.sid == pid && m.pgrp == pid && live(&m))
        || !is_running(&leader)
    {
        return false;
    }
    // Linux 6.9+ resolves the group from the pidfd in the kernel.
    match send(&leader, sig, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
        Ok(()) => return true,
        Err(e) if e.raw_os_error() == Some(libc::EINVAL) => (),
        Err(_) => return false,
    }
    // On older kernels pin each member before signalling. The detached leader
    // remains a session continuity witness until every selected pidfd is open.
    let Ok(entries) = fs::read_dir(proc) else {
        return false;
    };
    let mut members = Vec::new();
    for entry in entries.flatten() {
        let Some(member) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if member == pid {
            continue;
        }
        if stat(proc, member).is_ok_and(|m| m.pgrp == pid && m.sid == pid && live(&m))
            && let Ok(handle) = pidfd_open(member as i32)
            && stat(proc, member).is_ok_and(|m| m.pgrp == pid && m.sid == pid && live(&m))
        {
            members.push(handle);
        }
    }
    if !is_running(&leader) {
        return false;
    }
    let mut signalled = false;
    for handle in &members {
        signalled |= send(handle, sig, 0).is_ok();
    }
    send(&leader, sig, 0).is_ok() || signalled
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        os::unix::process::CommandExt,
        process::{Command, Stdio},
    };

    #[test]
    fn term_and_kill_owned_detached_children() {
        for (name, signo) in [("SIGTERM", libc::SIGTERM), ("SIGKILL", libc::SIGKILL)] {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "sleep 5 & echo $!; wait"])
                .stdout(Stdio::piped());
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
            let mut child = cmd.spawn().unwrap();
            let mut line = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let sleeper: u32 = line.trim().parse().unwrap();
            let fd = pidfd_open(sleeper as i32).unwrap();
            assert_eq!(probe(child.id()), "active");
            assert!(!signal(sleeper, name, None));
            assert!(!signal(std::process::id(), name, None));
            assert!(!signal(child.id(), "SIGHUP", None));
            let sent = signal(child.id(), name, None);
            let status = child.wait().unwrap();
            use std::os::unix::process::ExitStatusExt;
            assert!(sent);
            assert!(
                matches!(status.signal(), Some(sig) if sig == signo)
                    || (signo == libc::SIGTERM && status.success())
            );
            let mut p = libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            assert_eq!(
                unsafe { libc::poll(&mut p, 1, 1000) },
                1,
                "grandchild still alive"
            );
        }
    }

    #[test]
    fn escalates_when_the_leader_ignores_term() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "trap '' TERM; echo ready; exec sleep 5"])
            .stdout(Stdio::piped());
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = cmd.spawn().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(signal(child.id(), "SIGTERM", None));
        assert!(child.try_wait().unwrap().is_none());
        assert!(signal(child.id(), "SIGKILL", None));
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert_eq!(probe(child.id()), "absent");
    }
}
