//! Verify a recovery group inside a disposable projection of the canonical commit.
mod isolated;
pub mod seed;
use super::{Check, Recheck, Result, checkout::Git};
use crate::knowledge::enrichment::{declaration_exports, declaration_query};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{OpenOptionsExt, symlink},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use theoremos_lean::{
    configuration::canonical,
    constraints, declarations,
    environment::{self, Env},
    health, packages, sources, verification,
    worker::{self, Cancellation},
};
use theoremos_solver::{
    projection::{self, fingerprints},
    receipts,
};
use tokio::{
    runtime::{Builder, Runtime},
    signal::unix::{SignalKind, signal},
};

const BOUND: &str = "deepscientist.mathematics.verification-batch/v1";
const CANCELLED: &str = "This operation was aborted";
const VERIFIED: &str = "kernel_verified";
const PREVIEW: usize = 12_000;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn random() -> Result<String> {
    let mut bytes = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn required<'a>(value: &'a Value, key: &str) -> Result<&'a str> {
    value[key]
        .as_str()
        .ok_or("math_recovery_identity_changed".into())
}

fn execution(runtime: &Runtime) -> Result<Cancellation> {
    runtime.block_on(async {
        let mut stop = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let (send, receive) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            tokio::select! { _ = stop.recv() => (), _ = interrupt.recv() => () };
            let _ = send.send(true);
        });
        Ok(Cancellation::new(receive))
    })
}

fn bind(project: &Path, cache: &Path) -> Result<()> {
    let lake = project.join(".lake");
    canonical(&lake)?;
    fs::create_dir_all(&lake)?;
    let link = lake.join("packages");
    match fs::symlink_metadata(&link) {
        Ok(info) if info.is_dir() => return Ok(()),
        Ok(info) if info.file_type().is_symlink() => {
            if link.canonicalize().is_ok_and(|existing| existing == cache) {
                return Ok(());
            }
            fs::remove_file(&link)?;
        }
        Ok(_) => return Err("math_lean_packages_not_directory".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(symlink(cache, link)?)
}

pub fn run(
    output: &Path,
    trusted_packages: &str,
    timeout: Option<Duration>,
    mut progress: impl FnMut(Value),
) -> Result<Value> {
    let git_env: HashMap<String, String> = std::env::vars().collect();
    let host: Env = git_env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone().into()))
        .collect();
    let home = std::env::home_dir().unwrap_or_default();
    let entry = host
        .get("DEEPSCIENTIST_MATH_ENV_FILE")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || home.join(".config/deepscientist-math/math.env"),
            PathBuf::from,
        );
    let mut env = environment::resolve(
        host,
        entry.to_str().ok_or("math_path_invalid")?,
        &[home.to_string_lossy().into()],
    )?;
    env.insert(
        "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS".into(),
        trusted_packages.into(),
    );
    let opened = super::open(output, &git_env)?;
    let workspace = Path::new(required(&opened, "worktree")?);
    let project = workspace.join(required(&opened["state"]["problem"], "projectRelative")?);
    let git = Git::new(&git_env)?;
    let exclude = workspace.join(git.run(workspace, &["rev-parse", "--git-path", "info/exclude"])?);
    let rule = format!(
        "/{}/.lake/",
        required(&opened["state"]["problem"], "projectRelative")?
    );
    if !fs::read_to_string(&exclude)?
        .lines()
        .any(|line| line == rule)
    {
        writeln!(OpenOptions::new().append(true).open(exclude)?, "\n{rule}")?;
    }
    let cache = health::verified_packages(&project, &env)?
        .map(|(root, _)| root)
        .or_else(|| packages::verified_cache(&project, &project, trusted_packages))
        .ok_or("math_lake_packages_unavailable")?;
    bind(&project, &cache)?;
    let runtime = Builder::new_current_thread().enable_all().build()?;
    let cancel = execution(&runtime)?;
    let mut check = Recheck::start(opened, &git_env, &env)?;
    let runner = Runner {
        runtime,
        env,
        cache: Some(cache),
        cancel,
        timeout,
    };
    let checked = (|| -> Result<()> {
        loop {
            runner.cancellation()?;
            let Some(mut batch) = check.next_batch()? else {
                return Ok(());
            };
            loop {
                let requests = batch["requests"]
                    .as_array()
                    .ok_or("math_recovery_check_failed")?;
                if batch["progress"] == true {
                    progress(
                        json!({"event":"recovery_check","tasks":requests.iter().map(|r| r["task"]["id"].clone()).collect::<Vec<_>>()}),
                    );
                }
                let result = runner.check(&mut check, requests);
                runner.cancellation()?;
                let next = match result {
                    Ok(results) => check.checked(results)?,
                    Err(error) => check.rejected(&error.to_string())?,
                };
                let Some(more) = next else { break };
                batch = more;
            }
        }
    })();
    if let Err(error) = checked {
        check.interrupt()?;
        return Err(error);
    }
    Ok(check.result())
}

