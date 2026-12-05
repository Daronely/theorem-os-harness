//! Launch the installed filesystem tools through the existing image custodian and verify its live descriptor.
use super::json_hash;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};

fn blocked(reply: &Value) -> String {
    let message = reply["error"].as_str().unwrap_or("");
    let reason = [
        "requires Linux",
        "insufficient available disk",
        "requires squashfuse, fusermount, and mksquashfs",
        "mksquashfs failed",
        "squashfuse failed",
        "could not detach immutable mount",
        "image is not squashfs",
        "cached image digest changed",
    ]
    .into_iter()
    .find(|reason| message.contains(reason))
    .unwrap_or("helper failed before publication");
    format!("Proof environment blocked: {reason}.")
}
fn command(helper: &str, env: &Value) -> Command {
    let native = helper == super::HELPER && super::custodian::enabled();
    let mut cmd = if native {
        // The executable is pinned by the running process; renaming its installation cannot redirect the helper.
        let mut cmd = Command::new("/proc/self/exe");
        cmd.arg("__sealed-environment");
        cmd
    } else {
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.args(["-c", helper]);
        cmd
    };
    cmd.env_clear().envs(
        env.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s))),
    );
    if native {
        cmd.env(super::ROOT_ENV, super::root());
    }
    cmd
}
pub(super) async fn preflight(helper: &str, env: &Value, mount_only: bool) -> Result<(), String> {
    let mut cmd = tokio::process::Command::from(command(helper, env));
    cmd.args(["--check-tools", if mount_only { "mount" } else { "build" }]);
    let checked = theoremos_supervision::capture::run(
        cmd,
        4096,
        Some(Duration::from_secs(5)),
        std::future::pending(),
    )
    .await;
    let Ok(output) = checked else {
        return Err(blocked(&Value::Null));
    };
    let ready: Value =
        serde_json::from_str(output["stdout"].as_str().unwrap_or("")).unwrap_or_default();
    if output["exitCode"] == 0 && ready["state"] == "ready" {
        Ok(())
    } else {
        Err(blocked(&ready))
    }
}
pub(super) struct Holder {
    child: Option<Child>,
    published_native: bool,
}
impl Holder {
    pub(super) fn start(
        helper: &str,
        env: &Value,
        args: &[String],
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<(Self, Value), String> {
        let child = command(helper, env)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut holder = Self {
            child: Some(child),
            published_native: false,
        };
        let child = holder.child.as_mut().unwrap();
        let mut line = Vec::new();
        let output = child.stdout.take().unwrap();
        let mut fd = libc::pollfd {
            fd: output.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            check()?;
            let status = unsafe { libc::poll(&mut fd, 1, 50) };
            if status > 0 {
                break;
            }
            if status < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        BufReader::new(output)
            .take(65537)
            .read_until(b'\n', &mut line)
            .map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Err("Proof environment helper exited before readiness.".into());
        }
        if line.len() > 65536 || !line.ends_with(b"\n") {
            return Err("Invalid proof environment helper response.".into());
        }
        let ready: Value = serde_json::from_slice(&line)
            .map_err(|_| "Invalid proof environment helper response.")?;
        if ready["state"] != "ready" {
            return Err(blocked(&ready));
        }
        if ready["pid"].as_u64() != Some(child.id() as u64) {
            return Err(
                "Proof environment helper process identity does not match its launcher.".into(),
            );
        }
        holder.published_native = helper == super::HELPER && super::custodian::enabled();
        Ok((holder, ready))
    }
}
impl Drop for Holder {
    fn drop(&mut self) {
        let mut child = self.child.take().unwrap();
        child.stdin.take();
        let grace = if self.published_native {
            Duration::from_millis(300)
        } else {
            Duration::from_secs(5)
        };
        let deadline = std::time::Instant::now() + grace;
        loop {
            if !matches!(child.try_wait(), Ok(None)) {
                return;
            }
            if std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if self.published_native {
            // The custodian stops accepting leases at EOF. An existing reader can
            // keep its FUSE mount until it closes the lease, even after the owner exits.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return;
        }
        // An unpublished helper can still be waiting on a compressor or mount.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.wait();
    }
}
pub(super) fn descriptor(
    project: &Path,
    ready: &Value,
    metadata_hash: &str,
    stats: &Value,
    source_only: bool,
) -> Result<(Value, std::path::PathBuf), String> {
    let pid = ready["pid"]
        .as_u64()
        .ok_or("Invalid proof environment helper response.")?;
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).map_err(|e| e.to_string())?;
    let fields = stat
        .rsplit_once(") ")
        .map(|(_, s)| s.split_whitespace().collect::<Vec<_>>())
        .unwrap_or_default();
    let start = fields
        .get(19)
        .filter(|_| fields.first() != Some(&"Z"))
        .ok_or("Sealed proof environment process is unavailable.")?;
    let identity =
        json_hash(&json!({"metadataHash":metadata_hash,"imageSha256":ready["imageSha256"]}));
    let mut d = json!({"schema":"deepscientist.math.proof-environment.v1","pid":pid,"metadataHash":metadata_hash,"stats":stats,"startTime":start,"identity":identity});
    if source_only {
        d["contents"] = "sources".into();
    }
    for key in [
        "rootFd",
        "rootPath",
        "imageSha256",
        "imageBytes",
        "seals",
        "leaseSocket",
        "leaseToken",
    ] {
        d[key] = ready[key].clone();
    }
    for key in ["device", "inode"] {
        d[key] = ready[key]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| ready[key].to_string())
            .into();
    }
    let env = serde_json::Map::from_iter([(
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT".into(),
        Value::from(d.to_string()),
    )]);
    let binding = crate::health::Binding::resolve_image(&env, project, source_only)?
        .ok_or("Sealed proof environment descriptor is invalid.")?;
    Ok((d, binding.root))
}
pub(super) fn verify_files(
    root: &Path,
    files: &[Value],
    buffer: &mut [u8],
    check: &impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut actual = Vec::new();
    fn visit(
        root: &Path,
        relative: &Path,
        paths: &mut Vec<String>,
        check: &impl Fn() -> Result<(), String>,
    ) -> Result<(), String> {
        check()?;
        for ent in fs::read_dir(root.join(relative)).map_err(|e| e.to_string())? {
            let ent = ent.map_err(|e| e.to_string())?;
            let path = relative.join(ent.file_name());
            let kind = ent.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                visit(root, &path, paths, check)?;
            } else if kind.is_file() {
                if path != Path::new(super::METADATA) {
                    paths.push(path.to_str().ok_or("math_path_invalid")?.to_string());
                }
            } else {
                return Err("Sealed proof environment contains an unexpected path kind.".into());
            }
        }
        Ok(())
    }
    visit(root, Path::new(""), &mut actual, check)?;
    actual.sort_unstable();
    let mut expected = files
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    expected.sort_unstable();
    if actual != expected {
        return Err(
            "Sealed proof environment input set differs from the authorized source.".into(),
        );
    }
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    for f in files {
        let mut fd = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(root.join(f["path"].as_str().unwrap()))
            .map_err(|e| e.to_string())?;
        if fd.metadata().map_err(|e| e.to_string())?.mode() & 0o777
            != 0o400 | (f["mode"].as_u64().unwrap() as u32 & 0o111)
        {
            return Err("Sealed proof environment executable permissions differ from the authorized source.".into());
        }
        let mut sha = Sha256::new();
        loop {
            check()?;
            let n = fd.read(buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            sha.update(&buffer[..n]);
        }
        if format!("{:x}", sha.finalize()) != f["digest"] {
            return Err("Sealed proof environment bytes differ from the authorized source.".into());
        }
    }
    Ok(())
}
