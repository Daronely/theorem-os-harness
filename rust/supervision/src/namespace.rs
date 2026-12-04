use serde_json::{Value, json};
use std::{
    fs, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
};

const SCHEMA: &str = "theorem-os.harness-process-identity.v1";
const INVALID: &str = "math_harness_process_identity_invalid";

fn positive_integer(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n > 0.0 && n <= 9_007_199_254_740_991.0 && n.fract() == 0.0).then_some(n as u64)
}

fn decimal(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

struct Stat {
    state: u8,
    start: String,
}

fn parse_stat(stat: &[u8]) -> Option<Stat> {
    // comm may contain arbitrary bytes, spaces and ')'.
    let close = stat.iter().rposition(|&b| b == b')')?;
    let mut fields = stat[close + 1..]
        .split(|b| b.is_ascii_whitespace())
        .filter(|s| !s.is_empty());
    let [state] = *fields.next()? else {
        return None;
    };
    let start = std::str::from_utf8(fields.nth(18)?).ok()?;
    (state.is_ascii_alphabetic() && decimal(start)).then(|| Stat {
        state,
        start: start.to_string(),
    })
}

fn stat(pid: u64) -> io::Result<Stat> {
    let data = fs::read(format!("/proc/{pid}/stat"))?;
    parse_stat(&data).ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, INVALID))
}

fn boot_id() -> io::Result<String> {
    fs::read_to_string("/proc/sys/kernel/random/boot_id").map(|s| s.trim().to_string())
}

fn namespace(pid: u64) -> io::Result<String> {
    fs::read_link(format!("/proc/{pid}/ns/pid")).map(|p| p.to_string_lossy().into_owned())
}

fn namespace_init(pid: u64) -> io::Result<bool> {
    let status = fs::read(format!("/proc/{pid}/status"))?;
    Ok(status
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"NSpid:"))
        .and_then(|s| {
            s.split(|b| b.is_ascii_whitespace())
                .rfind(|s| !s.is_empty())
        })
        == Some(&b"1"[..]))
}

pub fn identify(info: Value) -> Result<Value, String> {
    let pid = positive_integer(&info["child-pid"])
        .filter(|p| *p > 1)
        .ok_or(INVALID)?;
    let ns = positive_integer(&info["pid-namespace"]).ok_or(INVALID)?;
    let expected_ns = format!("pid:[{ns}]");
    if namespace(pid).map_err(|e| e.to_string())? != expected_ns
        || !namespace_init(pid).map_err(|e| e.to_string())?
    {
        return Err(INVALID.to_owned());
    }
    Ok(json!({
        "schema": SCHEMA,
        "pid": pid,
        "startTime": stat(pid).map_err(|e| e.to_string())?.start,
        "bootId": boot_id().map_err(|e| e.to_string())?,
        "pidNamespace": expected_ns,
    }))
}

struct Identity<'a> {
    pid: u64,
    start: &'a str,
    boot: &'a str,
    namespace: &'a str,
}

impl<'a> Identity<'a> {
    fn parse(v: &'a Value) -> Option<Self> {
        let pid = positive_integer(&v["pid"])?;
        let start = v["startTime"].as_str()?;
        let boot = v["bootId"].as_str()?;
        let namespace = v["pidNamespace"].as_str()?;
        let n = namespace.strip_prefix("pid:[")?.strip_suffix(']')?;
        (v["schema"] == SCHEMA
            && decimal(start)
            && boot.len() == 36
            && boot
                .bytes()
                .all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9' | b'-'))
            && decimal(n))
        .then_some(Self {
            pid,
            start,
            boot,
            namespace,
        })
    }

    fn exited(&self) -> io::Result<bool> {
        match stat(self.pid) {
            Ok(cur) => Ok(self.start != cur.start || matches!(cur.state, b'Z' | b'X' | b'x')),
            Err(e) if gone(&e) => Ok(true),
            Err(e) => Err(e),
        }
    }

    fn state(&self) -> io::Result<State> {
        if boot_id()? != self.boot || self.exited()? {
            return Ok(State::Stopped);
        }
        match namespace(self.pid) {
            Ok(ns) if self.namespace == ns => Ok(State::Active),
            Ok(_) => Ok(State::WrongNamespace),
            // The namespace link can disappear between reading the stat and the link.
            Err(error) if gone(&error) && self.exited()? => Ok(State::Stopped),
            Err(error) => Err(error),
        }
    }
}

fn gone(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ESRCH))
}

enum State {
    Stopped,
    Active,
    WrongNamespace,
}