pub(super) struct Prepared {
    pub problem: Value,
    pub originals: Vec<(String, String)>,
    pub projected: Value,
    pub expected: Value,
}

struct CheckedProjection {
    targets: Vec<Target>,
    results: Vec<Value>,
    batch: Value,
    attributions: Vec<Value>,
}
struct Runner {
    runtime: Runtime,
    env: Env,
    cache: Option<PathBuf>,
    cancel: Cancellation,
    timeout: Option<Duration>,
}

impl Runner {
    fn cancellation(&self) -> Result<()> {
        self.runtime.block_on(tokio::task::yield_now());
        if self.cancel.stopped() {
            return Err(CANCELLED.into());
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn projection(
        &self,
        git: &Git,
        worktree: &Path,
        canonical: &str,
        problem: &Value,
        projected: &Value,
        expected: Value,
        message: &str,
        isolate_modules: bool,
        targets: impl FnOnce(&Path) -> Result<Vec<Target>>,
    ) -> Result<CheckedProjection> {
        let relative = required(problem, "projectRelative")?;
        let temp_root = std::env::var_os("TMPDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let local = PathBuf::from("/data/lzh/default-storage/tmp");
                if local.is_dir() {
                    local
                } else {
                    std::env::temp_dir()
                }
            });
        let holder = tempfile::Builder::new()
            .prefix("theoremos-recheck-")
            .tempdir_in(temp_root)?;
        let checkout = holder.path().join("worktree");
        let checkout_name = checkout.to_str().ok_or("math_path_invalid")?;
        git.run(
            worktree,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                checkout_name,
                canonical,
            ],
        )?;
        let result = (|| {
            let checkout = checkout.as_path();
            let project = checkout.join(relative);
            let project_name = project.to_str().ok_or("math_path_invalid")?;
            git.check(checkout, problem)?;
            for (file, source) in projected.as_object().unwrap() {
                fs::write(
                    project.join(file),
                    source.as_str().ok_or("math_task_source_invalid")?,
                )?;
            }
            git.run(
                checkout,
                &[
                    "rm",
                    "--quiet",
                    "--force",
                    "--ignore-unmatch",
                    "--",
                    "RESEARCH.md",
                ],
            )?;
            let owned = super::checkout::owned(problem)?;
            let mut add = vec!["add", "--"];
            add.extend(owned.iter().map(String::as_str));
            git.run(checkout, &add)?;
            git.run(
                checkout,
                &[
                    "-c",
                    "user.name=DeepScientist Math",
                    "-c",
                    "user.email=math@localhost",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "commit",
                    "--allow-empty",
                    "--quiet",
                    "--no-gpg-sign",
                    "-m",
                    message,
                ],
            )?;
            let commit = git.run(checkout, &["rev-parse", "HEAD"])?;
            if let Some(cache) = &self.cache {
                bind(&project, cache)?;
                // The sandbox derives path overrides from the pinned manifest, so Lake never
                // refreshes the read-only dependency tree while running a recovered proof.
                let override_file = project.join(".lake/package-overrides.json");
                theoremos_lean::configuration::canonical(&override_file)?;
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&override_file)?;
                writeln!(file, r#"{{"schemaVersion":"1.2.0","packages":[]}}"#)?;
            }
            let run = Verification {
                runner: self,
                project: &project,
                project_name,
                commit: &commit,
                session: random()?,
                started: now(),
                clock: Instant::now(),
                expected,
                isolate_modules,
            };
            let targets = targets(&project)?;
            let items = targets.iter().map(Target::item).collect::<Vec<_>>();
            let mut results = vec![Value::Null; targets.len()];
            let mut visited = HashSet::new();
            for (index, target) in targets.iter().enumerate() {
                if !visited.insert(target.file.as_str()) {
                    continue;
                }
                let indexes = (index..targets.len())
                    .filter(|&i| targets[i].file == target.file)
                    .collect::<Vec<_>>();
                let reinspect = || -> Result<bool> {
                    // The projected source and Lake configuration must still match the bound commit after the compiler exits.
                    Ok(git
                        .run(checkout, &["diff", "--name-only", &commit, "--", relative])?
                        .is_empty())
                };
                run.file(
                    &target.file,
                    &target.source,
                    &targets,
                    &indexes,
                    &mut results,
                    reinspect,
                )?;
            }
            let status = if results.iter().all(|r| r["status"] == VERIFIED) {
                VERIFIED
            } else if results.iter().any(|r| r["status"] == "failed") {
                "failed"
            } else if results.iter().any(|r| r["status"] == "blocked") {
                "blocked"
            } else {
                "unavailable"
            };
            let batch = json!({"schema":BOUND,"sessionId":run.session,"status":status,"targetCommit":commit,
            "events":[],"startedAt":run.started,"checkedAt":now(),"durationMs":run.clock.elapsed().as_millis() as u64});
            let attributions = receipts::attribute(&batch, &commit, &items, &results)
                .ok_or("math_task_check_identity_changed")?;
            self.cancellation()?;
            Ok(CheckedProjection {
                targets,
                results,
                batch,
                attributions,
            })
        })();
        git.run(worktree, &["worktree", "remove", "--force", checkout_name])?;
        result
    }

