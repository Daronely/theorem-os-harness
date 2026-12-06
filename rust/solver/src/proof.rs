//! S1 proof checkpoints and independent S3 integration for prepared single-file Lean problems.
#[doc(hidden)]
pub mod checkpoint;
mod external;
mod imports;
mod kernel;
mod packages;
mod reuse;
pub mod team_delivery;
use crate::receipts::receipt_id;
use checkpoint::{Git, checkpoint, frozen};
pub use reuse::CheckCache;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use theoremos_lean::declarations::{self, Mode};

type Result<T> = std::result::Result<T, String>;
const PIN: &str = "leanprover/lean4:v4.36.0";
const LEAN_433: &str = "leanprover/lean4:v4.33.0";
const LEAN_434: &str = "leanprover/lean4:v4.34.1";

pub fn supports_toolchain(pin: &str) -> bool {
    matches!(pin, PIN | LEAN_433 | LEAN_434)
}
const VERIFIED: &str = "kernel_verified";
const BATCH: &str = "deepscientist.mathematics.verification-batch/v1";
fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("math_proof_missing_{k}"))
}
fn hash(b: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn supported_files(problem: &Value) -> bool {
    let Some(owned) = problem["ownedFiles"].as_array() else {
        return false;
    };
    let frozen = problem["frozenFiles"].as_object();
    let names: HashSet<_> = owned.iter().filter_map(Value::as_str).collect();
    names.len() == owned.len()
        && names.len() == 1 + frozen.map_or(0, |f| f.len())
        && names.contains("Submission.lean")
        && frozen.is_none_or(|f| {
            f.keys()
                .all(|file| imports::library_file(file) && names.contains(file.as_str()))
        })
}
fn targets(problem: &Value) -> Result<&Vec<Value>> {
    if !matches!(problem["kind"].as_str(), Some("example" | "lean-task"))
        || !supported_files(problem)
    {
        return Err("native_proof_requires_single_submission".into());
    }
    string(&problem["contract"], "statementHash")?;
    string(&problem["contract"], "leanStatementHash")?;
    let rows = problem["targets"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("math_original_targets_missing")?;
    let mut seen = HashSet::new();
    for row in rows {
        let name = string(row, "theoremName")?;
        if row["proofPath"] != "Submission.lean"
            || !seen.insert(name)
            || !name.split('.').all(|s| {
                !s.is_empty()
                    && s.bytes().enumerate().all(|(i, c)| {
                        c.is_ascii_alphabetic()
                            || c == b'_'
                            || (i > 0 && (c.is_ascii_digit() || c == b'\''))
                    })
            })
        {
            return Err("math_original_target_invalid".into());
        }
        string(row, "declarationHash")?;
    }
    Ok(rows)
}
fn foundational(axiom: &Value) -> bool {
    matches!(
        axiom.as_str(),
        Some("propext" | "Classical.choice" | "Quot.sound")
    )
}

/// Only modules from the pinned compiler are available in the independent verifier.
pub fn toolchain_imports(source: &str) -> Result<Option<Vec<String>>> {
    let mut names = Vec::new();
    for import in theoremos_lean::header::header(source)?.imports {
        if !imports::compiler_module(&import.name) {
            return Ok(None);
        }
        names.push(import.name);
    }
    Ok(Some(names))
}
/// Admit a standard project whose local imports resolve entirely within its authenticated pack.
/// Keys are project-relative Lean source paths.
pub fn supports_frozen_imports(
    original: &str,
    sources: &std::collections::HashMap<String, String>,
) -> Result<bool> {
    Ok(imports::Imports::resolve(original, sources)?.is_some())
}
/// Resolve the original imports from a committed, already authenticated problem and its
/// local package installation. This checks layout admission only, before a worker runs.
pub async fn supports_committed_imports(problem: &Value, timeout: Duration) -> Result<bool> {
    targets(problem)?;
    let git = Git {
        root: Path::new(string(problem, "workspace")?),
    };
    let mut snapshot = frozen(&git, problem, string(problem, "baseCommit")?).await?;
    let packages = packages::load(problem, &mut snapshot, &Value::Null, None, timeout).await?;
    Ok(imports::Imports::with_external(
        string(&problem["contract"], "formalStatement")?,
        &snapshot.modules,
        packages.is_some(),
    )?
    .is_some())
}

pub struct PreparedStatement {
    pub statement: Value,
    pub library: Option<Value>,
}

pub use packages::{InstalledMathlib, MathlibImage};

pub fn uses_full_mathlib(problem: &Value) -> Result<bool> {
    let original = string(&problem["contract"], "formalStatement")?;
    let original_imports_mathlib = theoremos_lean::header::header(original)?
        .imports
        .iter()
        .any(|i| i.name == "Mathlib");
    let frozen_imports_mathlib = problem["frozenFiles"].as_object().is_some_and(|files| {
        files.keys().any(|file| {
            problem["sourceImports"][file]
                .as_array()
                .is_some_and(|imports| imports.iter().any(|name| name == "Mathlib"))
        })
    });
    Ok(original_imports_mathlib || frozen_imports_mathlib)
}

pub async fn open_mathlib_image(
    problem: &Value,
    cache: &Path,
    env: &Value,
    timeout: Duration,
) -> Result<MathlibImage> {
    let git = Git {
        root: Path::new(string(problem, "workspace")?),
    };
    let snapshot = frozen(&git, problem, string(problem, "baseCommit")?).await?;
    packages::open_mathlib(snapshot.project.path(), cache, env, timeout).await
}

pub async fn open_installed_mathlib(
    problem: &Value,
    env: &Value,
) -> Result<Option<InstalledMathlib>> {
    let workspace = Path::new(string(problem, "workspace")?);
    let snapshot = frozen(
        &Git { root: workspace },
        problem,
        string(problem, "baseCommit")?,
    )
    .await?;
    packages::open_installed(snapshot.project.path(), workspace, env)
}

/// Resolve the external package closure before starting Codex and optionally elaborate the
/// original statement using only the source modules the verifier will rebuild.
pub async fn prepare_with_packages(
    problem: &Value,
    env: &Value,
    check_statement: bool,
) -> Result<Option<PreparedStatement>> {
    targets(problem)?;
    let git = Git {
        root: Path::new(string(problem, "workspace")?),
    };
    let commit = string(problem, "baseCommit")?;
    let mut snapshot = frozen(&git, problem, commit).await?;
    let image = packages::compiled(snapshot.project.path(), env)?;
    let identity = packages::load(problem, &mut snapshot, env, image.as_ref(), Duration::ZERO)
        .await?
        .ok_or("The task has no pinned Lake packages.")?;
    let source = string(&problem["contract"], "formalStatement")?;
    let imports =
        imports::Imports::resolve_with_base(source, &snapshot.modules, true, image.is_some())?
            .ok_or("The Rust verifier cannot replay the task's pinned Lake imports.")?;
    if !check_statement {
        return Ok(None);
    }
    kernel::statement_diagnostics(
        source,
        &imports,
        (&snapshot.modules, &snapshot.module_setups),
        &identity,
        (commit, &snapshot.toolchain),
        env,
        image.as_ref(),
    )
    .await
    .map(Some)
}
pub fn bound(problem: &Value, check: &Value) -> bool {
    let batch = &check["verification"];
    let Some(results) = batch["results"].as_array() else {
        return false;
    };
    let Ok(targets) = targets(problem) else {
        return false;
    };
    check["passed"] == true
        && batch["schema"] == BATCH
        && batch["status"] == VERIFIED
        && batch["targetCommit"] == check["commit"]
        && batch["sessionId"].as_str().is_some_and(|s| !s.is_empty())
        && results.len() == targets.len()
        && results
            .iter()
            .zip(targets)
            .enumerate()
            .all(|(i, (row, target))| {
                row["status"] == VERIFIED
                    && row["claim"] == "statement"
                    && row["verifier"] == "lean-kernel"
                    && row["goalsRemaining"] == 0
                    && row["sorryCount"] == 0
                    && row["admitCount"] == 0
                    && row["axioms"]
                        .as_array()
                        .is_some_and(|a| a.iter().all(foundational))
                    && row["elaboratedDeclarationType"].as_str().is_some_and(|ty| {
                        !ty.is_empty() && row["theoremDeclarationHash"] == hash(ty)
                    })
                    && row["sessionId"] == batch["sessionId"]
                    && row["targetCommit"] == check["commit"]
                    && row["checkId"] == format!("check-{}", i + 1)
                    && row["receiptId"] == receipt_id(row)
                    && ["statementHash", "leanStatementHash"]
                        .iter()
                        .all(|k| row[k] == problem["contract"][k])
                    && ["proofPath", "theoremName"]
                        .iter()
                        .all(|k| row[k] == target[k])
                    && row["sourceDeclarationHash"] == target["declarationHash"]
            })
}
fn target_kinds<'a>(source: &'a str, goals: &[Value]) -> Result<Vec<&'a str>> {
    let regions = declarations::scan(source, Mode::Named);
    let qualified = declarations::qualified_names(source, &regions);
    let mut kinds = Vec::new();
    for goal in goals {
        let name = string(goal, "theoremName")?;
        let mut matches = qualified.iter().zip(&regions).filter(|(q, r)| {
            q.as_str() == name && goal["declarationHash"] == hash(&r.declaration_type)
        });
        let Some((_, region)) = matches.next() else {
            return Err("math_original_declaration_changed".into());
        };
        if matches.next().is_some() {
            return Err("math_original_declaration_changed".into());
        }
        // The source declaration hash covers the name, parameters and type. Keep
        // the command as well, since e.g. def and abbrev share a kernel kind.
        kinds.push(if region.kind == "theorem" {
            "theorem"
        } else {
            source[region.start..]
                .split(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap()
        });
    }
    Ok(kinds)
}
fn target_names(source: &str, original: &str, goals: &[Value]) -> Result<Vec<String>> {
    if target_kinds(original, goals)? != target_kinds(source, goals)? {
        return Err("math_original_declaration_changed".into());
    }
    goals
        .iter()
        .map(|goal| string(goal, "theoremName").map(str::to_owned))
        .collect()
}
async fn verify(
    git: &Git<'_>,
    problem: &Value,
    commit: &str,
    env: &Value,
    timeout: Duration,
    pass: kernel::Pass,
    mut cache: Option<(&mut CheckCache, &Value)>,
) -> Result<Value> {
    let started = now();
    let mut snapshot = frozen(git, problem, commit).await?;
    let image = packages::compiled(snapshot.project.path(), env)?;
    let (identity, import_error) =
        match packages::load(problem, &mut snapshot, env, image.as_ref(), timeout).await {
            Ok(identity) => (identity, None),
            Err(packages::LoadError::CandidateImport(message)) => (None, Some(message)),
            Err(packages::LoadError::Environment(message)) => return Err(message),
        };
    let reuse_input = if cache.is_some() {
        let environment =
            reuse::environment(git, problem, &snapshot.toolchain, env, image.as_ref());
        if let Some(environment) = environment {
            reuse::input(git, problem, commit, &snapshot.digest, &environment)
                .await
                .map(|digest| (environment, digest))
        } else {
            None
        }
    } else {
        None
    };
    if let (Some((cache, previous)), Some((_, digest))) = (&mut cache, &reuse_input)
        && let Some(report) = cache.reuse(digest, previous, commit)
    {
        return Ok(report);
    }
    let source = snapshot.source;
    let source_digest = snapshot.digest;
    let goals = targets(problem)?;
    let original = string(&problem["contract"], "formalStatement")?;
    let names = target_names(&source, original, goals)?;
    let masked = declarations::masked(&source);
    static DRAFT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?-u:\b)(?:(sorry)(?-u:\b)|(admit)(?-u:\b)|axiom\s+([A-Za-z0-9_'.]+))")
            .unwrap()
    });
    let (mut sorry, mut admit, mut declared) = (0, 0, Vec::new());
    for hit in DRAFT.captures_iter(&masked) {
        if hit.get(1).is_some() {
            sorry += 1;
        } else if hit.get(2).is_some() {
            admit += 1;
        } else if declared.len() < 64 {
            declared.push(hit[3].to_string());
        }
    }
    let result = if let Some(message) = import_error {
        Err(kernel::Failure::new("failed", message))
    } else if sorry + admit > 0 || !declared.is_empty() {
        Err(kernel::Failure::new(
            "failed",
            if sorry + admit > 0 {
                "Proof source contains sorry or admit.".into()
            } else {
                format!(
                    "Proof source declares explicit axioms: {}.",
                    declared.join(", ")
                )
            },
        ))
    } else {
        kernel::replay(
            &source,
            original,
            &names,
            (&snapshot.modules, &snapshot.module_setups),
            (identity.is_some(), image.as_ref(), pass),
            (&snapshot.toolchain, env),
            timeout,
        )
        .await
    };
    let session = fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let proof_hash = hash(&source);
    let checked = now();
    let mut results = Vec::new();
    let mut batch_status = VERIFIED;
    for (i, goal) in goals.iter().enumerate() {
        let mut row = json!({
            "sessionId": session, "checkId": format!("check-{}", i + 1), "targetCommit": commit,
            "claim": "statement", "proofPath": goal["proofPath"], "theoremName": goal["theoremName"],
            "proofHash": proof_hash, "sourceDeclarationHash": goal["declarationHash"],
            "statementHash": problem["contract"]["statementHash"],
            "leanStatementHash": problem["contract"]["leanStatementHash"],
            "statementBinding": "caller-bound-to-committed-declaration", "toolchain": {"lean": snapshot.toolchain},
            "checkedAt": checked, "sorryCount": sorry, "admitCount": admit, "axioms": declared
        });
        let (status, error) = match &result {
            Err(e) => {
                if let Some(diagnostics) = &e.diagnostics {
                    row["stderrPreview"] = diagnostics.clone().into();
                }
                (e.status, Some(e.message.clone()))
            }
            Ok(report) => {
                let item = &report[i];
                row["elaboratedDeclarationType"] = item["type"].clone();
                row["theoremDeclarationHash"] = hash(item["type"].as_str().unwrap()).into();
                row["axioms"] = item["axioms"].clone();
                for key in ["declarationReferences", "directProofReferences"] {
                    if let Some(references) = item.get(key) {
                        row[key] = references.clone();
                    }
                }
                if item["axioms"].as_array().unwrap().iter().all(foundational) {
                    (VERIFIED, None)
                } else {
                    (
                        "failed",
                        Some(format!(
                            "Theorem depends on non-foundational Lean axioms: {}.",
                            item["axioms"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .filter(|axiom| !foundational(axiom))
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(", ")
                        )),
                    )
                }
            }
        };
        if let Some(e) = error {
            row["error"] = e.into();
            batch_status = status;
        }
        row["status"] = status.into();
        row["verifier"] = if status == "unavailable" {
            "unavailable"
        } else {
            "lean-kernel"
        }
        .into();
        row["goalsRemaining"] = json!(u8::from(status != VERIFIED));
        row["receiptId"] = receipt_id(&row).into();
        results.push(row);
    }
    let mut report = json!({"commit":commit,"sourceDigest":source_digest,"passed":batch_status==VERIFIED,"verification":{"schema":BATCH,"status":batch_status,"targetCommit":commit,"sessionId":session,"startedAt":started,"checkedAt":checked,"durationMs":checked.saturating_sub(started),"events":[],"results":results}});
    if let Some(identity) = identity {
        report["packageSourceDigest"] = identity;
    }
    if let Some((cache, _)) = cache {
        let input = reuse_input.and_then(|(environment, digest)| {
            (crate::receipts::deterministic_failure(&report["verification"])
                && reuse::environment(git, problem, &snapshot.toolchain, env, image.as_ref())
                    .as_ref()
                    == Some(&environment))
            .then_some(digest)
        });
        cache.remember(input, &report);
    }
    Ok(report)
}
pub async fn check(
    problem: &Value,
    worktree: &Path,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    targets(problem)?;
    let git = Git { root: worktree };
    let commit = checkpoint(&git, problem).await?;
    verify(
        &git,
        problem,
        &commit,
        env,
        timeout,
        kernel::Pass::Check,
        None,
    )
    .await
}
/// Check persisted receipt identities and source freshness without changing the checkout.
pub async fn current(problem: &Value, worktree: &Path, check: &Value) -> Result<bool> {
    current_with_env(problem, worktree, check, &Value::Null).await
}

pub async fn current_with_env(
    problem: &Value,
    worktree: &Path,
    check: &Value,
    env: &Value,
) -> Result<bool> {
    if !bound(problem, check) {
        return Ok(false);
    }
    let git = Git { root: worktree };
    let head = git.head().await?;
    if check["commit"] != head
        || !git
            .bytes(&["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty()
    {
        return Ok(false);
    }
    let mut snapshot = frozen(&git, problem, &head).await?;
    let image = packages::compiled(snapshot.project.path(), env)?;
    if packages::load(problem, &mut snapshot, env, image.as_ref(), Duration::ZERO)
        .await?
        .as_ref()
        != check.get("packageSourceDigest")
    {
        return Ok(false);
    }
    let (committed, digest) = (snapshot.source, snapshot.digest);
    if check["sourceDigest"] != digest {
        return Ok(false);
    }
    let project = worktree.join(string(problem, "projectRelative")?);
    if theoremos_lean::constraints::check(&project, problem).is_err() {
        return Ok(false);
    }
    let current = fs::read(project.join("Submission.lean")).map_err(|e| e.to_string())?;
    let proof_hash = hash(committed.as_bytes());
    Ok(current == committed.as_bytes()
        && check["verification"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["proofHash"] == proof_hash))
}
/// Materialize the accepted proof and its frozen imports directly from Git.
pub async fn accepted_sources(
    problem: &Value,
    worktree: &Path,
    check: &Value,
) -> Result<tempfile::TempDir> {
    if !bound(problem, check) {
        return Err("math_integrated_proof_mismatch".into());
    }
    let commit = string(check, "commit")?;
    let snapshot = frozen(&Git { root: worktree }, problem, commit).await?;
    if check["sourceDigest"] != snapshot.digest {
        return Err("math_resume_completed_proof_changed".into());
    }
    Ok(snapshot.project)
}
async fn integrate(
    command: Option<&str>,
    problem: &Value,
    check: &Value,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    if !bound(problem, check) {
        return Err("math_integrated_proof_mismatch".into());
    }
    let git = Git {
        root: Path::new(string(problem, "workspace")?),
    };
    let commit = string(check, "commit")?;
    let base = string(problem, "baseCommit")?;
    let head = git.head().await?;
    if (head != base && head != commit)
        || !git
            .bytes(&["status", "--porcelain", "--untracked-files=no"])
            .await?
            .is_empty()
    {
        return Err("math_main_workspace_changed".into());
    }
    let mut snapshot = frozen(&git, problem, commit).await?;
    let image = packages::compiled(snapshot.project.path(), env)?;
    if packages::load(problem, &mut snapshot, env, image.as_ref(), timeout)
        .await?
        .as_ref()
        != check.get("packageSourceDigest")
    {
        return Err("math_integrated_proof_mismatch".into());
    }
    let (source, digest) = (snapshot.source, snapshot.digest);
    let proof_hash = hash(source.as_bytes());
    if check["sourceDigest"] != digest
        || check["verification"]["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["proofHash"] != proof_hash)
    {
        return Err("math_integrated_proof_mismatch".into());
    }
    git.bytes(&["merge", "--ff-only", "--no-edit", commit])
        .await?;
    let head = git.head().await?;
    let actual = verify(
        &git,
        problem,
        &head,
        env,
        timeout,
        kernel::Pass::Evaluate,
        None,
    )
    .await?;
    if head != commit
        || actual["sourceDigest"] != check["sourceDigest"]
        || actual.get("packageSourceDigest") != check.get("packageSourceDigest")
        || !bound(problem, &actual)
    {
        return Err("math_integrated_proof_mismatch".into());
    }
    if let Some(command) = command.filter(|s| !s.is_empty()) {
        let installed = if image.is_none() && check.get("packageSourceDigest").is_some() {
            let project = git.root.join(string(problem, "projectRelative")?);
            let trusted_roots = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
                .as_str()
                .unwrap_or("");
            let root = theoremos_lean::packages::verified_cache(
                &project,
                snapshot.project.path(),
                trusted_roots,
            )
            .ok_or("math_evaluator_packages_unavailable")?;
            Some(fs::File::open(root).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let packages = image.as_ref().map(|base| &base.root).or(installed.as_ref());
        let mut verdict = external::evaluate(
            &git,
            problem,
            commit,
            (&snapshot.toolchain, env),
            command,
            packages,
        )
        .await?;
        verdict["verification"] = actual;
        return Ok(verdict);
    }
    Ok(
        json!({"method":"host-lean-kernel-all-targets","official":false,"status":"passed","verification":actual}),
    )
}

pub async fn evaluate(
    problem: &Value,
    check: &Value,
    env: &Value,
    timeout: Duration,
) -> Result<Value> {
    evaluate_with_command(problem, check, env, timeout, None).await
}

pub async fn evaluate_with_command(
    problem: &Value,
    check: &Value,
    env: &Value,
    timeout: Duration,
    command: Option<&str>,
) -> Result<Value> {
    // The evaluation budget covers the Git preflight and integration as well as Lean.
    let work = integrate(command, problem, check, env, timeout);
    if timeout.is_zero() {
        return work.await;
    }
    match tokio::time::timeout(timeout, work).await {
        Ok(result) => result,
        Err(_) => Ok(json!({"status":"error","reason":"math_evaluation_timeout","timedOut":true})),
    }
}
