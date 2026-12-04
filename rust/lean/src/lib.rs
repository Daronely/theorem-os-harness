//! Check the compiler from the environment frozen by the caller.
pub mod advisory;
pub mod artifacts;
pub mod configuration;
pub mod constraints;
pub mod declaration_type;
pub mod declarations;
pub mod diagnostics;
pub mod environment;
pub mod formalization_source;
pub mod header;
pub mod health;
mod host_compile;
pub mod image;
pub mod image_cache;
pub mod lean_eval;
pub mod lease;
pub mod module_store;
pub mod offsets;
pub mod packages;
pub mod projection_notation;
pub mod projection_scope;
pub mod sandbox;
pub mod sealed;
pub mod snapshot;
pub mod sources;
pub mod tools;
pub mod type_query;
pub mod type_worker;
pub mod verification;
pub mod worker;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    os::unix::{
        fs::{OpenOptionsExt, PermissionsExt},
        process::ExitStatusExt,
    },
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::LazyLock,
    time::Duration,
};
use tokio::{io::AsyncReadExt, process::Command};

const BUFFER: usize = 32 * 1024;
static EXPECTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:leanprover/lean4:)?v?([0-9]+\.[0-9]+\.[0-9]+(?:-rc[0-9]+)?)$").unwrap()
});
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?-u:\b)Lean \(version ([^\s,\)\x{feff}]+)").unwrap());

fn space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn bounded(s: &str) -> String {
    let s = s
        .split(space)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    s[..s.floor_char_boundary(s.len().min(2000))].to_owned()
}

fn file_error(e: io::Error, op: &str, path: &Path) -> String {
    let reason = match e.raw_os_error() {
        Some(libc::ENOENT) => "ENOENT: no such file or directory",
        Some(libc::ENOTDIR) => "ENOTDIR: not a directory",
        Some(libc::EACCES) => "EACCES: permission denied",
        Some(libc::ELOOP) => "ELOOP: too many symbolic links encountered",
        _ => return format!("{e}, {op} '{}'", path.display()),
    };
    format!("{reason}, {op} '{}'", path.display())
}

fn read_pin(root: &Path) -> Result<String, String> {
    let path = root.join("lean-toolchain");
    if !fs::symlink_metadata(&path)
        .map_err(|e| file_error(e, "lstat", &path))?
        .is_file()
    {
        return Err("lean-toolchain must be a regular file".into());
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .map_err(|e| file_error(e, "open", &path))?;
    if !file.metadata().is_ok_and(|m| m.is_file()) {
        return Err("lean-toolchain must be a regular file".into());
    }
    let mut bytes = Vec::new();
    io::Read::read_to_end(&mut file, &mut bytes).map_err(|e| file_error(e, "read", &path))?;
    let bytes = String::from_utf8_lossy(&bytes);
    let mut lines = bytes
        .split('\n')
        .map(|s| s.trim_matches(space))
        .filter(|s| !s.is_empty());
    match (lines.next(), lines.next()) {
        (Some(pin), None) if pin.encode_utf16().count() <= 256 && !pin.contains(['\0', '\r']) => {
            Ok(pin.to_owned())
        }
        _ => Err("lean-toolchain must contain exactly one non-empty toolchain identifier".into()),
    }
}

fn executable(name: &str, env: &Value) -> Option<PathBuf> {
    env.get("PATH")?
        .as_str()?
        .split(':')
        .filter(|s| !s.is_empty())
        .find_map(|dir| {
            let mut full = PathBuf::new();
            for c in std::env::current_dir()
                .ok()?
                .join(dir)
                .join(name)
                .components()
            {
                if c == Component::ParentDir {
                    full.pop();
                } else {
                    full.push(c);
                }
            }
            fs::metadata(&full)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                .then_some(full)
        })
}

#[derive(Default)]
struct Probe {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
    timed_out: bool,
}

// The leader is unreaped while pipes are open. A cancelled asynchronous check
// must stop its compiler group even when a wrapper has already exited.
struct ProbeGroup(Option<i32>);
impl Drop for ProbeGroup {
    fn drop(&mut self) {
        if let Some(pid) = self.0 {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}

async fn probe(
    root: &Path,
    program: &Path,
    args: &[&str],
    env: &Value,
    timeout: Option<u32>,
    limit: usize,
) -> Probe {
    let mut p = Probe::default();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(env) = env.as_object() {
        cmd.envs(env.iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s))));
    }
    let Ok(mut child) = cmd.spawn() else { return p };
    let pid = child.id().unwrap() as i32;
    let mut group = ProbeGroup(Some(pid));
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let run = async {
        let (mut out_open, mut err_open) = (true, true);
        let (mut out_chunk, mut err_chunk) = ([0; 8192], [0; 8192]);
        while out_open || err_open {
            tokio::select! {
                n = stdout.read(&mut out_chunk), if out_open => {
                    let n = n?;
                    out_open = n > 0;
                    p.stdout.extend_from_slice(&out_chunk[..n]);
                }
                n = stderr.read(&mut err_chunk), if err_open => {
                    let n = n?;
                    err_open = n > 0;
                    p.stderr.extend_from_slice(&err_chunk[..n]);
                }
            }
            if p.stdout.len() + p.stderr.len() > limit {
                return Err(io::Error::other("probe output exceeded limit"));
            }
        }
        child.wait().await
    };
    let status = match timeout {
        Some(ms) => match tokio::time::timeout(Duration::from_millis(ms.into()), run).await {
            Ok(s) => s,
            Err(_) => {
                p.timed_out = true;
                Err(io::ErrorKind::TimedOut.into())
            }
        },
        None => run.await,
    };
    if let Ok(status) = status {
        p.success = status.success();
        p.timed_out = status.signal() == Some(libc::SIGTERM);
    } else {
        // The group ID is still owned: wait is only polled after both pipes close.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
        if let Ok(status) = child.wait().await {
            p.timed_out |= status.signal() == Some(libc::SIGTERM);
        }
    }
    group.0 = None;
    p
}