    fn check(&self, check: &mut Recheck, requests: &[Value]) -> Result<Vec<Check>> {
        let compact = requests.len() == 1;
        let result = self.attempt(check, requests, compact)?;
        if result
            .iter()
            .any(|evidence| receipts::retry_full_projection(&evidence.proof))
        {
            return self.attempt(check, requests, false);
        }
        Ok(result)
    }

    fn attempt(
        &self,
        check: &mut Recheck,
        requests: &[Value],
        compact: bool,
    ) -> Result<Vec<Check>> {
        let Prepared {
            problem,
            originals: original_sources,
            projected,
            expected,
        } = check.prepare(requests)?;
        let relative = required(&problem, "projectRelative")?;
        let mut compacted = false;
        let projected = if compact {
            let small = projection::compact(
                &problem["declarations"],
                projected.as_object().unwrap(),
                &requests[0]["task"],
                &[],
                &[],
            )?;
            compacted = projected != Value::Object(small.clone());
            Value::Object(small)
        } else {
            projected
        };
        let message = format!(
            "Check cooperative tasks {}",
            requests
                .iter()
                .filter_map(|req| req["task"]["id"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        let CheckedProjection {
            targets,
            results,
            batch,
            attributions,
        } = self.projection(
            &check.git,
            &check.worktree,
            &check.canonical,
            &problem,
            &projected,
            expected,
            &message,
            false,
            |project| {
                requests
                    .iter()
                    .map(|req| Target::new(req, project))
                    .collect()
            },
        )?;
        let git = &check.git;
        let source_digest =
            super::super::digest(theoremos_lean::configuration::canonical_json(&json!(
                original_sources
                    .iter()
                    .map(|(file, text)| json!([file, super::super::digest(text)]))
                    .collect::<Vec<_>>()
            )));
        let imports = imports(&problem, &original_sources, &projected)?;
        let mut reference_files = Vec::new();
        for file in problem["trustedFiles"]
            .as_object()
            .unwrap()
            .keys()
            .filter(|file| file.ends_with(".lean"))
        {
            if !original_sources.iter().any(|(owned, _)| owned == file) {
                reference_files.push((
                    file.clone(),
                    git.source(
                        &check.worktree,
                        &check.canonical,
                        &format!("{relative}/{file}"),
                    )?,
                ));
            }
        }
        reference_files.extend(
            original_sources
                .into_iter()
                .filter(|(file, _)| file.ends_with(".lean")),
        );
        let fingerprints = fingerprints::Snapshot::new(reference_files);
        targets.into_iter().zip(results).zip(attributions).map(|((target, result), attribution)| {
            let passed = attribution["passed"] == true;
            let mut verification = batch.clone();
            verification["status"] = attribution["status"].clone();
            verification["results"] = json!([&result]);
            let attributable = attribution["bound"] == true && (passed
                || matches!(verification["status"].as_str(), Some("blocked"|"unavailable"))
                || receipts::deterministic_failure(&verification)
                || (requests.len() == 1 && receipts::resource_limited(&verification)));
            let mut proof = json!({"commit":check.canonical,"sourceDigest":source_digest,"passed":passed,"verification":verification,
                "taskDigest":target.digest,"seedCommit":check.canonical,"changes":[]});
            if !imports.is_empty() { proof["imports"] = json!(imports); }
            if compacted { proof["projectionMode"] = "compact".into(); }
            if passed {
                if let Some(references) = proof_references(&target, &result, &fingerprints, &check.canonical, &check.state["environmentDigest"])? {
                    proof["references"] = references;
                }
            } else {
                let hints = check.observe(&target.task)?;
                if hints["hints"].as_array().is_some_and(|a| !a.is_empty()) {
                    proof["projectionDependencyHints"] = hints["hints"].clone();
                }
            }
            Ok(Check { proof, attributed: attributable })
        }).collect()
    }
}

fn imports(
    problem: &Value,
    originals: &[(String, String)],
    projected: &Value,
) -> Result<Vec<Value>> {
    let mut diffs = Vec::new();
    for (file, original) in originals.iter().filter(|(file, _)| file.ends_with(".lean")) {
        let before = constraints::proof_imports(problem, original)?;
        let after = constraints::proof_imports(problem, required(projected, file)?)?;
        diffs.extend(
            after
                .into_iter()
                .filter(|module| !before.contains(module))
                .map(|module| json!({"file":file,"module":module})),
        );
    }
    Ok(diffs)
}

fn proof_references(
    target: &Target,
    result: &Value,
    snapshot: &fingerprints::Snapshot,
    canonical: &str,
    environment: &Value,
) -> Result<Option<Value>> {
    let Some(mut references) = result.get("declarationReferences").cloned() else {
        return Ok(None);
    };
    let root = json!({"file":target.file,"name":target.name});
    let refs = [&references["statement"], &references["proof"]]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .cloned()
        .map(serde_json::from_value)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let Some(mut inputs) =
        snapshot.inputs(&serde_json::from_value(root.clone())?, &refs, false, false)
    else {
        return Ok(None);
    };
    inputs.sort_by(|a, b| {
        a["file"]
            .as_str()
            .cmp(&b["file"].as_str())
            .then(a["name"].as_str().cmp(&b["name"].as_str()))
    });
    references["root"] = root;
    references["sourceCommit"] = canonical.into();
    references["environmentDigest"] = environment.clone();
    references["contextDigest"] = snapshot.context_digest.as_str().into();
    references["inputs"] = inputs.into();
    Ok(Some(references))
}

struct Target {
    task: Value,
    file: String,
    name: String,
    digest: String,
    header: String,
    source: String,
    index: String,
}
impl Target {
    fn new(request: &Value, project: &Path) -> Result<Self> {
        let task = &request["task"];
        let file = required(task, "proofPath")?;
        let name = required(task, "theoremName")?;
        let source = fs::read_to_string(project.join(file))?;
        let last = name.rsplit('.').next();
        let region = declarations::scan(&source, declarations::Mode::Named)
            .into_iter()
            .find(|r| r.name == name || r.name.rsplit('.').next() == last)
            .ok_or("math_task_missing_declaration")?;
        Ok(Self {
            task: task.clone(),
            file: file.into(),
            name: name.into(),
            digest: required(&request["assignment"], "taskDigest")?.into(),
            header: super::super::digest(region.declaration_type),
            source,
            index: random()?,
        })
    }

    fn query(&self) -> Value {
        let id = &self.index;
        json!({"name":self.name,"localName":self.name.rsplit('.').next(),
            "declarationBegin":format!("DEEPSCIENTIST_DECL_BEGIN_{id}"),"declarationEnd":format!("DEEPSCIENTIST_DECL_END_{id}"),
            "axiomBegin":format!("DEEPSCIENTIST_AXIOMS_BEGIN_{id}"),"axiomEnd":format!("DEEPSCIENTIST_AXIOMS_END_{id}"),
            "referenceMarker":format!("DS_DECL_REFERENCES_{id}:")})
    }

    fn item(&self) -> Value {
        json!({"theoremName":self.name,"proofPath":self.file,"statementHash":self.digest,"leanStatementHash":self.digest,
            "expectedSourceDeclarationHash":self.header,"claim":"statement"})
    }
}

struct Verification<'a> {
    runner: &'a Runner,
    project: &'a Path,
    project_name: &'a str,
    commit: &'a str,
    session: String,
    started: u64,
    clock: Instant,
    expected: Value,
    isolate_modules: bool,
}

static DRAFT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)(?:(sorry)(?-u:\b)|(admit)(?-u:\b)|axiom\s+([A-Za-z0-9_'.]+))").unwrap()
});
static MODULE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_']*(\.[A-Za-z_][A-Za-z0-9_']*)*$").unwrap());

