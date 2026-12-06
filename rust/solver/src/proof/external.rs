//! Run an external evaluator against the independently rechecked Git tree.
use super::{Git, Result, checkpoint, hash, kernel, string};
use crate::{evaluation::execution_failure, sandbox::Bwrap};
use serde_json::{Value, json};
use std::{
    fs,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::Path,
};
use theoremos_supervision::capture;
use tokio::process::Command;

async fn checkout(git: &Git<'_>, commit: &str, root: &Path) -> Result<()> {
    let tree = git.bytes(&["ls-tree", "-r", "-z", commit]).await?;
    for entry in std::str::from_utf8(&tree)
        .map_err(|_| "math_git_tree_invalid")?
        .split_terminator('\0')
    {
        let (header, name) = entry.split_once('\t').ok_or("math_git_tree_invalid")?;
        let (mode, oid) = header.split_once(" blob ").ok_or("math_git_tree_invalid")?;
        if !checkpoint::normal(name) || !matches!(mode, "100644" | "100755") {
            return Err("math_git_tree_invalid".into());
        }
        let path = root.join(name);
        let data = git.bytes(&["cat-file", "blob", oid]).await?;
        fs::create_dir_all(path.parent().unwrap())
            .and_then(|()| fs::write(&path, data))
            .and_then(|()| {
                fs::set_permissions(
                    &path,
                    fs::Permissions::from_mode(if mode == "100755" { 0o755 } else { 0o644 }),
                )
            })
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn execute(
    root: &Path,
    relative: &str,
    (toolchain, env): (&str, &Value),
    shell: &str,
    packages: Option<&fs::File>,
) -> Result<Value> {
    let compiler = kernel::compiler(toolchain, env)?;
    let runtime = env["DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT"]
        .as_str()
        .and_then(|path| fs::canonicalize(path).ok())
        .filter(|path| path.is_dir());
    let mut spec = Bwrap {
        candidate_root: root.to_string_lossy().into_owned(),
        project_relative: relative.to_owned(),
        toolchain_root: compiler.to_string_lossy().into_owned(),
        toolchain_bin: "/toolchains/elan/bin".into(),
        runtime_root: runtime
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        command: "/bin/sh".into(),
        command_args: vec!["-c".into(), shell.into()],
        ..Default::default()
    };
    let lock = env["DEEPSCIENTIST_MATH_LEAN_LOCK"]
        .as_str()
        .filter(|p| !p.is_empty());
    let mut command = if let Some(lock) = lock {
        if !Path::new(lock).is_absolute() {
            return Err("math_lean_lock_requires_absolute_linux_path".into());
        }
        let mut command = Command::new("/usr/bin/flock");
        command.args(["--exclusive", "--no-fork", lock, "/usr/bin/bwrap"]);
        command
    } else {
        Command::new("/usr/bin/bwrap")
    };
    let mount_files = if let Some(packages) = packages {
        let project = root.join(relative);
        theoremos_lean::sandbox::package_mount(&project, root)?;
        let overrides = tempfile::tempdir().map_err(|e| e.to_string())?;
        let package_root = format!("/proc/self/fd/{}", packages.as_raw_fd());
        let files = theoremos_lean::sandbox::package_files(
            &project,
            &Path::new("/workspace").join(relative),
            Path::new(&package_root),
            None,
            overrides.path(),
            true,
        )?
        .ok_or("math_evaluator_packages_unavailable")?;
        spec.lake_package_overrides_path = Some(files.overrides.to_string_lossy().into_owned());
        spec.lake_manifest_path = files
            .manifest
            .map(|path| path.to_string_lossy().into_owned());
        let fd = packages.try_clone().map_err(|e| e.to_string())?;
        spec.lake_packages_fd = Some(capture::inherit(&mut command, fd.into()) as u32);
        Some(overrides)
    } else {
        None
    };
    let (fd, namespace) = capture::namespace_pipe(&mut command).map_err(|e| e.to_string())?;
    command
        .env_clear()
        .arg("--info-fd")
        .arg(fd.to_string())
        .args(spec.arguments(false)?);
    let mut report = capture::capture_tail(command, 12_000, namespace)
        .await
        .map_err(|e| e.to_string())?;
    drop(mount_files);
    if crate::sandbox::namespace_denied(&report) {
        return Err("The evaluator could not create its Bubblewrap namespace.".into());
    }
    report["sandboxBackend"] = "bwrap".into();
    Ok(report)
}

pub(super) async fn evaluate(
    git: &Git<'_>,
    problem: &Value,
    commit: &str,
    (toolchain, env): (&str, &Value),
    shell: &str,
    packages: Option<&fs::File>,
) -> Result<Value> {
    let tree = tempfile::Builder::new()
        .prefix("theoremos-evaluation-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    checkout(git, commit, tree.path()).await?;
    let result = execute(
        tree.path(),
        string(problem, "projectRelative")?,
        (toolchain, env),
        shell,
        packages,
    )
    .await
    .unwrap_or_else(|e| {
        json!({"started":false,"exitCode":null,"signal":null,"stdout":"","stderr":e,
            "stdoutSha256":hash(""),"stderrSha256":hash(&e),"timedOut":false,"aborted":false,
            "durationMs":0,"errorCode":"SANDBOX_UNAVAILABLE","errorMessage":e})
    });
    tree.close().map_err(|e| e.to_string())?;
    let code = result["exitCode"].as_i64().map(|n| n as i32);
    let reason = execution_failure(
        result["started"] == true,
        code,
        !result["signal"].is_null(),
        result["stderr"].as_str().unwrap_or_default(),
        result["timedOut"] == true,
        result["aborted"] == true,
    );
    let status = if reason.is_some() {
        "error"
    } else if code == Some(0) {
        "passed"
    } else {
        "failed"
    };
    let mut verdict =
        json!({"status":status,"method":"external-command","official":false,"result":result});
    if let Some(reason) = reason {
        verdict["reason"] = reason.into();
    }
    Ok(verdict)
}
