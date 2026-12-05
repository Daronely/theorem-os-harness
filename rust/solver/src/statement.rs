//! Elaborate a committed project's target modules. Statement diagnostics allow
//! sorry and carry no proof-acceptance authority.
pub(crate) mod packages;
use crate::git::{bounded, run};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use theoremos_lean::{diagnostics::parse_lean_diagnostic_output, sources};
use tokio::process::Command;

type Result<T> = std::result::Result<T, String>;
const CAPTURE_LIMIT: usize = 4_000_000;
const CONFIG: [&str; 4] = [
    "lean-toolchain",
    "lakefile.toml",
    "lakefile.lean",
    "lake-manifest.json",
];
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub use theoremos_lean::sandbox::lake_module;

/// Admit the committed TOML configuration and Git lockfile of a custom proof task.
pub fn validate_pinned_lake(lakefile: &str, manifest: &str) -> Result<()> {
    packages::validate_pinned_lake(lakefile, manifest)
}

fn relative(file: &str) -> bool {
    !file.is_empty()
        && !file.contains('\\')
        && file.split('/').all(|p| !matches!(p, "" | "." | ".."))
        && Path::new(file)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

struct Snapshot {
    project: PathBuf,
    directory: tempfile::TempDir,
    compiler_pin: String,
    digest: String,
}

async fn git_bytes(
    workspace: &str,
    args: &[&str],
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<Vec<u8>> {
    git_input(workspace, args, &[], remaining).await
}
async fn git_input(
    workspace: &str,
    args: &[&str],
    input: &[u8],
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<Vec<u8>> {
    let env: HashMap<_, _> = [
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
    ]
    .into();
    let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let remaining = remaining()?;
    let timeout = if remaining.is_zero() {
        Duration::from_secs(30)
    } else {
        remaining.min(Duration::from_secs(30))
    };
    let output = run(workspace, &args, &env, input, 16 * 1024 * 1024, timeout).await;
    if let Some(e) = output.error {
        return Err(error(e));
    }
    if !output.status.is_some_and(|s| s.success()) {
        return Err(format!("math_git_failed:{}", args[0]));
    }
    Ok(output.stdout)
}

async fn snapshot(
    workspace: &str,
    commit: &str,
    files: &[String],
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<Snapshot> {
    if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("check-statement requires --commit with the full Git object ID".into());
    }
    for file in files {
        if !relative(file) || !sources::allowed(file) {
            return Err(format!("math_construction_source_excluded: {file}"));
        }
    }
    let git = async |args: &[&str]| git_bytes(workspace, args, remaining).await;
    if git(&["cat-file", "-t", commit]).await? != b"commit\n" {
        return Err("check-statement requires a Git commit".into());
    }
    // ls-tree without --full-tree reports entries relative to the selected
    // project subdirectory, even when the commit also contains other projects.
    let listing = git(&["ls-tree", "-r", "-z", commit, "--", "."]).await?;
    let directory = tempfile::Builder::new()
        .prefix("theoremos-statement-")
        .tempdir()
        .map_err(error)?;
    let project = directory.path().join("project");
    fs::create_dir(&project).map_err(error)?;
    let mut digests = Vec::new();
    for entry in listing.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let split = entry
            .iter()
            .position(|b| *b == b'\t')
            .ok_or("math_git_tree_invalid")?;
        let header = std::str::from_utf8(&entry[..split]).map_err(error)?;
        let Ok(file) = std::str::from_utf8(&entry[split + 1..]) else {
            continue;
        };
        if file == ".lake/package-overrides.json" {
            return Err("native_statement_does_not_support_package_overrides".into());
        }
        if !CONFIG.contains(&file) && !sources::allowed(file) {
            continue;
        }
        if !relative(file) {
            return Err("math_local_module_source_invalid".into());
        }
        let fields: Vec<_> = header.split(' ').collect();
        if fields.len() != 3 || !matches!(fields[0], "100644" | "100755") || fields[1] != "blob" {
            return Err(format!("math_local_module_source_invalid: {file}"));
        }
        let bytes = git(&["cat-file", "blob", fields[2]]).await?;
        let destination = project.join(file);
        fs::create_dir_all(destination.parent().unwrap()).map_err(error)?;
        fs::write(&destination, &bytes).map_err(error)?;
        digests.push((file.to_owned(), format!("{:x}", Sha256::digest(&bytes))));
    }
    let compiler_pin = fs::read_to_string(project.join("lean-toolchain"))
        .map_err(error)?
        .trim()
        .to_string();
    let version = compiler_pin
        .strip_prefix("leanprover/lean4:v")
        .ok_or("math_lean_toolchain_unavailable")?;
    if version.is_empty()
        || !version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
    {
        return Err("math_lean_toolchain_unavailable".into());
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&digests).map_err(error)?)
    );
    Ok(Snapshot {
        project,
        directory,
        compiler_pin,
        digest,
    })
}

