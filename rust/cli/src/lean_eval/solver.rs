//! The solver sees only the public tree. The official evaluator sees the frozen benchmark.
use super::{Result, binding, digest, error, new_file, receipt, workspace};
use crate::list_lean_eval::{self as catalog, BOARD, PIN};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{
    configuration::canonical_json,
    constraints, declarations, packages,
    sandbox::{self, Bwrap},
    tools,
};
use theoremos_solver::{
    proof::checkpoint::{Git, checkpoint, ownership},
    receipts,
};
use theoremos_supervision::capture;
use tokio::process::Command;

const SCHEMA: &str = "deepscientist.mathematics.lean-eval-bootstrap-receipt.v1";
const MANIFESTS: [&str; 2] = [
    ".deepscientist/math/official-manifest.json",
    ".deepscientist/math/official-manifest.authority.json",
];
const INVALID: &str = "lean_eval_solver_binding_changed";

pub(crate) fn matches(value: &Value) -> bool {
    value["schema"] == SCHEMA || value["kind"] == "lean-eval"
}

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| INVALID.into())
}

fn path<'a>(value: &'a Value, field: &str) -> Result<&'a Path> {
    Ok(Path::new(string(value, field)?))
}

fn read_json(file: &Path) -> Result<Value> {
    crate::build::canonical(file).map_err(error)?;
    serde_json::from_slice(&fs::read(file).map_err(error)?).map_err(error)
}

fn authenticated(receipt: &Value, workspace: &Path) -> Result<(Value, Value)> {
    let root = path(receipt, "sourceProjectRoot")?;
    let verifier = path(receipt, "verifierProjectRoot")?;
    let pin = string(receipt, "benchmarkCommit")?;
    let id = string(receipt, "problemId")?;
    let git_dir = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    if !root.is_dir()
        || !verifier.is_dir()
        || super::git_text(root, &git_dir)? != super::git_text(verifier, &git_dir)?
    {
        return Err(INVALID.into());
    }
    for dir in [root, verifier] {
        if super::git_text(dir, &["rev-parse", "--show-toplevel"])? != dir.to_string_lossy()
            || super::git_text(dir, &["rev-parse", "--abbrev-ref", "HEAD"])? != "HEAD"
            || super::git_text(dir, &["rev-parse", "HEAD"])? != pin
        {
            return Err(INVALID.into());
        }
    }
    let credits = if receipt["leaderboardSource"] == BOARD {
        let board = read_json(&workspace.join(".deepscientist/leaderboard.json"))?;
        let (credits, date) = catalog::parsed_board(&board)?;
        if receipt["leaderboardGeneratedAt"] != date
            || receipt["leaderboardHash"] != digest(serde_json::to_vec(&credits).map_err(error)?)
        {
            return Err(INVALID.into());
        }
        credits
    } else if receipt["benchmarkProfile"].is_string() {
        Vec::new()
    } else {
        return Err(INVALID.into());
    };
    let (hash, entries) = catalog::read_catalog(root, pin, &credits)?;
    let entry = entries
        .into_iter()
        .find(|entry| entry["id"] == id)
        .ok_or(INVALID)?;
    let generated = string(&entry, "generatedPath")?;
    if receipt["catalogHash"] != hash
        || path(receipt, "projectRoot")? != workspace.join(generated)
        || (receipt["evaluationMode"] != "benchmark"
            && (entry["activeV1"] != true
                || entry["visible"] != true
                || entry["status"] != "active"
                || entry["acceptedCreditCount"] != 0))
    {
        return Err(INVALID.into());
    }
    let notes: toml::Table = toml::from_str(&super::git_text(
        root,
        &["show", &format!("{pin}:manifests/problems/{id}.toml")],
    )?)
    .map_err(error)?;
    let binding = binding::bind(
        verifier,
        &entry,
        pin,
        notes
            .get("notes")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .unwrap_or(""),
    )?;
    if binding.contract != receipt["contract"]
        || binding.obligations != receipt["publicObligations"]
    {
        return Err(INVALID.into());
    }
    let temp = tempfile::tempdir().map_err(error)?;
    let mut view = workspace::materialize(
        root,
        temp.path(),
        &entry,
        pin,
        receipt["certificateSlots"].as_f64().unwrap_or(0.) as usize,
        receipt["theoryModules"].as_f64().unwrap_or(0.) as usize,
        "",
    )?;
    let mut seed = BTreeMap::new();
    for name in view.trusted.iter().chain(&view.owned) {
        seed.insert(
            name.clone(),
            digest(fs::read(temp.path().join(name)).map_err(error)?),
        );
    }
    if let Some(files) = receipt["libraryPack"]["files"].as_object() {
        for (file, hash) in files {
            if seed
                .insert(file.clone(), hash.as_str().ok_or(INVALID)?.to_owned())
                .is_some()
            {
                return Err(INVALID.into());
            }
            view.owned.push(file.to_owned());
        }
        view.owned
            .sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    }
    if receipt["solverOwnedFiles"] != json!(view.owned)
        || receipt["trustedFiles"] != json!(view.trusted)
    {
        return Err(INVALID.into());
    }
    Ok((entry, json!(seed)))
}

