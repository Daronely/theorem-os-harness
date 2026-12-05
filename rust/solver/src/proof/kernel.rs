//! Candidate elaboration/export and kernel replay run in separate mount namespaces.
//! Only a bounded text export crosses from the candidate into the trusted query.
use super::{PIN, Result, imports::Imports, packages::Compiled};
use crate::statement::isolated_with_mount;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::{
    fs,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub(super) struct Failure {
    pub status: &'static str,
    pub message: String,
}
fn unavailable(e: impl ToString) -> Failure {
    Failure {
        status: "unavailable",
        message: e.to_string(),
    }
}
struct Runner<'a> {
    compiler: PathBuf,
    start: Instant,
    timeout: Duration,
    image: Option<&'a Compiled>,
}
impl Runner<'_> {
    async fn run(
        &self,
        project: &Path,
        args: Vec<&str>,
        rejection: bool,
    ) -> std::result::Result<Vec<u8>, Failure> {
        let timeout = if self.timeout.is_zero() {
            Duration::ZERO
        } else {
            self.timeout
                .checked_sub(self.start.elapsed())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| Failure {
                    status: "blocked",
                    message: "math_proof_check_timeout".into(),
                })?
        };
        let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let out = compile(project, &self.compiler, &args, timeout, self.image).await;
        if let Some(e) = out.error {
            return Err(if e.raw_os_error() == Some(libc::ETIMEDOUT) {
                Failure {
                    status: "blocked",
                    message: "math_proof_check_timeout".into(),
                }
            } else {
                unavailable(e)
            });
        }
        if !out.status.is_some_and(|s| s.success()) {
            let raw = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stderr),
                String::from_utf8_lossy(&out.stdout)
            );
            let status = if rejection
                && out.status.is_some_and(|s| s.code() == Some(1))
                && !raw.starts_with("bwrap:")
            {
                "failed"
            } else {
                "unavailable"
            };
            return Err(Failure {
                status,
                message: raw.chars().take(4000).collect(),
            });
        }
        Ok(out.stdout)
    }
}

