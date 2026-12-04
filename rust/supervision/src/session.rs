use crate::namespace::{pidfd_kill, pidfd_open};
use std::{fs, io, path::Path};

fn uptime_ticks(uptime: &str, hz: u64) -> Option<u64> {
    let (sec, cs) = uptime.split_ascii_whitespace().next()?.split_once('.')?;
    if cs.len() != 2 || !cs.bytes().all(|b| b.is_ascii_digit()) || hz == 0 {
        return None;
    }
    sec.parse::<u64>()
        .ok()?
        .checked_mul(hz)?
        .checked_add(cs.parse::<u64>().ok()?.checked_mul(hz)? / 100)
}

/// /proc/<pid>/stat starttime is in USER_HZ ticks since boot, including suspend.
pub fn exit_ticks() -> Option<u64> {
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    uptime_ticks(&fs::read_to_string("/proc/uptime").ok()?, hz)
}

#[derive(Clone, Copy)]
pub(crate) struct Member {
    pub(crate) pid: u32,
    pub(crate) state: u8,
    pub(crate) ppid: u32,
    pub(crate) pgrp: u32,
    pub(crate) sid: u32,
    pub(crate) start: u64,
}

pub(crate) fn stat(proc: &Path, pid: u32) -> io::Result<Member> {
    let data = fs::read(proc.join(pid.to_string()).join("stat"))?;
    let parse = || {
        let close = data.iter().rposition(|&b| b == b')')?;
        let mut fields = std::str::from_utf8(&data[close + 1..])
            .ok()?
            .split_ascii_whitespace();
        let [state] = *fields.next()?.as_bytes() else {
            return None;
        };
        let ppid = fields.next()?.parse().ok()?;
        let pgrp = fields.next()?.parse().ok()?;
        let sid = fields.next()?.parse().ok()?;
        let start = fields.nth(15)?.parse().ok()?;
        Some(Member {
            pid,
            state,
            ppid,
            pgrp,
            sid,
            start,
        })
    };
    parse().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid proc stat"))
}

pub(crate) fn live(m: &Member) -> bool {
    !matches!(m.state, b'Z' | b'X' | b'x')
}

const UNAVAILABLE: &str = "math_process_session_unavailable";
fn gone(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ESRCH | libc::ENOENT))
}
fn leader_exited(proc: &Path, sid: u32, owner: u32) -> bool {
    match stat(proc, sid) {
        Ok(m) => m.sid == sid && m.ppid == owner && m.state == b'Z',
        Err(e) => gone(&e) && matches!(proc.join(sid.to_string()).try_exists(), Ok(false)),
    }
}
fn members(
    proc: &Path,
    sid: u32,
    owner: u32,
    exit_ticks: u64,
) -> Result<(Vec<Member>, Vec<Member>), String> {
    if !leader_exited(proc, sid, owner) {
        return Err(UNAVAILABLE.into());
    }
    let entries = fs::read_dir(proc).map_err(|_| UNAVAILABLE)?;
    let mut live_members = Vec::new();
    let mut witnesses = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| UNAVAILABLE)?;
        let Some(pid) = entry.file_name().to_str().and_then(|s| s.parse().ok()) else {
            continue;
        };
        let m = match stat(proc, pid) {
            Ok(m) => m,
            Err(e) if gone(&e) => continue,
            Err(_) => return Err(UNAVAILABLE.into()),
        };
        if m.sid != sid {
            continue;
        }
        if m.start <= exit_ticks {
            witnesses.push(m);
        }
        if live(&m) {
            live_members.push(m);
        }
    }
    if !live_members.is_empty() && witnesses.is_empty() {
        return Err(UNAVAILABLE.into());
    }
    Ok((live_members, witnesses))
}

/// Called only for a detached child whose exit the host observed. A member born
/// before that observation establishes continuity, also covering younger peers.
pub fn sweep(sid: u32, exit_ticks: u64) -> Result<usize, String> {
    let caller = std::process::id();
    let parent = unsafe { libc::getppid() } as u32;
    if sid <= 1
        || sid > i32::MAX as u32
        || sid == caller
        || sid == parent
        || sid == unsafe { libc::getsid(0) } as u32
    {
        return Err(UNAVAILABLE.into());
    }
    let proc = Path::new("/proc");
    let (live_members, witnesses) = members(proc, sid, caller, exit_ticks)?;
    let mut handles = Vec::new();
    for member in &live_members {
        if member.pid <= 1 || member.pid == caller || member.pid == parent {
            return Err(UNAVAILABLE.into());
        }
        match pidfd_open(member.pid as libc::pid_t) {
            Ok(handle) => handles.push((handle, member)),
            Err(e) if gone(&e) => (),
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    // Never use a vanished continuity witness to justify signalling a later use
    // of the session id. All selected pidfds predate this second observation.
    if !handles.is_empty()
        && (!leader_exited(proc, sid, caller)
            || !witnesses
                .iter()
                .any(|w| stat(proc, w.pid).is_ok_and(|now| now.sid == sid && now.start == w.start)))
    {
        return Err(UNAVAILABLE.into());
    }
    for (handle, member) in handles {
        match stat(proc, member.pid) {
            Ok(m) if m.sid == sid && m.start == member.start && live(&m) => {
                if let Err(e) = pidfd_kill(&handle)
                    && !gone(&e)
                {
                    return Err(UNAVAILABLE.into());
                }
            }
            Ok(_) => (),
            Err(e) if gone(&e) => (),
            Err(_) => return Err(UNAVAILABLE.into()),
        }
    }
    Ok(live_members.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_clock_and_stat_are_parsed_without_rounding() {
        assert_eq!(uptime_ticks("329484.29 5555555.55\n", 100), Some(32948429));
        assert_eq!(uptime_ticks("329484", 100), None);
        let ticks = exit_ticks().unwrap();
        assert!(sweep(std::process::id(), ticks).is_err());
        assert!(sweep(unsafe { libc::getsid(0) } as u32, ticks).is_err());
    }

    #[test]
    fn only_observed_continuous_sessions_can_be_swept() {
        let dir =
            std::env::temp_dir().join(format!("theorem-os-session-test-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(dir.clone());
        let write_stat = |pid: u32, state: char, ppid: u32, sid: u32, start: u64| {
            let path = dir.join(pid.to_string());
            fs::create_dir_all(&path).unwrap();
            let mut data = format!("{pid} (with) spaces").into_bytes();
            data.push(0xff);
            data.extend(
                format!(
                    ") {state} {ppid} {pid} {sid} {}{start} 0\n",
                    "0 ".repeat(15)
                )
                .bytes(),
            );
            fs::write(path.join("stat"), data).unwrap();
        };
        write_stat(9, 'S', 1, 7, 300);
        assert!(members(&dir, 7, 42, 200).is_err());
        write_stat(8, 'Z', 1, 7, 200);
        assert_eq!(members(&dir, 7, 42, 200).unwrap().0[0].pid, 9);
        write_stat(7, 'S', 42, 7, 190);
        assert!(members(&dir, 7, 42, 200).is_err());
        write_stat(7, 'Z', 42, 7, 190);
        assert_eq!(members(&dir, 7, 42, 200).unwrap().0.len(), 1);
        write_stat(7, 'Z', 1, 7, 190);
        assert!(members(&dir, 7, 42, 200).is_err());
        write_stat(7, 'Z', 42, 15, 190);
        assert!(members(&dir, 7, 42, 200).is_err());
    }
}