/// Load the executable Lake configuration separately from the statement sources.
async fn translate_lakefile(
    snapshot: &Snapshot,
    toolchain: &Path,
    timeout: Duration,
) -> Result<Option<PathBuf>> {
    let source = snapshot.project.join("lakefile.lean");
    let target = snapshot.project.join("lakefile.toml");
    if !source.exists() {
        return Ok(None);
    }
    if target.exists() {
        return Err("native_statement_requires_one_committed_lakefile".into());
    }
    let config = snapshot.directory.path().join("lake-config");
    fs::create_dir(&config).map_err(error)?;
    fs::create_dir(config.join(".lake")).map_err(error)?;
    let original = config.join("lakefile.lean");
    fs::rename(source, &original).map_err(error)?;
    let args = [
        "/bin/sh",
        "-ceu",
        "lake translate-config toml /tmp/lakefile.toml >&2\nexec cat /tmp/lakefile.toml",
    ]
    .map(str::to_owned);
    let translated = isolated(&config, toolchain, &args, timeout).await;
    if let Some(err) = translated.error {
        return Err(format!("math_statement_lake_config_failed: {err}"));
    }
    if !translated.status.is_some_and(|status| status.success()) {
        return Err(format!(
            "math_statement_lake_config_failed: {}",
            String::from_utf8_lossy(&translated.stderr).trim()
        ));
    }
    fs::write(target, translated.stdout).map_err(error)?;
    Ok(Some(original))
}

