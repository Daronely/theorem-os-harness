//! Candidate elaboration/export and kernel replay run in separate mount namespaces.
//! Only a bounded text export crosses from the candidate into the trusted query.
use super::{LEAN_433, PIN, Result, imports::Imports, packages::Compiled};
use crate::statement::isolated_with_mount;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) struct Failure {
    pub status: &'static str,
    pub message: String,
    pub diagnostics: Option<String>,
}
impl Failure {
    pub(super) fn new(status: &'static str, message: impl ToString) -> Self {
        Self {
            status,
            message: message.to_string(),
            diagnostics: None,
        }
    }
}
fn unavailable(e: impl ToString) -> Failure {
    Failure::new("unavailable", e)
}

fn native_helpers(version: &[u8]) -> Option<(&'static [u8], &'static [u8])> {
    #[cfg(theoremos_native_proof_helpers)]
    if version == include_bytes!(concat!(env!("OUT_DIR"), "/proof-lean-version")) {
        return Some((
            include_bytes!(concat!(env!("OUT_DIR"), "/proof-export")),
            include_bytes!(concat!(env!("OUT_DIR"), "/proof-replay")),
        ));
    }
    let _ = version;
    None
}

fn stage_helper(
    project: &Path,
    image: Option<&[u8]>,
    executable: &'static str,
    name: &'static str,
    source: &str,
) -> std::result::Result<Vec<&'static str>, Failure> {
    let mut args = vec!["env", "LEAN_PATH=/workspace/.lake"];
    if let Some(image) = image {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o500)
            .open(project.join(executable))
            .and_then(|mut file| file.write_all(image))
            .map_err(unavailable)?;
        args.extend(["LEAN_SYSROOT=/toolchains/elan", executable]);
    } else {
        fs::write(project.join(name), source).map_err(unavailable)?;
        args.extend(["lean", "-j1", "--run", name]);
    }
    Ok(args)
}
struct Runner<'a> {
    compiler: PathBuf,
    start: Instant,
    timeout: Duration,
    image: Option<&'a Compiled>,
    frozen_modules: Option<&'a FrozenModules>,
}
impl Runner<'_> {
    async fn run(
        &self,
        project: &Path,
        args: Vec<&str>,
        rejection: bool,
    ) -> std::result::Result<Vec<u8>, Failure> {
        let candidate_elaboration =
            rejection && (args.contains(&"--elaborate") || args.contains(&"Submission.lean"));
        let timeout = if self.timeout.is_zero() {
            Duration::ZERO
        } else {
            self.timeout
                .checked_sub(self.start.elapsed())
                .filter(|d| !d.is_zero())
                .ok_or_else(|| Failure::new("blocked", "Lean verification timed out."))?
        };
        let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let out = compile(
            project,
            &self.compiler,
            &args,
            timeout,
            self.image,
            self.frozen_modules,
        )
        .await;
        if let Some(e) = out.error {
            return Err(if e.raw_os_error() == Some(libc::ETIMEDOUT) {
                Failure::new("blocked", "Lean verification timed out.")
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
            if candidate_elaboration && !raw.starts_with("bwrap:") {
                let result = json!({
                    "exitCode": out.status.and_then(|s| s.code()),
                    "stderr": raw
                });
                let verdict =
                    theoremos_lean::verification::classify(&result, "lean", "", None, false, None);
                let status = match verdict["status"].as_str() {
                    Some("unavailable") => "unavailable",
                    Some("blocked") => "blocked",
                    _ => "failed",
                };
                let mut failure = Failure::new(status, verdict["error"].as_str().unwrap_or(""));
                failure.diagnostics = Some(raw.chars().take(4000).collect());
                return Err(failure);
            }
            let status = if rejection
                && out.status.is_some_and(|s| s.code() == Some(1))
                && !raw.starts_with("bwrap:")
            {
                "failed"
            } else {
                "unavailable"
            };
            return Err(Failure::new(
                status,
                raw.chars().take(4000).collect::<String>(),
            ));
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
    frozen: Option<&FrozenModules>,
) -> crate::git::Output {
    let mut args = args.to_owned();
    if args
        .get(1)
        .is_some_and(|arg| arg == "LEAN_PATH=/workspace/.lake")
    {
        if let Some(image) = image {
            args[1] = image.search.clone();
        }
    }
    isolated_with_mount(project, compiler, &args, timeout, |cmd, spec| {
        if let Some(image) = image {
            let fd = image.root.try_clone().map_err(|e| e.to_string())?;
            spec.lake_packages_fd =
                Some(theoremos_supervision::capture::inherit(cmd, fd.into()) as u32);
        }
        if let Some(frozen) = frozen {
            let fd = frozen.root.try_clone().map_err(|e| e.to_string())?;
            spec.frozen_lean_modules_fd =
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
pub(super) fn compiler(pin: &str, env: &Value) -> Result<PathBuf> {
    if let Some(elan) = env["ELAN_HOME"].as_str().filter(|p| !p.is_empty()) {
        fs::canonicalize(
            Path::new(elan)
                .join("toolchains")
                .join(pin.replace('/', "--").replace(':', "---")),
        )
        .map_err(|error| error.to_string())
    } else {
        crate::statement::toolchain(pin)
    }
}
fn matching_version(pin: &str, version: &[u8]) -> bool {
    pin.strip_prefix("leanprover/lean4:v")
        .is_some_and(|v| version.starts_with(format!("Lean (version {v},").as_bytes()))
}

type Modules<'a> = (&'a HashMap<String, String>, &'a BTreeMap<String, Value>);

#[derive(PartialEq, Eq)]
struct ModuleKey {
    compiler: PathBuf,
    version: Vec<u8>,
    package: Option<Value>,
    files: Vec<(String, String, Option<Value>)>,
}

struct FrozenModules {
    key: ModuleKey,
    root: fs::File,
    directory: tempfile::TempDir,
}

impl FrozenModules {
    fn link_into(&self, project: &Path) -> Result<()> {
        // Lean chooses a search root by the first component of a module name.
        // Keep Submission.olean and the frozen Submission/ directory in one root.
        let entries =
            fs::read_dir(self.directory.path().join(".lake")).map_err(|e| e.to_string())?;
        for entry in entries {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            std::os::unix::fs::symlink(
                Path::new("/frozen-lean-modules").join(&name),
                project.join(".lake").join(&name),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

static MODULES: Mutex<Option<Arc<FrozenModules>>> = Mutex::new(None);

async fn frozen_modules(
    runner: &Runner<'_>,
    version: &[u8],
    files: &[String],
    (sources, setups): Modules<'_>,
) -> std::result::Result<Option<Arc<FrozenModules>>, Failure> {
    if files.is_empty() {
        return Ok(None);
    }
    let key = ModuleKey {
        compiler: runner.compiler.clone(),
        version: version.to_vec(),
        package: runner.image.map(|image| image.identity.clone()),
        files: files
            .iter()
            .map(|file| {
                (
                    file.clone(),
                    super::hash(&sources[file]),
                    setups.get(file).cloned(),
                )
            })
            .collect(),
    };
    if let Ok(cache) = MODULES.lock()
        && let Some(saved) = cache.as_ref().filter(|saved| saved.key == key)
    {
        return Ok(Some(Arc::clone(saved)));
    }
    let directory = directory().map_err(unavailable)?;
    for file in files {
        let args = stage_module(directory.path(), file, &sources[file], setups.get(file))
            .map_err(unavailable)?;
        runner
            .run(
                directory.path(),
                args.iter().map(String::as_str).collect(),
                false,
            )
            .await?;
    }
    let root = fs::File::open(directory.path().join(".lake")).map_err(unavailable)?;
    let built = Arc::new(FrozenModules {
        key,
        root,
        directory,
    });
    if let Ok(mut cache) = MODULES.lock() {
        *cache = Some(Arc::clone(&built));
    }
    Ok(Some(built))
}

#[derive(PartialEq, Eq)]
struct OriginalKey {
    compiler: PathBuf,
    version: Vec<u8>,
    package: Option<Value>,
    source_hash: String,
    targets: Vec<String>,
}

struct Exports {
    key: OriginalKey,
    original: Arc<[u8]>,
    candidate_hash: String,
    candidate: Arc<[u8]>,
}

// Text certificates only. The final evaluation can reuse the same committed
// source's export, but it always replays it in a fresh trusted namespace.
static EXPORTS: Mutex<Option<Exports>> = Mutex::new(None);

#[derive(Clone, Copy)]
pub(super) enum Pass {
    Check,
    Evaluate,
}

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

fn split_signatures(export: &[u8], count: usize) -> (&[u8], Option<Vec<String>>) {
    let Some(raw) = export.strip_prefix(b"signatures:") else {
        return (export, None);
    };
    let Some(at) = raw.iter().position(|b| *b == b'\n') else {
        return (export, None);
    };
    let signatures = serde_json::from_slice::<Vec<String>>(&raw[..at])
        .ok()
        .filter(|types| {
            types.len() == count
                && types
                    .iter()
                    .all(|ty| !ty.trim().is_empty() && ty.len() <= 65536)
        });
    (&raw[at + 1..], signatures)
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
    (commit, pin): (&str, &str),
    env: &Value,
    image: Option<&Compiled>,
) -> Result<super::PreparedStatement> {
    let compiler = compiler(pin, env)?;
    let project = directory()?;
    let version = compile(
        project.path(),
        &compiler,
        &["lean".into(), "--version".into()],
        Duration::ZERO,
        None,
        None,
    )
    .await;
    let version_text = String::from_utf8_lossy(&version.stdout);
    if version.error.is_some()
        || !version.status.is_some_and(|s| s.success())
        || !matching_version(pin, &version.stdout)
    {
        return Err("math_lean_toolchain_unavailable".into());
    }
    let mut statement = json!({
        "schema": "theoremos.statement-check.v1", "authority": "advisory-lean-process",
        "commit": commit, "toolchain": pin, "compilerVersion": version_text.trim(),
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
        let result = compile(
            project.path(),
            &compiler,
            &args,
            Duration::ZERO,
            image,
            None,
        )
        .await;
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
    dependencies: (bool, Option<&Compiled>, Pass),
    (pin, env): (&str, &Value),
    timeout: Duration,
) -> std::result::Result<Vec<Value>, Failure> {
    let (external, image, pass) = dependencies;
    let (modules, _) = sources;
    let mut imports = Imports::resolve_with_base(original, modules, external, image.is_some())
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("native_proof_requires_toolchain_imports"))?;
    if !modules.is_empty() || image.is_some() {
        let checked_imports =
            Imports::for_sources(&[original, source], modules, external, image.is_some())
                .map_err(unavailable)?
                .ok_or_else(|| Failure::new("failed", "native_proof_requires_frozen_imports"))?;
        if image.is_some() {
            // Both exports and the final kernel use the same pinned compiled base.
            imports = checked_imports;
        }
    }
    let compiler = compiler(pin, env).map_err(unavailable)?;
    let runner = Runner {
        compiler,
        start: Instant::now(),
        timeout,
        image,
        frozen_modules: None,
    };
    let trusted = directory().map_err(unavailable)?;
    let version = runner
        .run(trusted.path(), vec!["lean", "--version"], false)
        .await?;
    if !matching_version(pin, &version) {
        return Err(unavailable("math_lean_toolchain_unavailable"));
    }
    let (export_helper, replay_helper) = native_helpers(&version)
        .map(|(export, replay)| (Some(export), Some(replay)))
        .unwrap_or_default();
    if pin != PIN {
        for (file, source) in [
            (
                "LeanExport/Basic.lean",
                include_str!("lean_export/Basic.lean"),
            ),
            (
                "LeanExport/Parse.lean",
                include_str!("lean_export/Parse.lean"),
            ),
        ] {
            let args = stage_module(trusted.path(), file, source, None).map_err(unavailable)?;
            runner
                .run(
                    trusted.path(),
                    args.iter().map(String::as_str).collect(),
                    false,
                )
                .await?;
        }
    }
    let frozen = frozen_modules(&runner, &version, &imports.files, sources).await?;
    let export_runner = Runner {
        frozen_modules: frozen.as_deref(),
        ..runner
    };
    let original_key =
        (modules.is_empty() && (!external || image.is_some())).then(|| OriginalKey {
            compiler: export_runner.compiler.clone(),
            version,
            package: image.map(|base| base.identity.clone()),
            source_hash: super::hash(original),
            targets: targets.to_vec(),
        });
    let candidate_hash = original_key.as_ref().map(|_| super::hash(source));
    let cached = original_key.as_ref().and_then(|key| {
        let slot = EXPORTS.lock().ok()?;
        let saved = slot.as_ref().filter(|saved| &saved.key == key)?;
        let candidate = if matches!(pass, Pass::Evaluate)
            && candidate_hash.as_ref() == Some(&saved.candidate_hash)
        {
            Some(Arc::clone(&saved.candidate))
        } else {
            None
        };
        Some((Arc::clone(&saved.original), candidate))
    });
    let export_input = async |text: &str, file: &str, candidate: bool| {
        let isolated = directory().map_err(unavailable)?;
        if let Some(frozen) = &frozen {
            frozen.link_into(isolated.path()).map_err(unavailable)?;
        }
        if pin != PIN {
            // Stage only the host-built exporter. The candidate can write its own
            // copy and never shares the objects used by the trusted replay.
            let helpers = isolated.path().join(".lake/LeanExport");
            fs::create_dir(&helpers).map_err(unavailable)?;
            for file in
                fs::read_dir(trusted.path().join(".lake/LeanExport")).map_err(unavailable)?
            {
                let file = file.map_err(unavailable)?;
                fs::copy(file.path(), helpers.join(file.file_name())).map_err(unavailable)?;
            }
        }
        fs::write(isolated.path().join("Submission.lean"), text).map_err(unavailable)?;
        let mut args = stage_helper(
            isolated.path(),
            export_helper,
            "./proof-export",
            "Export.lean",
            include_str!("export.lean"),
        )?;
        if file != "library.ndjson" {
            // Read the elaborated environment before exiting Lean. No olean round trip.
            args.push("--elaborate");
            if !candidate {
                args.push("--signatures");
            }
        } else {
            export_runner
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
        }
        args.extend(imports.compiler.iter().map(String::as_str));
        args.push("--");
        if file == "library.ndjson" {
            args.push("--all-local");
            args.extend(imports.files.iter().map(String::as_str));
        } else {
            args.extend(targets.iter().map(String::as_str));
        }
        let export = export_runner.run(isolated.path(), args, candidate).await?;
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
        Ok::<_, Failure>(())
    };
    // The trusted replay reconstructs frozen local modules from their own export.
    if !imports.files.is_empty() {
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
        export_input(&library_root, "library.ndjson", false).await?;
    }
    let original_path = trusted.path().join("original.ndjson");
    let candidate_path = trusted.path().join("candidate.ndjson");
    if let Some((bytes, candidate)) = cached {
        fs::write(&original_path, bytes).map_err(unavailable)?;
        if let Some(bytes) = candidate {
            fs::write(&candidate_path, bytes).map_err(unavailable)?;
        } else {
            export_input(source, "candidate.ndjson", true).await?;
        }
    } else if imports.files.is_empty()
        && image.is_none_or(|base| base.installed)
        && std::thread::available_parallelism().is_ok_and(|cores| cores.get() > 1)
        && std::env::var_os("DEEPSCIENTIST_MATH_LEAN_LOCK").is_none_or(|lock| lock.is_empty())
    {
        // Keep image reads and explicitly locked Lean work sequential.
        let (original, candidate) = tokio::join!(
            export_input(original, "original.ndjson", false),
            export_input(source, "candidate.ndjson", true),
        );
        original?;
        candidate?;
    } else {
        export_input(original, "original.ndjson", false).await?;
        export_input(source, "candidate.ndjson", true).await?;
    }
    let replay_source = include_str!("replay.lean");
    let replay_source = if pin == LEAN_433 {
        std::borrow::Cow::Owned(replay_source.replace(
            "return Environment.ofKernelEnv (← base.toKernelEnv.replay constants)",
            "base.replay constants",
        ))
    } else {
        std::borrow::Cow::Borrowed(replay_source)
    };
    let mut args = stage_helper(
        trusted.path(),
        replay_helper,
        "./proof-replay",
        "Replay.lean",
        &replay_source,
    )?;
    args.extend(imports.compiler.iter().map(String::as_str));
    args.push("--");
    args.extend(targets.iter().map(String::as_str));
    let original_export = fs::read(&original_path).map_err(unavailable)?;
    let (kernel_export, signatures) = split_signatures(&original_export, targets.len());
    if kernel_export.len() != original_export.len() {
        fs::write(&original_path, kernel_export).map_err(unavailable)?;
    }
    let runner = Runner {
        frozen_modules: None,
        ..export_runner
    };
    let bytes = runner.run(trusted.path(), args, true).await?;
    let mut report: Vec<Value> = serde_json::from_slice(&bytes).map_err(unavailable)?;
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
    // The verifier already established exact kernel type equality. Use the
    // notation from the frozen original's elaboration when displaying that type.
    if let Some(signatures) = signatures {
        for (row, ty) in report.iter_mut().zip(signatures) {
            row["type"] = ty.trim().into();
        }
    }
    let reusable = if let (Pass::Check, Some(key), Some(candidate_hash)) =
        (pass, original_key, candidate_hash)
        && report.iter().all(|row| {
            row["axioms"]
                .as_array()
                .is_some_and(|axioms| axioms.iter().all(super::foundational))
        })
        && let Ok(candidate) = fs::read(candidate_path)
    {
        Some(Exports {
            key,
            original: original_export.into(),
            candidate_hash,
            candidate: candidate.into(),
        })
    } else {
        None
    };
    // Cleanup belongs to the verification result: never publish success if it failed.
    trusted.close().map_err(unavailable)?;
    if let Some(saved) = reusable
        && let Ok(mut slot) = EXPORTS.lock()
    {
        *slot = Some(saved);
    }
    Ok(report)
}