async fn compile(
    project: &Path,
    compiler: &Path,
    args: &[String],
    timeout: Duration,
    image: Option<&Compiled>,
) -> crate::git::Output {
    let mut args = args.to_owned();
    if let Some(image) = image
        && args
            .get(1)
            .is_some_and(|arg| arg == "LEAN_PATH=/workspace/.lake")
    {
        args[1] = image.search.clone();
    }
    isolated_with_mount(project, compiler, &args, timeout, |cmd, spec| {
        if let Some(image) = image {
            let fd = image.root.try_clone().map_err(|e| e.to_string())?;
            spec.lake_packages_fd =
                Some(theoremos_supervision::capture::inherit(cmd, fd.into()) as u32);
        }
        Ok(())
    })
    .await
}
fn directory() -> Result<tempfile::TempDir> {
    let d = tempfile::Builder::new()
        .prefix("theoremos-proof-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    fs::create_dir(d.path().join(".lake")).map_err(|e| e.to_string())?;
    Ok(d)
}
pub(super) fn compiler(env: &Value) -> Result<PathBuf> {
    if let Some(elan) = env["ELAN_HOME"].as_str().filter(|p| !p.is_empty()) {
        fs::canonicalize(
            Path::new(elan)
                .join("toolchains")
                .join(PIN.replace('/', "--").replace(':', "---")),
        )
        .map_err(|error| error.to_string())
    } else {
        crate::statement::toolchain(PIN)
    }
}
type Modules<'a> = (&'a HashMap<String, String>, &'a BTreeMap<String, Value>);

fn reference_origins(project: &Path, paths: &[String]) -> Option<Vec<u8>> {
    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(project.join(".lake/library-references.json"))
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let pairs: Vec<(String, String)> = serde_json::from_slice(&bytes).ok()?;
    let permitted: std::collections::HashSet<_> = paths.iter().map(String::as_str).collect();
    pairs
        .iter()
        .all(|(name, file)| !name.is_empty() && permitted.contains(file.as_str()))
        .then_some(bytes)
}

fn stage_module(
    project: &Path,
    file: &str,
    content: &str,
    setup: Option<&Value>,
) -> Result<Vec<String>> {
    let source = project.join(file);
    let output = Path::new(".lake").join(file).with_extension("olean");
    fs::create_dir_all(source.parent().unwrap())
        .and_then(|()| fs::create_dir_all(project.join(&output).parent().unwrap()))
        .and_then(|()| fs::write(source, content))
        .map_err(|e| e.to_string())?;
    let mut args = ["env", "LEAN_PATH=/workspace/.lake", "lean", "-j1"]
        .map(str::to_owned)
        .to_vec();
    if let Some(setup) = setup {
        fs::write(project.join("setup.json"), setup.to_string()).map_err(|e| e.to_string())?;
        args.push("--setup=setup.json".into());
    }
    args.extend(["-o".into(), output.to_str().unwrap().into(), file.into()]);
    Ok(args)
}

pub(super) async fn statement_diagnostics(
    source: &str,
    imports: &Imports,
    (modules, setups): Modules<'_>,
    package_digest: &Value,
    commit: &str,
    env: &Value,
    image: Option<&Compiled>,
) -> Result<super::PreparedStatement> {
    let compiler = compiler(env)?;
    let project = directory()?;
    let version = compile(
        project.path(),
        &compiler,
        &["lean".into(), "--version".into()],
        Duration::ZERO,
        None,
    )
    .await;
    let version_text = String::from_utf8_lossy(&version.stdout);
    if version.error.is_some()
        || !version.status.is_some_and(|s| s.success())
        || !version_text.starts_with("Lean (version 4.36.0,")
    {
        return Err("math_lean_toolchain_unavailable".into());
    }
    let mut statement = json!({
        "schema": "theoremos.statement-check.v1", "authority": "advisory-lean-process",
        "commit": commit, "toolchain": PIN, "compilerVersion": version_text.trim(),
        "requestedFiles": ["Submission.lean"], "packageSourceDigest": package_digest,
        "sourceDigest": super::hash(source), "exitCode": 0, "timedOut": false,
        "messages": [], "phases": [],
    });
    let files: Vec<_> = imports
        .files
        .iter()
        .filter(|file| super::imports::library_file(file))
        .collect();
    let mut library = (!files.is_empty()).then(|| {
        let mut report = statement.clone();
        report["requestedFiles"] = json!(files);
        report["sourceDigest"] = super::hash(
            json!(
                files
                    .iter()
                    .map(|file| (file, super::hash(&modules[*file])))
                    .collect::<Vec<_>>()
            )
            .to_string(),
        )
        .into();
        report
    });
    for (file, content) in imports
        .files
        .iter()
        .map(|file| (file.as_str(), modules[file].as_str()))
        .chain([("Submission.lean", source)])
    {
        let mut args = stage_module(project.path(), file, content, setups.get(file))?;
        args.push("--json".into());
        let result = compile(project.path(), &compiler, &args, Duration::ZERO, image).await;
        let report = if super::imports::library_file(file) {
            library.as_mut().unwrap()
        } else {
            &mut statement
        };
        if !crate::statement::record_phase(report, file, &super::hash(content), result) {
            break;
        }
    }
    Ok(super::PreparedStatement { statement, library })
}

pub(super) async fn replay(
    source: &str,
    original: &str,
    targets: &[String],
    sources: Modules<'_>,
    dependencies: (bool, Option<&Compiled>),
    env: &Value,
    timeout: Duration,
) -> std::result::Result<Vec<Value>, Failure> {
    let (external, image) = dependencies;
    let (modules, module_setups) = sources;
    let mut imports = Imports::resolve_with_base(original, modules, external, image.is_some())
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("native_proof_requires_toolchain_imports"))?;
    if !modules.is_empty() || image.is_some() {
        let checked_imports =
            Imports::for_sources(&[original, source], modules, external, image.is_some())
                .map_err(unavailable)?
                .ok_or_else(|| Failure {
                    status: "failed",
                    message: "native_proof_requires_frozen_imports".into(),
                })?;
        if image.is_some() {
            // Both exports and the final kernel use the same authenticated compiled base.
            imports = checked_imports;
        }
    }
    let compiler = compiler(env).map_err(unavailable)?;
    let runner = Runner {
        compiler,
        start: Instant::now(),
        timeout,
        image,
    };
    let trusted = directory().map_err(unavailable)?;
    let version = runner
        .run(trusted.path(), vec!["lean", "--version"], false)
        .await?;
    if !String::from_utf8_lossy(&version).starts_with("Lean (version 4.36.0,") {
        return Err(unavailable("math_lean_toolchain_unavailable"));
    }
    let library_root = imports
        .files
        .iter()
        .map(|file| {
            format!(
                "import {}\n",
                file.trim_end_matches(".lean").replace('/', ".")
            )
        })
        .collect::<String>();
    // The trusted replay imports the pinned base. It reconstructs local library modules
    // from an independent text export before replaying either submission.
    let mut inputs = vec![
        (original, "original.ndjson", false),
        (source, "candidate.ndjson", true),
    ];
    if !imports.files.is_empty() {
        inputs.insert(0, (library_root.as_str(), "library.ndjson", false));
    }
    for (text, file, candidate) in inputs {
        let isolated = directory().map_err(unavailable)?;
        for module in &imports.files {
            let args = stage_module(
                isolated.path(),
                module,
                &modules[module],
                module_setups.get(module),
            )
            .map_err(unavailable)?;
            runner
                .run(
                    isolated.path(),
                    args.iter().map(String::as_str).collect(),
                    false,
                )
                .await?;
        }
        fs::write(isolated.path().join("Submission.lean"), text).map_err(unavailable)?;
        fs::write(
            isolated.path().join("Export.lean"),
            include_str!("export.lean"),
        )
        .map_err(unavailable)?;
        runner
            .run(
                isolated.path(),
                vec![
                    "env",
                    "LEAN_PATH=/workspace/.lake",
                    "lean",
                    "-j1",
                    "-o",
                    ".lake/Submission.olean",
                    "Submission.lean",
                ],
                candidate,
            )
            .await?;
        let mut args = vec![
            "env",
            "LEAN_PATH=/workspace/.lake",
            "lean",
            "-j1",
            "--run",
            "Export.lean",
        ];
        args.extend(imports.compiler.iter().map(String::as_str));
        args.push("--");
        if file == "library.ndjson" {
            args.push("--all-local");
            args.extend(imports.files.iter().map(String::as_str));
        } else {
            args.extend(targets.iter().map(String::as_str));
        }
        let export = runner.run(isolated.path(), args, candidate).await?;
        // Only text crosses into the final verifier. Even the prepared task can contain Lean commands.
        fs::write(trusted.path().join(file), export).map_err(unavailable)?;
        // Take origins from the independent frozen library export, never the candidate.
        if file == "library.ndjson"
            && let Some(origins) = reference_origins(isolated.path(), &imports.files)
        {
            fs::write(trusted.path().join("library-references.json"), origins)
                .map_err(unavailable)?;
        }
        isolated.close().map_err(unavailable)?;
    }
    fs::write(
        trusted.path().join("Replay.lean"),
        include_str!("replay.lean"),
    )
    .map_err(unavailable)?;
    let mut args = vec![
        "env",
        "LEAN_PATH=/workspace/.lake",
        "lean",
        "-j1",
        "--run",
        "Replay.lean",
    ];
    args.extend(imports.compiler.iter().map(String::as_str));
    args.push("--");
    args.extend(targets.iter().map(String::as_str));
    let bytes = runner.run(trusted.path(), args, true).await?;
    let report: Vec<Value> = serde_json::from_slice(&bytes).map_err(unavailable)?;
    if report.len() != targets.len()
        || report.iter().zip(targets).any(|(row, name)| {
            row["name"] != name.as_str()
                || row["type"].as_str().is_none_or(str::is_empty)
                || row["axioms"]
                    .as_array()
                    .is_none_or(|a| a.iter().any(|x| !x.is_string()))
        })
    {
        return Err(unavailable("math_lean_export_invalid"));
    }
    // Cleanup belongs to the verification result: never publish success if it failed.
    trusted.close().map_err(unavailable)?;
    Ok(report)
}