pub(super) fn toolchain(pin: &str) -> Result<PathBuf> {
    let elan = std::env::var_os("ELAN_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".elan")))
        .ok_or("math_lean_toolchain_unavailable")?;
    let installed = elan
        .join("toolchains")
        .join(pin.replace('/', "--").replace(':', "---"));
    fs::canonicalize(installed).map_err(error)
}

pub(super) async fn isolated(
    project: &Path,
    compiler: &Path,
    args: &[String],
    timeout: Duration,
) -> crate::git::Output {
    isolated_with_packages(project, compiler, args, timeout, None).await
}

async fn isolated_with_packages(
    project: &Path,
    compiler: &Path,
    args: &[String],
    timeout: Duration,
    packages: Option<&packages::Packages>,
) -> crate::git::Output {
    isolated_with_mount(project, compiler, args, timeout, |command, request| {
        packages.map_or(Ok(()), |p| p.mount(command, request))
    })
    .await
}

pub(crate) async fn isolated_with_mount(
    project: &Path,
    compiler: &Path,
    args: &[String],
    timeout: Duration,
    mount: impl FnOnce(&mut Command, &mut crate::sandbox::Bwrap) -> Result<()>,
) -> crate::git::Output {
    let mut command = Command::new("/usr/bin/bwrap");
    if let Some(lock) = std::env::var_os("DEEPSCIENTIST_MATH_LEAN_LOCK").filter(|p| !p.is_empty()) {
        if !Path::new(&lock).is_absolute() {
            return crate::git::Output {
                error: Some(std::io::Error::other(
                    "math_lean_lock_requires_absolute_linux_path",
                )),
                ..Default::default()
            };
        }
        command = Command::new("/usr/bin/flock");
        command
            .args(["--exclusive", "--no-fork"])
            .arg(lock)
            .arg("/usr/bin/bwrap");
    }
    let mut request = crate::sandbox::Bwrap {
        candidate_root: project.to_string_lossy().into_owned(),
        toolchain_root: compiler.to_string_lossy().into_owned(),
        toolchain_bin: "/toolchains/elan/bin".into(),
        command: args[0].clone(),
        command_args: args[1..].to_vec(),
        ..Default::default()
    };
    let argv = mount(&mut command, &mut request).and_then(|()| request.arguments(true));
    match argv {
        Ok(argv) => {
            command.env_clear().args(argv);
        }
        Err(message) => {
            return crate::git::Output {
                error: Some(std::io::Error::other(message)),
                ..Default::default()
            };
        }
    }
    bounded(command, &[], CAPTURE_LIMIT, timeout).await
}

pub async fn check(
    workspace: &str,
    commit: &str,
    files: &[String],
    timeout: Duration,
) -> Result<Value> {
    check_with_lake_targets(workspace, commit, files, &[], timeout).await
}

pub async fn check_with_lake_targets(
    workspace: &str,
    commit: &str,
    files: &[String],
    targets: &[String],
    timeout: Duration,
) -> Result<Value> {
    if files.is_empty() {
        return Err("check-statement requires at least one --file".into());
    }
    if targets
        .iter()
        .any(|t| t.trim().is_empty() || t.starts_with('-'))
    {
        return Err("--lake-build requires a Lake target name".into());
    }
    let started = Instant::now();
    let remaining = || {
        if timeout.is_zero() {
            return Ok(Duration::ZERO);
        }
        timeout
            .checked_sub(started.elapsed())
            .filter(|n| !n.is_zero())
            .ok_or("math_statement_check_timeout".to_string())
    };
    let snapshot = snapshot(workspace, commit, files, &remaining).await?;
    fs::create_dir(snapshot.project.join(".lake")).map_err(error)?;
    let toolchain = toolchain(&snapshot.compiler_pin)?;
    let probe = isolated(
        &snapshot.project,
        &toolchain,
        &["lean".into(), "--version".into()],
        remaining()?,
    )
    .await;
    if !probe.status.is_some_and(|s| s.success()) || probe.error.is_some() {
        return Err(format!(
            "math_lean_toolchain_unavailable: {}",
            String::from_utf8_lossy(&probe.stderr).trim()
        ));
    }
    let version = String::from_utf8_lossy(&probe.stdout);
    let expected = snapshot
        .compiler_pin
        .trim_start_matches("leanprover/lean4:v");
    let current = version
        .strip_prefix("Lean (version ")
        .and_then(|s| s.split([',', ')', ' ']).next());
    if current != Some(expected) {
        return Err(
            "math_lean_toolchain_unavailable: compiler differs from frozen lean-toolchain".into(),
        );
    }
    let original = translate_lakefile(&snapshot, &toolchain, remaining()?).await?;
    let path = snapshot
        .project
        .to_str()
        .ok_or("math_project_path_invalid")?;
    sources::validate(path, files)?;
    let graph = sources::graph(path, files)?;
    let packages = packages::open(
        &snapshot.project,
        Path::new(workspace),
        snapshot.directory.path(),
        "",
        false,
        &remaining,
    )
    .await?;
    let mut report = json!({"schema":"theoremos.statement-check.v1","authority":"advisory-lean-process",
        "commit":commit,"toolchain":snapshot.compiler_pin,"compilerVersion":version.trim(),"sourceDigest":snapshot.digest,
        "requestedFiles":files,"exitCode":0,"timedOut":false,"messages":[],"phases":[]});
    if let Some(packages) = &packages {
        report["packageEnvironmentDigest"] = packages.identity().clone();
    }
    if !targets.is_empty() {
        let config = if let Some(original) = original {
            // Dependency pins and the committed source graph have already been resolved.
            fs::remove_file(snapshot.project.join("lakefile.toml")).map_err(error)?;
            fs::rename(original, snapshot.project.join("lakefile.lean")).map_err(error)?;
            "lakefile.lean"
        } else {
            "lakefile.toml"
        };
        let digest = format!(
            "{:x}",
            Sha256::digest(fs::read(snapshot.project.join(config)).map_err(error)?)
        );
        report["lakeBuildTargets"] = json!(targets);
        let mut args = vec!["lake".into(), "build".into()];
        args.extend_from_slice(targets);
        let built = isolated_with_packages(
            &snapshot.project,
            &toolchain,
            &args,
            remaining()?,
            packages.as_ref(),
        )
        .await;
        if !record_phase(&mut report, config, &digest, built) {
            return Ok(report);
        }
    }
    for module in &graph {
        let relative = Path::new(&module.file)
            .strip_prefix(&module.source_root)
            .unwrap_or(Path::new(&module.file));
        let library = if snapshot.compiler_pin == "leanprover/lean4:v4.8.0" {
            ".lake/build/lib"
        } else {
            ".lake/build/lib/lean"
        };
        let output = Path::new(library).join(relative).with_extension("olean");
        let mut args = vec!["lake".into()];
        args.extend(lake_module(
            &module.source_root,
            output.to_str().ok_or("math_project_path_invalid")?,
            &module.file,
        ));
        let result = isolated_with_packages(
            &snapshot.project,
            &toolchain,
            &args,
            remaining()?,
            packages.as_ref(),
        )
        .await;
        if !record_phase(&mut report, &module.file, &module.source_digest, result) {
            break;
        }
    }
    Ok(report)
}

pub(crate) fn record_phase(
    report: &mut Value,
    file: &str,
    digest: &str,
    result: crate::git::Output,
) -> bool {
    let exit = result.status.and_then(|s| s.code());
    let stdout = String::from_utf8_lossy(&result.stdout);
    let stderr = String::from_utf8_lossy(&result.stderr);
    for stream in [&stdout, &stderr] {
        let mut parsed = parse_lean_diagnostic_output(stream.to_string());
        report["messages"]
            .as_array_mut()
            .unwrap()
            .append(parsed["messages"].as_array_mut().unwrap());
    }
    report["phases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"file":file,"sourceDigest":digest,"exitCode":exit}));
    if exit == Some(0) && result.error.is_none() {
        return true;
    }
    report["exitCode"] = json!(exit.filter(|_| result.error.is_none()));
    report["timedOut"] = json!(
        result
            .error
            .as_ref()
            .is_some_and(|e| e.raw_os_error() == Some(libc::ETIMEDOUT))
    );
    report["stdout"] = stdout.as_ref().into();
    report["stderr"] = stderr.as_ref().into();
    report["reason"] = result
        .error
        .map_or_else(
            || "math_statement_check_failed".to_owned(),
            |e| e.to_string(),
        )
        .into();
    false
}