fn finish(mut record: Value, status: &str, diagnostics: &str) -> Value {
    record["status"] = status.into();
    record["diagnostics"] = diagnostics.into();
    let mut payload = json!({"schema":"deepscientist.mathematics.lean-toolchain-readiness.v1"});
    payload
        .as_object_mut()
        .unwrap()
        .extend(record.as_object().unwrap().clone());
    record["fingerprint"] = format!("{:x}", Sha256::digest(payload.to_string())).into();
    record
}

pub fn readiness(project_root: &str, env: &Value, timeout: Option<u32>) -> io::Result<Value> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(readiness_async(project_root, env, timeout))
}

pub async fn readiness_async(
    project_root: &str,
    env: &Value,
    timeout: Option<u32>,
) -> io::Result<Value> {
    let root = Path::new(project_root);
    let mut record = json!({"projectRoot":project_root,"status":null});
    if project_root.is_empty() {
        return Ok(finish(record, "invalid", "Lean project root is required"));
    }
    match fs::symlink_metadata(root) {
        Err(e) => {
            return Ok(finish(
                record,
                "invalid",
                &format!(
                    "Lean project root is unavailable: {}",
                    bounded(&file_error(e, "lstat", root))
                ),
            ));
        }
        Ok(m) if !m.is_dir() => {
            return Ok(finish(
                record,
                "invalid",
                "Lean project root must be a regular directory",
            ));
        }
        _ => (),
    }
    let pin = match read_pin(root) {
        Ok(pin) => pin,
        Err(e) => return Ok(finish(record, "invalid", &bounded(&e))),
    };
    let lake = executable("lake", env);
    let lean = executable("lean", env);
    if let Some(path) = &lake {
        record["lakePath"] = json!(path);
    }
    if let Some(path) = &lean {
        record["leanPath"] = json!(path);
    }
    record["toolchain"] = pin.clone().into();
    let found = |path: &Option<PathBuf>| if path.is_some() { "found" } else { "missing" };
    let (Some(_), Some(lean)) = (&lake, &lean) else {
        return Ok(finish(
            record,
            "unavailable",
            &format!(
                "Pinned Lean tools are unavailable (lake={}, lean={})",
                found(&lake),
                found(&lean)
            ),
        ));
    };
    let p = probe(root, lean, &["--version"], env, timeout, BUFFER).await;
    let stdout = String::from_utf8_lossy(&p.stdout);
    let output = bounded(&format!("{stdout} {}", String::from_utf8_lossy(&p.stderr)));
    if !p.success {
        let ms = timeout.map_or_else(|| "Infinity".to_owned(), |t| t.to_string());
        let mut diagnostic = "Lean toolchain probe failed".to_owned();
        if p.timed_out {
            diagnostic.push_str(&format!(" (timed out after {ms}ms)"));
        }
        if !output.is_empty() {
            diagnostic.push_str(": ");
            diagnostic.push_str(&output);
        }
        return Ok(finish(record, "unavailable", &diagnostic));
    }
    if let Some(m) = EXPECTED.captures(&pin) {
        let expected = &m[1];
        let actual = VERSION
            .captures(&stdout)
            .and_then(|m| m.get(1))
            .map(|s| s.as_str());
        if actual != Some(expected) {
            return Ok(finish(
                record,
                "invalid",
                &format!(
                    "Pinned Lean version mismatch: expected {expected}, found {}. Check PATH and ELAN_HOME.",
                    actual.unwrap_or("unrecognized version output")
                ),
            ));
        }
    }
    Ok(finish(
        record,
        "ready",
        if output.is_empty() {
            "lean --version succeeded"
        } else {
            &output
        },
    ))
}