struct Draft {
    sorry: u32,
    admit: u32,
    axioms: Vec<String>,
}

impl Draft {
    fn inspect(source: &str) -> Self {
        let mut draft = Self {
            sorry: 0,
            admit: 0,
            axioms: Vec::new(),
        };
        for capture in DRAFT.captures_iter(&declarations::masked(source)) {
            if capture.get(1).is_some() {
                draft.sorry += 1;
            } else if capture.get(2).is_some() {
                draft.admit += 1;
            } else if draft.axioms.len() < 64 {
                draft.axioms.push(capture[3].into());
            }
        }
        draft
    }

    fn reject(&self) -> Option<String> {
        if self.sorry != 0 || self.admit != 0 {
            Some("Proof source contains sorry or admit.".into())
        } else if !self.axioms.is_empty() {
            Some(format!(
                "Proof source declares explicit axioms: {}.",
                self.axioms.join(", ")
            ))
        } else {
            None
        }
    }
}

pub(super) fn stdout_for_query(result: &Value) -> String {
    // Lean --json writes marked #eval/#check/#print messages as JSON records.
    // Keep their actual payload, including embedded newlines.
    result["stdout"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .map(|line| {
            if let Ok(value) = serde_json::from_str::<Value>(line)
                && value["severity"] == "info"
                && let Some(text) = value["data"].as_str()
            {
                return text.to_owned();
            }
            line.to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn preview(text: &str) -> &str {
    &text[..text.floor_char_boundary(text.len().min(PREVIEW))]
}

impl Verification<'_> {
    fn file(
        &self,
        file: &str,
        source: &str,
        targets: &[Target],
        indexes: &[usize],
        results: &mut [Value],
        current: impl FnOnce() -> Result<bool>,
    ) -> Result<()> {
        let draft = Draft::inspect(source);
        let (command_name, toolchain) = match theoremos_lean::configuration::lakefile(self.project)
        {
            Some(lake) => ("lake", json!({"lean":"lake","lake":lake})),
            None => ("lean", json!({"lean":"lean"})),
        };
        let queries = indexes
            .iter()
            .map(|&i| targets[i].query())
            .collect::<Vec<_>>();
        let mut exports = Value::Null;
        let command = if let Some(message) = draft.reject() {
            json!({"status":"failed","verifier":"lean-kernel","error":message})
        } else {
            let (mut process, parsed) = self.compile(file, source, &queries)?;
            if !current()? {
                process["exitCode"] = Value::Null;
                process["errorMessage"] =
                    "Lean verification source changed during compilation.".into();
            } else {
                exports = parsed;
            }
            let mut checked = verification::classify(
                &process,
                command_name,
                self.project_name,
                self.runner.cache.as_deref().and_then(Path::to_str),
                false,
                exports["error"].as_str(),
            );
            for key in ["stdout", "stderr"] {
                if let Some(text) = process[key].as_str().filter(|s| !s.is_empty()) {
                    checked[if key == "stdout" {
                        "stdoutPreview"
                    } else {
                        "stderrPreview"
                    }] = preview(text).into();
                }
            }
            checked
        };
        for &index in indexes {
            let target = &targets[index];
            let name = &target.name;
            let mut row = command.clone();
            let axioms = exports["axioms"][name]
                .as_array()
                .cloned()
                .unwrap_or_else(|| draft.axioms.iter().cloned().map(Value::from).collect());
            let unsupported = axioms
                .iter()
                .filter_map(Value::as_str)
                .filter(|a| !matches!(*a, "Classical.choice" | "choice" | "Quot.sound" | "propext"))
                .collect::<Vec<_>>();
            if row["status"] == VERIFIED && !unsupported.is_empty() {
                row["status"] = "failed".into();
                row["error"] = format!(
                    "Theorem depends on non-foundational Lean axioms: {}.",
                    unsupported.join(", ")
                )
                .into();
            }
            let metadata = json!({"targetCommit": self.commit,"statementHash":target.digest,"leanStatementHash":target.digest,
                "claim":"statement","proofHash":super::super::digest(source),"proofPath":target.file,
                "theoremName":name,"sourceDeclarationHash":target.header,
                "statementBinding":"caller-bound-to-committed-declaration","toolchain":toolchain,
                "goalsRemaining": if row["status"] == VERIFIED {0} else {1}, "sorryCount":draft.sorry,"admitCount":draft.admit,
                "axioms":axioms,"checkedAt":now(),"checkId":format!("check-{}",index+1),"sessionId":self.session});
            row.as_object_mut()
                .unwrap()
                .extend(metadata.as_object().unwrap().clone());
            row["theoremDeclarationHash"] = exports["hashes"][name]
                .as_str()
                .unwrap_or(&target.header)
                .into();
            for (key, table) in [
                ("elaboratedDeclarationType", "types"),
                ("declarationReferences", "references"),
            ] {
                if let Some(value) = exports[table].get(name) {
                    row[key] = value.clone()
                }
            }
            row["receiptId"] = receipts::receipt_id(&row).into();
            results[index] = row;
        }
        Ok(())
    }

    fn compile(&self, file: &str, source: &str, queries: &[Value]) -> Result<(Value, Value)> {
        sources::validate(self.project_name, &[file.to_owned()])?;
        let modules = sources::graph(self.project_name, &[file.to_owned()])?;
        let Some(module) = modules
            .last()
            .filter(|m| m.file == file && MODULE.is_match(&m.module))
        else {
            return Err("Helper proof path cannot be represented as a Lake module target.".into());
        };
        let references = modules
            .iter()
            .map(|m| json!({"file":m.file,"module":m.module}))
            .collect::<Vec<_>>();
        let options = json!({"moduleName":module.module,"referenceModules":references,"expectedDeclarationTypes":self.expected});
        let program = declaration_query(source, queries, Some(&options))?;
        let runtime = &self.runner.runtime;
        let env = &self.runner.env;
        let cancel = &self.runner.cancel;
        let started = Instant::now();
        let timeout = self
            .runner
            .timeout
            .map(|limit| limit.min(Duration::from_secs(3600).saturating_sub(self.clock.elapsed())));
        if self.isolate_modules {
            return isolated::compile(self, &modules, file, &program, queries);
        }
        let dependencies = runtime.block_on(worker::files(
            self.project,
            &[file.into()],
            env.clone(),
            timeout,
            cancel.clone(),
            |_| {},
        ))?;
        if dependencies["exitCode"] != 0 {
            return Ok((dependencies, Value::Null));
        }
        let remaining = timeout.map(|limit| limit.saturating_sub(started.elapsed()));
        let query = Path::new(file)
            .parent()
            .unwrap_or(Path::new(""))
            .join(format!(".theoremos-recheck-{}.lean", random()?));
        let absolute = self.project.join(&query);
        let mut handle = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&absolute)?;
        handle.write_all(program.as_bytes())?;
        drop(handle);
        let result = runtime.block_on(worker::generated_query(
            self.project,
            query.to_str().ok_or("math_path_invalid")?,
            env.clone(),
            remaining,
            cancel.clone(),
        ));
        fs::remove_file(absolute)?;
        let process = result?;
        let parsed = if process["exitCode"] == 0 {
            let files = modules.iter().map(|m| &m.file).collect::<Vec<_>>();
            declaration_exports(
                &stdout_for_query(&process),
                queries,
                &json!({"files":files}),
            )?
        } else {
            Value::Null
        };
        Ok((process, parsed))
    }
}