pub fn confirm(v: &Value) -> Value {
    let unconfirmed = |reason: &str| json!({"status":"unconfirmed","reason":reason});
    let Some(identity) = Identity::parse(v) else {
        return unconfirmed("process-identity-unavailable");
    };
    match identity.state() {
        Ok(State::Stopped) => json!({"status":"stopped"}),
        Ok(State::Active) => unconfirmed("process-group-active"),
        Ok(State::WrongNamespace) => unconfirmed("process-identity-unavailable"),
        Err(_) => unconfirmed("process-group-unavailable"),
    }
}

pub(crate) fn pidfd_open(pid: libc::pid_t) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
    if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        // pidfd_open returns a new descriptor exclusively owned by this caller.
        Ok(unsafe { OwnedFd::from_raw_fd(fd as _) })
    }
}

pub(crate) fn pidfd_kill(handle: &OwnedFd) -> io::Result<()> {
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            handle.as_raw_fd(),
            libc::SIGKILL,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub fn reap(v: &Value) {
    let Some(identity) = Identity::parse(v) else {
        return;
    };
    let Ok(pid) = libc::pid_t::try_from(identity.pid) else {
        return;
    };
    // Reject the supervisor, its parent, and the init of its own PID namespace.
    if pid <= 1 || pid == std::process::id() as libc::pid_t || pid == unsafe { libc::getppid() } {
        return;
    }
    let Ok(handle) = pidfd_open(pid) else {
        return;
    };
    if !matches!(identity.state(), Ok(State::Active))
        || namespace_init(identity.pid).ok() != Some(true)
        || !namespace(std::process::id().into()).is_ok_and(|ns| ns != identity.namespace)
    {
        return;
    }
    // A pidfd always signals the process opened above, even if /proc has since recycled the number.
    let _ = pidfd_kill(&handle);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "requires bubblewrap and enabled unprivileged user namespaces"]
    fn reaps_an_owned_namespace_init() {
        use std::io::{BufRead, BufReader};
        use std::process::Stdio;
        let mut launcher = Command::new("bwrap")
            .args([
                "--unshare-user",
                "--unshare-pid",
                "--die-with-parent",
                "--ro-bind",
                "/",
                "/",
                "--info-fd",
                "1",
                "/bin/sleep",
                "5",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut msg = Vec::new();
        BufReader::new(launcher.stdout.take().unwrap())
            .read_until(b'}', &mut msg)
            .unwrap();
        let id = identify(serde_json::from_slice(&msg).unwrap()).unwrap();
        let active = confirm(&id);
        reap(&id);
        let status = launcher.wait().unwrap();
        assert!(matches!(
            active["reason"].as_str(),
            Some("process-group-active")
        ));
        assert!(
            !status.success(),
            "namespace init survived until the command completed"
        );
        assert_eq!(confirm(&id)["status"], "stopped");
    }

    #[test]
    fn kernel_stat_accepts_non_utf8_and_parentheses_in_comm() {
        let mut line = b"123 (x) y\xff) S ".to_vec();
        line.extend_from_slice("0 ".repeat(18).as_bytes());
        line.extend_from_slice(b"907 0");
        let s = parse_stat(&line).unwrap();
        assert_eq!(s.start, "907");
        assert_eq!(s.state, b'S');
    }

    #[test]
    fn confirms_child_exit_and_refuses_non_namespace_init() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as u64;
        let v = json!({"schema": SCHEMA, "pid":pid, "bootId":boot_id().unwrap(),
            "startTime":stat(pid).unwrap().start, "pidNamespace":namespace(pid).unwrap()});
        let ns: u64 = v["pidNamespace"]
            .as_str()
            .unwrap()
            .trim_start_matches("pid:[")
            .trim_end_matches(']')
            .parse()
            .unwrap();
        let wrong = identify(json!({"child-pid":pid,"pid-namespace":ns}));
        let active = confirm(&v);
        let mut stale = v.clone();
        stale["startTime"] = "0".into();
        let stale_status = confirm(&stale);
        stale = v.clone();
        stale["pidNamespace"] = "pid:[0]".into();
        let mismatch = confirm(&stale);
        reap(&v);
        let alive = child.try_wait().unwrap().is_none();
        let _ = child.kill();
        child.wait().unwrap();
        assert_eq!(wrong.unwrap_err(), INVALID);
        assert_eq!(active["reason"], "process-group-active");
        assert_eq!(mismatch["reason"], "process-identity-unavailable");
        assert_eq!(stale_status["status"], "stopped");
        assert!(alive);
        assert_eq!(confirm(&v)["status"], "stopped");
        assert_eq!(
            confirm(&Value::Null)["reason"],
            "process-identity-unavailable"
        );
    }
}