pub(crate) async fn reference(
    workspace: &Path,
    raw: &Value,
    env: &HashMap<String, String>,
) -> Result<Value> {
    let root = workspace.to_owned();
    let settings = env.clone();
    let (receipt, entry, seed, manifest_hashes) = tokio::task::spawn_blocking(move || {
        let receipt =
            theoremos_library::lean_eval::read(&root.join("active-problem.json"), PIN, &settings)?;
        let (entry, seed) = authenticated(&receipt, &root)?;
        let verifier = path(&receipt, "verifierProjectRoot")?;
        let hashes = MANIFESTS
            .into_iter()
            .map(|name| {
                fs::read(verifier.join(name))
                    .map(|bytes| (name, digest(bytes)))
                    .map_err(error)
            })
            .collect::<Result<BTreeMap<_, _>>>()?;
        Ok::<_, String>((receipt, entry, seed, hashes))
    })
    .await
    .map_err(error)??;
    if receipt != *raw {
        return Err(INVALID.into());
    }
    let mut problem =
        theoremos_solver::problem::from_authenticated_receipt(workspace, &receipt, env).await?;
    problem["leanEval"] = json!({
        "benchmarkCommit": receipt["benchmarkCommit"],
        "evaluationMode": receipt["evaluationMode"],
        "verifierRoot": receipt["verifierProjectRoot"],
        "statementRevision": entry["statementRevision"],
        "manifestDigests": manifest_hashes,
    });
    Ok(json!({"receipt":receipt,"problem":problem,"seed":seed}))
}

pub(crate) async fn receipt_current(problem: &Value, env: &HashMap<String, String>) -> Result<()> {
    let file = path(problem, "activeProblemPath")?.to_owned();
    let settings = env.clone();
    let receipt = tokio::task::spawn_blocking(move || {
        theoremos_library::lean_eval::read(&file, PIN, &settings)
    })
    .await
    .map_err(error)??;
    if digest(canonical_json(&receipt)) != problem["receiptDigest"] {
        return Err(INVALID.into());
    }
    Ok(())
}

fn package_cache(problem: &Value, project: &Path, env: &Value) -> Result<Option<PathBuf>> {
    let manifest = read_json(&project.join("lake-manifest.json"))?;
    let dependencies = manifest["packages"].as_array().ok_or(INVALID)?;
    if dependencies.is_empty() {
        return Ok(None);
    }
    let trusted = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
        .as_str()
        .unwrap_or("");
    let solver = path(problem, "workspace")?.join(string(problem, "projectRelative")?);
    let source = path(problem, "sourceRepository")?;
    packages::verified_cache(&solver, project, trusted)
        .or_else(|| packages::verified_cache(source, project, trusted))
        .map(Some)
        .ok_or_else(|| "lean_eval_pinned_packages_unavailable".into())
}

pub(crate) fn prepare(problem: &Value, project: &Path, env: &Value) -> Result<()> {
    if let Some(cache) = package_cache(problem, project, env)? {
        let manifest = read_json(&project.join("lake-manifest.json"))?;
        workspace::write_overrides(project, &manifest, cache.to_str().ok_or(INVALID)?)?;
    }
    Ok(())
}

struct Snapshot {
    project: tempfile::TempDir,
    sources: BTreeMap<String, String>,
    digest: String,
}

fn copy_file(path: &Path, contents: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or(INVALID)?).map_err(error)?;
    fs::write(path, contents).map_err(error)
}

async fn snapshot(git: &Git<'_>, problem: &Value, commit: &str) -> Result<Snapshot> {
    ownership(git, problem, commit).await?;
    let project = tempfile::tempdir().map_err(error)?;
    let relative = string(problem, "projectRelative")?;
    let mut sources = BTreeMap::new();
    let mut hashes = Vec::new();
    for (file, trusted) in problem["trustedFiles"]
        .as_object()
        .ok_or(INVALID)?
        .keys()
        .map(|name| (name.as_str(), true))
        .chain(
            problem["ownedFiles"]
                .as_array()
                .ok_or(INVALID)?
                .iter()
                .filter_map(|name| name.as_str().map(|name| (name, false))),
        )
    {
        let bytes = git.blob(commit, &format!("{relative}/{file}")).await?;
        copy_file(&project.path().join(file), &bytes)?;
        if !trusted {
            hashes.push((file, digest(&bytes)));
            sources.insert(file.to_owned(), String::from_utf8(bytes).map_err(error)?);
        }
    }
    constraints::check(project.path(), problem).map_err(error)?;
    Ok(Snapshot {
        project,
        sources,
        digest: digest(serde_json::to_vec(&hashes).map_err(error)?),
    })
}

#[derive(PartialEq, Eq)]
struct SandboxInputs {
    toolchain: PathBuf,
    packages: Option<PathBuf>,
}

async fn sandbox_inputs(project: &Path, problem: &Value, env: &Value) -> Result<SandboxInputs> {
    let home = Path::new(env["HOME"].as_str().unwrap_or(""));
    let elan = tools::trusted_home(env, env, home).ok_or("lean_eval_toolchain_unavailable")?;
    let bin = tools::selected_bin(project, env, &elan)
        .await
        .ok_or("lean_eval_toolchain_unavailable")?;
    Ok(SandboxInputs {
        toolchain: bin
            .parent()
            .ok_or("lean_eval_toolchain_unavailable")?
            .to_owned(),
        packages: package_cache(problem, project, env)?,
    })
}

async fn sandbox_run(
    project: &Path,
    inputs: &SandboxInputs,
    env: &Value,
    command: &str,
    args: Vec<String>,
    timeout: Duration,
) -> Result<Value> {
    let runtime = env["DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT"]
        .as_str()
        .and_then(|root| fs::canonicalize(root).ok())
        .filter(|root| root.is_dir());
    let comparator = command == "lake" && args == ["test"];
    let candidate_build = command == "lake" && args.first().is_some_and(|arg| arg == "build");
    let mut spec = Bwrap {
        candidate_root: project.to_string_lossy().into_owned(),
        toolchain_root: inputs.toolchain.to_string_lossy().into_owned(),
        toolchain_bin: "/toolchains/elan/bin".into(),
        runtime_root: if comparator {
            runtime
                .map(|root| root.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            String::new()
        },
        command: command.into(),
        command_args: args,
        ..Default::default()
    };
    let overrides = tempfile::tempdir().map_err(error)?;
    fs::create_dir_all(project.join(".lake")).map_err(error)?;
    if let Some(cache) = &inputs.packages {
        sandbox::package_mount(project, project)?;
        let files = sandbox::package_files(
            project,
            Path::new("/workspace"),
            cache,
            None,
            overrides.path(),
            true,
        )?
        .ok_or("lean_eval_pinned_packages_unavailable")?;
        spec.lake_packages_path = cache.to_string_lossy().into_owned();
        spec.lake_package_overrides_path = Some(files.overrides.to_string_lossy().into_owned());
        spec.lake_manifest_path = files
            .manifest
            .map(|file| file.to_string_lossy().into_owned());
    }
    let lock = env["DEEPSCIENTIST_MATH_LEAN_LOCK"]
        .as_str()
        .filter(|value| !value.is_empty());
    let build_threads = if lock.is_none() {
        std::thread::available_parallelism().map_or(1, |cores| cores.get().min(4))
    } else {
        1
    };
    if comparator
        && build_threads > 1
        && spec.runtime_root.is_empty()
        && inputs.toolchain.join("bin/landrun").is_file()
    {
        let tools = overrides.path().join("tools");
        new_file(
            &tools.join("theoremos-landrun-build"),
            include_bytes!("landrun-build.sh"),
            0o500,
        )?;
        spec.runtime_root = tools.to_string_lossy().into_owned();
        spec.command = "/usr/bin/env".into();
        spec.command_args.splice(
            ..0,
            [
                "COMPARATOR_LANDRUN=theoremos-landrun-build".into(),
                format!("THEOREMOS_BUILD_THREADS={build_threads}"),
                command.into(),
            ],
        );
    }
    let lean_threads = if candidate_build { build_threads } else { 1 };
    let mut cmd = if let Some(lock) = lock {
        let mut cmd = Command::new("/usr/bin/flock");
        cmd.args(["--exclusive", "--no-fork", lock, "/usr/bin/bwrap"]);
        cmd
    } else {
        Command::new("/usr/bin/bwrap")
    };
    let (fd, namespace) = capture::namespace_pipe(&mut cmd).map_err(error)?;
    cmd.env_clear()
        .args(["--info-fd", &fd.to_string()])
        .args(spec.arguments_with_lean_threads(!comparator, lean_threads)?);
    let report = capture::capture(
        cmd,
        4 * 1024 * 1024,
        (!timeout.is_zero()).then_some(timeout),
        std::future::pending(),
        Some(namespace),
    )
    .await
    .map_err(error)?;
    if report["started"] != true || sandbox::namespace_denied(&report) {
        return Err("lean_eval_sandbox_unavailable".into());
    }
    Ok(report)
}

fn allowed_axioms(axioms: &Value) -> bool {
    axioms.as_array().is_some_and(|axioms| {
        axioms.iter().all(|axiom| {
            matches!(
                axiom.as_str(),
                Some("propext" | "Classical.choice" | "Quot.sound")
            )
        })
    })
}

fn uuid() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(error)?
        .trim()
        .to_owned())
}

async fn verifier_check(
    problem: &Value,
    snapshot: &Snapshot,
    commit: &str,
    env: &Value,
    timeout: Duration,
) -> Result<(Value, Option<SandboxInputs>)> {
    let started = chrono::Utc::now().timestamp_millis();
    let session = uuid()?;
    let targets = problem["targets"]
        .as_array()
        .filter(|rows| !rows.is_empty())
        .ok_or(INVALID)?;
    let modules = targets
        .iter()
        .map(|row| {
            let file = string(row, "proofPath")?;
            let name = file.strip_suffix(".lean").ok_or(INVALID)?.replace('/', ".");
            if !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._'".contains(&c))
            {
                return Err(INVALID.into());
            }
            Ok(name)
        })
        .collect::<Result<std::collections::BTreeSet<_>>>()?;
    let allowed = ["sorry", "admit", "native_decide", "axiom"];
    let draft = snapshot.sources.values().any(|source| {
        declarations::masked(source)
            .split(|c: char| c != '_' && c != '\'' && !c.is_alphanumeric())
            .any(|word| allowed.contains(&word))
    });
    let mut names = Vec::new();
    let mut kinds = Vec::new();
    for target in targets {
        let name = string(target, "theoremName")?;
        let proof_source = snapshot
            .sources
            .get(string(target, "proofPath")?)
            .ok_or(INVALID)?;
        let regions = declarations::scan(proof_source, declarations::Mode::Named);
        let qualified = declarations::qualified_names(proof_source, &regions);
        let Some((_, region)) = qualified.iter().zip(regions).find(|(candidate, region)| {
            candidate.as_str() == name
                && target["declarationHash"] == digest(&region.declaration_type)
        }) else {
            return Err("lean_eval_public_declaration_changed".into());
        };
        kinds.push(region.kind);
        names.push(json!(name).to_string());
    }
    let mut query_rows = HashMap::new();
    let mut verified_inputs = None;
    let (status, reason) = if draft {
        (
            "failed",
            "Lean-Eval submission still contains sorry, admit, native_decide or an axiom."
                .to_owned(),
        )
    } else {
        let before = std::time::Instant::now();
        let project = snapshot.project.path();
        let inputs = sandbox_inputs(project, problem, env).await?;
        let build = sandbox_run(
            project,
            &inputs,
            env,
            "lake",
            std::iter::once("build".into())
                .chain(modules.iter().map(|module| format!("+{module}")))
                .collect(),
            timeout,
        )
        .await?;
        let report = if build["exitCode"] != 0 || build["timedOut"] == true {
            build
        } else {
            let mut external = BTreeSet::from(["Lean".to_owned(), "Lean.Replay".to_owned()]);
            for file in snapshot
                .sources
                .keys()
                .map(String::as_str)
                .chain(
                    problem["trustedFiles"]
                        .as_object()
                        .ok_or(INVALID)?
                        .keys()
                        .map(String::as_str),
                )
                .filter(|file| file.ends_with(".lean"))
            {
                let source =
                    fs::read_to_string(snapshot.project.path().join(file)).map_err(error)?;
                for import in theoremos_lean::header::header(&source)?.imports {
                    if !snapshot
                        .project
                        .path()
                        .join(theoremos_lean::sources::module_file(&import.name)?)
                        .is_file()
                    {
                        external.insert(import.name);
                    }
                }
            }
            let imports = |set: &BTreeSet<String>| {
                format!(
                    "#[{}]",
                    set.iter()
                        .map(|name| format!("{{module := ({} : String).toName}}", json!(name)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };
            let query = include_str!("query.lean")
                .replace("THEOREMOS_EXTERNAL", &imports(&external))
                .replace("THEOREMOS_MODULES", &imports(&modules))
                .replace("THEOREMOS_TARGETS", &format!("#[{}]", names.join(", ")));
            let query_file = format!("TheoremOSVerify{}.lean", session.replace('-', ""));
            copy_file(&project.join(&query_file), query.as_bytes())?;
            let remaining = if timeout.is_zero() {
                Duration::ZERO
            } else {
                timeout
                    .checked_sub(before.elapsed())
                    .filter(|d| !d.is_zero())
                    .ok_or("lean_eval_proof_timeout")?
            };
            sandbox_run(
                project,
                &inputs,
                env,
                "lake",
                [
                    "env",
                    "/bin/sh",
                    "-ceu",
                    "paths=$LEAN_PATH; LEAN_PATH= exec lean --run \"$1\" \"$paths\"",
                    "theoremos",
                    &query_file,
                ]
                .into_iter()
                .map(str::to_owned)
                .collect(),
                remaining,
            )
            .await?
        };
        verified_inputs = Some(inputs);
        let classification =
            theoremos_lean::verification::classify(&report, "lake", "", None, false, None);
        let status = match classification["status"].as_str() {
            Some("kernel_verified") => "kernel_verified",
            Some("blocked") => "blocked",
            Some("unavailable") => "unavailable",
            _ => "failed",
        };
        let stdout = report["stdout"].as_str().unwrap_or("");
        if status == "kernel_verified" {
            for row in serde_json::from_str::<Vec<Value>>(stdout.trim()).map_err(error)? {
                if query_rows
                    .insert(row["name"].as_str().ok_or(INVALID)?.to_owned(), row)
                    .is_some()
                {
                    return Err(INVALID.into());
                }
            }
        }
        let reason = [stdout, report["stderr"].as_str().unwrap_or("")]
            .join("\n")
            .chars()
            .rev()
            .take(4_000)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        (
            status,
            if reason.trim().is_empty() {
                classification["error"].as_str().unwrap_or("").into()
            } else {
                reason
            },
        )
    };
    let checked = chrono::Utc::now().timestamp_millis();
    let mut results = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let name = string(target, "theoremName")?;
        let row = query_rows.get(name).unwrap_or(&Value::Null);
        let passed = status == "kernel_verified"
            && row["type"].is_string()
            && allowed_axioms(&row["axioms"]);
        let row_status = if status == "kernel_verified" && !passed {
            "failed"
        } else {
            status
        };
        let mut result = json!({
            "checkId":format!("{session}:{index}"),"sessionId":session,
            "targetCommit":commit,"status":row_status,"claim":"statement",
            "verifier":if status == "unavailable" {"unavailable"} else {"lean-kernel"},
            "proofHash":digest(&snapshot.sources[string(target, "proofPath")?]),
            "proofPath":target["proofPath"],"theoremName":name,
            "statementHash":problem["contract"]["statementHash"],"leanStatementHash":problem["contract"]["leanStatementHash"],
            "sourceDeclarationHash":target["declarationHash"],
            "goalsRemaining":u8::from(!passed),"sorryCount":0,"admitCount":0,
            "startedAt":started,"checkedAt":checked,"durationMs":checked - started,
        });
        if passed {
            result["declarationKind"] = json!(kinds[index]);
            result["elaboratedDeclarationType"] = row["type"].clone();
            result["theoremDeclarationHash"] = digest(row["type"].as_str().unwrap()).into();
            result["axioms"] = row["axioms"].clone();
        } else {
            result["error"] = if status == "kernel_verified" {
                format!("Lean-Eval declaration {name} is missing or uses non-foundational axioms.")
                    .into()
            } else {
                reason.clone().into()
            };
        }
        result["receiptId"] = receipts::receipt_id(&result).into();
        results.push(result);
    }
    let passed = results.iter().all(|row| row["status"] == "kernel_verified");
    let final_status = if !passed && status == "kernel_verified" {
        "failed"
    } else {
        status
    };
    Ok((
        json!({"commit":commit,"sourceDigest":snapshot.digest,"passed":passed,"verification":{
            "schema":"deepscientist.mathematics.verification-batch/v1","status":final_status,"targetCommit":commit,
            "sessionId":session,"startedAt":started,"checkedAt":checked,"durationMs":checked-started,
            "events":[],"results":results,
        }}),
        verified_inputs.filter(|_| passed),
    ))
}

// Only the current verifier process can supply this evidence with its input binding.
pub(crate) struct CandidateVerification {
    check: Value,
    inputs: SandboxInputs,
}

pub(crate) async fn check(
    problem: &Value,
    worktree: &Path,
    env: &Value,
    timeout: Duration,
) -> Result<(Value, Option<CandidateVerification>)> {
    let git = Git { root: worktree };
    let commit = checkpoint(&git, problem).await?;
    let snapshot = snapshot(&git, problem, &commit).await?;
    let (checked, inputs) = verifier_check(problem, &snapshot, &commit, env, timeout).await?;
    let verified = inputs.map(|inputs| CandidateVerification {
        check: checked.clone(),
        inputs,
    });
    Ok((checked, verified))
}

pub(crate) async fn current(problem: &Value, worktree: &Path, check: &Value) -> Result<bool> {
    let git = Git { root: worktree };
    let head = git.head().await?;
    if check["passed"] != true
        || check["commit"] != head
        || !receipts::matches_problem(problem, check)
        || !git
            .bytes(&["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty()
    {
        return Ok(false);
    }
    let snapshot = snapshot(&git, problem, &head).await?;
    Ok(check["sourceDigest"] == snapshot.digest
        && check["verification"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| {
                row["proofPath"]
                    .as_str()
                    .and_then(|file| snapshot.sources.get(file))
                    .is_some_and(|source| row["proofHash"] == digest(source))
                    && allowed_axioms(&row["axioms"])
                    && row["verifier"] == "lean-kernel"
                    && row["goalsRemaining"] == 0
                    && row["elaboratedDeclarationType"]
                        .as_str()
                        .is_some_and(|ty| row["theoremDeclarationHash"] == digest(ty))
                    && row["receiptId"] == receipts::receipt_id(row)
            }))
}

pub(crate) async fn accepted_sources(
    problem: &Value,
    worktree: &Path,
    check: &Value,
    env: &Value,
) -> Result<tempfile::TempDir> {
    let commit = string(check, "commit")?;
    let snapshot = snapshot(&Git { root: worktree }, problem, commit).await?;
    if check["passed"] != true
        || check["sourceDigest"] != snapshot.digest
        || !receipts::matches_problem(problem, check)
    {
        return Err("math_integrated_proof_mismatch".into());
    }
    prepare(problem, snapshot.project.path(), env)?;
    Ok(snapshot.project)
}

async fn official(
    git: &Git<'_>,
    problem: &Value,
    solver: &Snapshot,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    let binding = &problem["leanEval"];
    let pin = string(binding, "benchmarkCommit")?;
    let id = string(&problem["contract"], "problemId")?;
    if binding["evaluationMode"] != "benchmark" {
        let (credits, _) = tokio::task::spawn_blocking(catalog::fetch_board)
            .await
            .map_err(error)??;
        if credits.iter().any(|row| {
            row["problemId"] == id && row["statementRevision"] == binding["statementRevision"]
        }) {
            return Err("lean_eval_accepted_credit_exists".into());
        }
    }
    let relative = string(problem, "projectRelative")?;
    let verifier = path(binding, "verifierRoot")?;
    let verifier_git = Git { root: verifier };
    if verifier_git.head().await? != pin {
        return Err(INVALID.into());
    }
    let sources = tempfile::tempdir().map_err(error)?;
    let project = sources.path().join(relative);
    let tree = verifier_git
        .bytes(&["ls-tree", "-r", "-z", pin, "--", relative])
        .await?;
    let prefix = format!("{relative}/");
    for line in std::str::from_utf8(&tree)
        .map_err(error)?
        .split_terminator('\0')
    {
        let (_, name) = line.split_once('\t').ok_or(INVALID)?;
        let file = name
            .strip_prefix(&prefix)
            .filter(|name| super::repo_relative(name))
            .ok_or(INVALID)?;
        let data = if let Some(source) = solver.sources.get(file) {
            source.as_bytes().to_vec()
        } else {
            verifier_git.blob(pin, name).await?
        };
        new_file(&project.join(file), &data, 0o600)?;
    }
    for (file, source) in &solver.sources {
        let output = project.join(file);
        if !output.exists() {
            new_file(&output, source.as_bytes(), 0o600)?;
        }
    }
    for file in MANIFESTS {
        let data = fs::read(verifier.join(file)).map_err(error)?;
        let manifest: Value = serde_json::from_slice(&data).map_err(error)?;
        if (binding["manifestDigests"].is_object()
            && binding["manifestDigests"][file] != digest(&data))
            || manifest["manifestId"] != problem["contract"]["officialManifestId"]
            || manifest["manifestHash"] != problem["contract"]["officialManifestHash"]
            || manifest["baselineCommit"] != pin
            || manifest["officialVerificationCommand"] != "lake test"
        {
            return Err(INVALID.into());
        }
        new_file(&sources.path().join(file), &data, 0o600)?;
    }
    // Seal the exact public and protected inputs in an independent Git object.
    // Using a temporary index leaves the benchmark worktree and its index untouched.
    let common = verifier_git
        .bytes(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .await?;
    let common = std::str::from_utf8(&common).map_err(error)?.trim();
    let index = tempfile::tempdir().map_err(error)?;
    let run = |args: &[&str]| -> Result<String> {
        let output = std::process::Command::new("/usr/bin/git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_INDEX_FILE", index.path().join("index"))
            .current_dir(sources.path())
            .args([
                "--git-dir",
                common,
                "--work-tree",
                sources.path().to_str().ok_or(INVALID)?,
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "user.name=TheoremOS",
                "-c",
                "user.email=math@localhost",
            ])
            .args(args)
            .output()
            .map_err(error)?;
        if !output.status.success() {
            return Err(format!(
                "lean_eval_submission_git_failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(String::from_utf8(output.stdout)
            .map_err(error)?
            .trim()
            .into())
    };
    run(&["read-tree", pin])?;
    let stage = |file: &str, mode: &str| -> Result<()> {
        let oid = run(&["hash-object", "-w", "--no-filters", "--", file])?;
        run(&["update-index", "--add", "--cacheinfo", mode, &oid, file])?;
        Ok(())
    };
    for name in solver.sources.keys() {
        stage(&format!("{relative}/{name}"), "100644")?;
    }
    if run(&["diff", "--cached", "--name-only", pin, "--", relative])?.is_empty() {
        return Err("lean_eval_submission_unchanged".into());
    }
    for manifest in MANIFESTS {
        stage(manifest, "100644")?;
    }
    let tree = run(&["write-tree"])?;
    let target = run(&[
        "commit-tree",
        &tree,
        "-p",
        pin,
        "-m",
        "TheoremOS Lean-Eval submission",
    ])?;
    let solver_head = git.head().await?;
    let reference = format!("refs/theoremos/lean-eval/{solver_head}");
    run(&["update-ref", &reference, &target])?;
    // The detached execution copy uses the same pinned dependency lock as the public check.
    let lock = project.join("lake-manifest.json");
    if !lock.exists() {
        new_file(
            &lock,
            &fs::read(solver.project.path().join("lake-manifest.json")).map_err(error)?,
            0o600,
        )?;
    }
    let inputs = sandbox_inputs(&project, problem, env).await?;
    let report = sandbox_run(&project, &inputs, env, "lake", vec!["test".into()], timeout).await?;
    let verdict = theoremos_lean::verification::classify(&report, "lake", "", None, false, None);
    let status = if report["timedOut"] == true || report["aborted"] == true {
        "blocked"
    } else if theoremos_solver::evaluation::execution_failure(
        report["started"] == true,
        report["exitCode"]
            .as_i64()
            .and_then(|code| i32::try_from(code).ok()),
        !report["signal"].is_null(),
        report["stderr"].as_str().unwrap_or(""),
        report["timedOut"] == true,
        report["aborted"] == true,
    )
    .is_some()
    {
        "unavailable"
    } else if verdict["status"] == "kernel_verified" {
        "official_verified"
    } else if verdict["status"] == "blocked" {
        "blocked"
    } else if verdict["status"] == "unavailable" {
        "unavailable"
    } else {
        "failed"
    };
    let mut comparison = json!({
        "status":status,"targetCommit":target,"solverCommit":solver_head,"command":"lake test",
        "exitCode":report["exitCode"],"signal":report["signal"],"timedOut":report["timedOut"],"aborted":report["aborted"],
        "stdoutSha256":report["stdoutSha256"],"stderrSha256":report["stderrSha256"],
        "durationMs":report["durationMs"],"checkedAt":chrono::Utc::now().timestamp_millis(),
        "officialManifestId":problem["contract"]["officialManifestId"],"officialManifestHash":problem["contract"]["officialManifestHash"],
        "officialManifestProblemId":id,"officialManifestLeanStatementHash":problem["contract"]["leanStatementHash"],
        "officialRepositoryUrl":catalog::REPOSITORY,"officialBaselineCommit":pin,
        "benchmarkAdapterId":"lean-eval","benchmarkAdapterVersion":"1",
    });
    for (key, source) in [("stdoutPreview", "stdout"), ("stderrPreview", "stderr")] {
        if let Some(value) = report[source].as_str().filter(|s| !s.is_empty()) {
            comparison[key] = value
                .chars()
                .rev()
                .take(4000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
                .into();
        }
    }
    if status != "official_verified" {
        comparison["error"] = verdict["error"].clone();
    }
    Ok(comparison)
}

pub(crate) async fn evaluate(
    problem: &Value,
    check: &Value,
    env: &Value,
    timeout: Duration,
    candidate_verification: Option<CandidateVerification>,
) -> Result<Value> {
    let work = async {
        let main = path(problem, "workspace")?;
        let git = Git { root: main };
        let head = git.head().await?;
        let commit = string(check, "commit")?;
        if (head != problem["baseCommit"] && head != commit)
            || !git
                .bytes(&["status", "--porcelain", "--untracked-files=no"])
                .await?
                .is_empty()
        {
            return Err("math_main_workspace_changed".into());
        }
        let solver = snapshot(&git, problem, commit).await?;
        if check["sourceDigest"] != solver.digest || !receipts::matches_problem(problem, check) {
            return Err("math_integrated_proof_mismatch".into());
        }
        git.bytes(&["merge", "--ff-only", commit]).await?;
        // The candidate receipt already covers these exact Git sources. Reuse it only
        // within this process and leave the protected comparator's checkout independent.
        let reusable = if let Some(candidate) = candidate_verification {
            let inputs = sandbox_inputs(solver.project.path(), problem, env).await?;
            (candidate.check == *check && candidate.inputs == inputs).then_some(candidate.check)
        } else {
            None
        };
        let local_verification_reused = reusable.is_some();
        let verification = if let Some(verified) = reusable {
            verified
        } else {
            verifier_check(problem, &solver, commit, env, timeout)
                .await?
                .0
        };
        if verification["passed"] != true || verification["sourceDigest"] != check["sourceDigest"] {
            return Err("math_integrated_proof_mismatch".into());
        }
        let comparison = official(&git, problem, &solver, env, timeout).await?;
        let status = match comparison["status"].as_str() {
            Some("official_verified") => "passed",
            Some("failed") => "failed",
            _ => "error",
        };
        let mut result = json!({"status":status,"method":"official-comparator","official":true,
            "localVerificationReused":local_verification_reused,
            "comparison":comparison,"verification":verification});
        if status == "passed" {
            let mut local_gate = verification["verification"].clone();
            local_gate["targetCommit"] = comparison["targetCommit"].clone();
            let rows = local_gate["results"].as_array_mut().ok_or(INVALID)?;
            for row in rows.iter_mut() {
                row["targetCommit"] = comparison["targetCommit"].clone();
                row["receiptId"] = receipts::receipt_id(row).into();
            }
            let decisive = rows
                .iter()
                .rfind(|row| row["declarationKind"] == "theorem")
                .or_else(|| rows.last())
                .ok_or(INVALID)?;
            result["officialGateReceipt"] =
                receipt::publish(main, &MANIFESTS, &comparison, decisive)?;
            result["localGate"] = local_gate;
        }
        Ok(result)
    };
    if timeout.is_zero() {
        return work.await;
    }
    match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => Ok(json!({"status":"error","reason":"math_evaluation_timeout","timedOut":true})),
    }
}

pub(crate) async fn evaluation_current(
    problem: &Value,
    check: &Value,
    evaluation: &Value,
) -> Result<bool> {
    let comparison = &evaluation["comparison"];
    let binding = &problem["leanEval"];
    let solver_commit = string(check, "commit")?;
    if evaluation["method"] != "official-comparator"
        || evaluation["official"] != true
        || comparison["command"] != "lake test"
        || comparison["solverCommit"] != solver_commit
        || comparison["officialManifestHash"] != problem["contract"]["officialManifestHash"]
        || comparison["officialManifestId"] != problem["contract"]["officialManifestId"]
        || comparison["officialBaselineCommit"] != binding["benchmarkCommit"]
        || !matches!(
            (evaluation["status"].as_str(), comparison["status"].as_str()),
            (Some("passed"), Some("official_verified")) | (Some("failed"), Some("failed"))
        )
        || evaluation["verification"]["commit"] != solver_commit
        || !current(
            problem,
            path(problem, "workspace")?,
            &evaluation["verification"],
        )
        .await?
    {
        return Ok(false);
    }
    let git = Git {
        root: path(binding, "verifierRoot")?,
    };
    let reference = format!("refs/theoremos/lean-eval/{solver_commit}");
    let actual = git.bytes(&["rev-parse", "--verify", &reference]).await?;
    if comparison["targetCommit"] != std::str::from_utf8(&actual).map_err(error)?.trim() {
        return Ok(false);
    }
    if evaluation["status"] == "passed" {
        let signed = &evaluation["officialGateReceipt"];
        let local = &evaluation["localGate"];
        let matches = receipts::matches_problem(
            problem,
            &json!({
                "commit":comparison["targetCommit"],"verification":local
            }),
        );
        return Ok(matches
            && local["results"].as_array().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row["receiptId"] == signed["localGateReceiptId"]
                        && row["proofHash"] == signed["proofHash"]
                        && row["theoremDeclarationHash"] == signed["theoremDeclarationHash"]
                })
            })
            && signed["targetCommit"] == comparison["targetCommit"]
            && signed["officialManifestHash"] == comparison["officialManifestHash"]
            && receipt::current(path(problem, "workspace")?, signed)?);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires Bubblewrap and the installed Lean 4.34.1 comparator toolchain"]
    async fn checkpoints_and_replays_all_public_targets() -> Result<()> {
        let temp = tempfile::tempdir().map_err(error)?;
        let root = temp.path().join("workspace");
        let official_root = temp.path().join("verifier");
        fs::create_dir(&root).map_err(error)?;
        fs::create_dir(&official_root).map_err(error)?;
        let git = Git { root: &root };
        let official_git = Git {
            root: &official_root,
        };
        git.bytes(&["init", "--quiet"]).await?;
        official_git.bytes(&["init", "--quiet"]).await?;
        let project = root.join("generated/sample");
        let official_project = official_root.join("generated/sample");
        let library = "import Submission.Helpers\nnamespace Submission\ntheorem first : True := by sorry\nend Submission\n";
        let helper = "namespace Submission\ntheorem second : True := by sorry\nend Submission\n";
        let lake = r#"name = "sample"
testDriver = "workspace_test"
defaultTargets = ["Challenge", "Solution", "Submission"]
[[lean_lib]]
name = "Challenge"
[[lean_lib]]
name = "Solution"
[[lean_lib]]
name = "Submission"
[[lean_exe]]
name = "workspace_test"
root = "WorkspaceTest"
"#;
        let mut trusted = BTreeMap::new();
        for (name, bytes) in [
            ("lean-toolchain", "leanprover/lean4:v4.34.1\n"),
            ("lakefile.toml", lake),
            (
                "lake-manifest.json",
                "{\"version\":\"1.2.0\",\"name\":\"sample\",\"lakeDir\":\".lake\",\"packagesDir\":\".lake/packages\",\"packages\":[]}",
            ),
        ] {
            copy_file(&project.join(name), bytes.as_bytes())?;
            copy_file(&official_project.join(name), bytes.as_bytes())?;
            trusted.insert(name, digest(bytes));
        }
        for (file, seed) in [
            ("Submission.lean", library),
            ("Submission/Helpers.lean", helper),
        ] {
            copy_file(&project.join(file), seed.as_bytes())?;
            copy_file(&official_project.join(file), seed.as_bytes())?;
        }
        for (file, content) in [
            (
                "Challenge.lean",
                "theorem first : True := by sorry\ntheorem second : True := by sorry\n",
            ),
            (
                "Solution.lean",
                "import Submission\ntheorem first : True := Submission.first\ntheorem second : True := Submission.second\n",
            ),
            (
                "config.json",
                r#"{"challenge_module":"Challenge","solution_module":"Solution","theorem_names":["first","second"],"permitted_axioms":["propext","Classical.choice","Quot.sound"],"enable_nanoda":true}"#,
            ),
            (
                "WorkspaceTest.lean",
                r#"def main : IO UInt32 := do
  let child ← IO.Process.spawn {cmd := "lake", args := #["env", "comparator", "config.json"]}
  child.wait
"#,
            ),
        ] {
            copy_file(&official_project.join(file), content.as_bytes())?;
        }
        official_git.bytes(&["add", "--", "generated"]).await?;
        official_git
            .bytes(&["commit", "--quiet", "-m", "Fixture benchmark"])
            .await?;
        let pin = official_git.head().await?;
        let manifest_hash = digest("official fixture manifest");
        for path in MANIFESTS {
            copy_file(
                &official_root.join(path),
                json!({"manifestId":"fixture","manifestHash":manifest_hash,
                    "baselineCommit":pin,"officialVerificationCommand":"lake test"})
                .to_string()
                .as_bytes(),
            )?;
        }
        git.bytes(&["add", "--", "generated"]).await?;
        git.bytes(&["commit", "--quiet", "-m", "Fixture baseline"])
            .await?;
        let base = git.head().await?;
        let targets = [
            ("Submission.lean", library, "first"),
            ("Submission/Helpers.lean", helper, "second"),
        ];
        let mut problem = json!({
            "kind":"lean-eval","workspace":root,"projectRelative":"generated/sample",
            "baseCommit":base,"contract":{"statementHash":digest("statement"),"leanStatementHash":digest("lean"),
                "problemId":"sample","officialManifestId":"fixture","officialManifestHash":manifest_hash},
            "leanEval":{"benchmarkCommit":pin,"evaluationMode":"benchmark","verifierRoot":official_root},
            "ownedFiles":["Submission.lean","Submission/Helpers.lean"],"trustedFiles":trusted,
            "declarations":{},"sourceContext":{},"sourceStructure":{},"sourceImports":{},"targets":[],
        });
        for (file, seed, name) in targets {
            let regions = declarations::scan(seed, declarations::Mode::Named);
            let ty = &regions[0].declaration_type;
            let context = constraints::original_context(seed, &regions);
            problem["declarations"][file] = json!([{"name":name,"header":ty}]);
            problem["sourceContexts"][file] = json!(context);
            problem["sourceStructure"][file] = json!(digest(context));
            problem["sourceImports"][file] = json!(
                theoremos_lean::header::header(seed)?
                    .imports
                    .iter()
                    .map(|row| &row.name)
                    .collect::<Vec<_>>()
            );
            problem["targets"].as_array_mut().unwrap().push(json!({"theoremName":format!("Submission.{name}"),"proofPath":file,"declarationHash":digest(ty)}));
            copy_file(
                &project.join(file),
                seed.replace("by sorry", "True.intro").as_bytes(),
            )?;
        }
        let vars: HashMap<String, String> = std::env::vars().collect();
        let env = json!(vars);
        let (checked, verified) = check(&problem, &root, &env, Duration::from_secs(40)).await?;
        assert!(checked["passed"] == true, "{checked}");
        assert!(current(&problem, &root, &checked).await?);
        let evaluation =
            evaluate(&problem, &checked, &env, Duration::from_secs(80), verified).await?;
        assert!(evaluation["status"] == "passed", "{evaluation}");
        assert_eq!(evaluation["localVerificationReused"], true);
        assert_eq!(evaluation["verification"], checked);
        assert!(evaluation_current(&problem, &checked, &evaluation).await?);
        let resumed = evaluate(&problem, &checked, &env, Duration::from_secs(80), None).await?;
        assert!(resumed["status"] == "passed", "{resumed}");
        assert_eq!(resumed["localVerificationReused"], false);
        assert_ne!(
            resumed["verification"]["verification"]["sessionId"],
            checked["verification"]["sessionId"],
        );
        assert!(evaluation_current(&problem, &checked, &resumed).await?);
        copy_file(&project.join("Submission/Helpers.lean"), helper.as_bytes())?;
        assert!(!current(&problem, &root, &checked).await?);
        Ok(())
    }
}
