//! Build a fresh IMO workspace from the adapter's pinned public Git tree.
mod receipt;
pub use receipt::problem;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use theoremos_solver::git;

const PIN: &str = "834c01f2ecac89b648759b1c95bc6180b0ede149";
const REPO: &str = "https://github.com/humanfia/imo2026.git";
const TRUSTED: [&str; 8] = [
    "Challenge.lean",
    "lakefile.lean",
    "lakefile.toml",
    "lake-manifest.json",
    "lean-toolchain",
    "MathFlowBench/CacheWarm.lean",
    "MathFlowBench/DeepScientistGenerated/A_probe/Probe.lean",
    "docs/humanize/math-contract.json",
];
const COMMAND: &str = "lake env lean Submission.lean";
type Result<T> = std::result::Result<T, String>;
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn pretty(value: &Value) -> Result<String> {
    Ok(serde_json::to_string_pretty(value).map_err(error)? + "\n")
}

fn names(number: u8) -> &'static [&'static str] {
    match number {
        1 => &[
            "statement_a_termination",
            "statement_a_unique_large",
            "statement_b_invariance",
            "terminal_value_eq_Mval",
            "Mval_gt_one",
        ],
        3 => &[
            "pieceLengths_sum",
            "pieceLengths_length",
            "L_mem_Icc",
            "V_eq",
            "lower_bound",
            "upper_bound",
        ],
        _ => &["main_theorem"],
    }
}
struct Git {
    env: HashMap<String, String>,
}
impl Git {
    async fn bytes(
        &self,
        root: &Path,
        args: &[&str],
        limit: usize,
        reason: &str,
    ) -> Result<Vec<u8>> {
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let output = git::run(
            root.to_str().ok_or("math_path_invalid")?,
            &args,
            &self.env,
            &[],
            limit,
            Duration::from_secs(30),
        )
        .await;
        if output.error.is_some() || !output.status.is_some_and(|s| s.success()) {
            return Err(reason.into());
        }
        Ok(output.stdout)
    }
    async fn identity(&self, root: &Path, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(
            self.bytes(
                root,
                args,
                4 * 1024 * 1024,
                "imo2026_git_identity_unavailable",
            )
            .await?,
        )
        .map_err(error)?
        .trim()
        .into())
    }
    async fn blob(&self, root: &Path, relative: &str) -> Result<Vec<u8>> {
        const REASON: &str = "imo2026_source_blob_unavailable";
        let tree = self
            .bytes(
                root,
                &["ls-tree", "-z", PIN, "--", relative],
                1024 * 1024,
                REASON,
            )
            .await?;
        let (meta, name) = std::str::from_utf8(&tree)
            .ok()
            .and_then(|s| s.strip_suffix('\0'))
            .and_then(|s| s.split_once('\t'))
            .ok_or(REASON)?;
        let oid = meta.strip_prefix("100644 blob ").ok_or(REASON)?;
        if name != relative
            || !(40..=64).contains(&oid.len())
            || !oid.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
        {
            return Err(REASON.into());
        }
        let object = format!("{PIN}:{relative}");
        if self
            .bytes(root, &["cat-file", "-t", &object], 1024, REASON)
            .await?
            != b"blob\n"
        {
            return Err(REASON.into());
        }
        self.bytes(
            root,
            &["cat-file", "blob", &object],
            16 * 1024 * 1024,
            REASON,
        )
        .await
    }
}
fn mkdir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(error)
}
fn write(file: &Path, bytes: &[u8]) -> Result<()> {
    mkdir(file.parent().ok_or("math_path_invalid")?)?;
    let mut handle = OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .open(file)
        .map_err(error)?;
    handle
        .write_all(bytes)
        .and_then(|()| handle.sync_all())
        .map_err(error)
}
fn directory(root: &Path, label: &str) -> Result<()> {
    if !root.symlink_metadata().map_err(error)?.is_dir() {
        return Err(format!("imo2026_{label}_must_be_directory"));
    }
    if root.canonicalize().map_err(error)? != root {
        return Err(format!("imo2026_{label}_must_not_be_symlink"));
    }
    Ok(())
}
fn contract(number: u8, id: &str, source: &str) -> Value {
    let statement = format!(
        "IMO 2026 Q{number}: authoritative public Lean statement from the pinned Humanfia source."
    );
    let formal = source.trim_matches(theoremos_lean::declarations::whitespace);
    let digest = |kind: &str, text: &str| {
        hash(json!({"schema":format!("deepscientist.mathematics.{kind}-statement.v1"),"statement":text,"assumptions":[]}).to_string())
    };
    json!({"problemId":id,"informalStatement":statement,"formalStatement":formal,"assumptions":[],"statementHash":digest("informal",&statement),
        "leanStatementHash":digest("lean",formal),"knownTraps":[
        "Do not edit Challenge.lean or the pinned public source metadata.",
        "Do not edit lakefile.toml or the runtime-owned source probe marker.",
        "Do not use sorry, admit, native_decide, unsafe, or unapproved axioms.",
        "Existing candidate proofs outside this runtime-owned workspace are not inputs."],
        "acceptanceCriteria":[format!("Preserve the exact public declarations for {}.",names(number).join(", ")),
        "Produce a compiling solver-owned Submission.lean in the isolated workspace.",
        "Pass the host-owned evaluator after the solver commit is frozen."],"officialVerificationCommand":COMMAND})
}
fn policy() -> Value {
    json!({"mode":"local_compile_only","command":COMMAND,"policyDigest":hash(json!({"schema":"deepscientist.mathematics.imo2026-evaluator-policy.v1","command":COMMAND}).to_string()),"official":false})
}
fn contract_file(id: &str, contract: &Value) -> Value {
    json!({"schema":"deepscientist.imo2026.math-contract.v1","problemContract":contract,"alignmentTemplate":{
        "problemId":id,"statementHash":contract["statementHash"],"leanStatementHash":contract["leanStatementHash"],"goalInOwnWords":contract["formalStatement"],
        "quantifiedObjects":[format!("All quantified objects in {id}.")],"assumptions":[],"forbiddenChanges":contract["knownTraps"],
        "officialVerificationCommand":COMMAND,"verdict":"exact","assumptionDelta":[],"quantifierDelta":[],"domainDelta":[]}})
}
fn source_names(source: &str) -> Vec<&str> {
    let theorem = regex::Regex::new(r"(?m)^\s*theorem\s+([A-Za-z_][A-Za-z0-9_']*)").unwrap();
    let mut declared = Vec::new();
    for m in theorem.captures_iter(source) {
        let name = m.get(1).unwrap().as_str();
        if !declared.contains(&name) {
            declared.push(name);
        }
    }
    declared
}
async fn protected_source(
    git: &Git,
    repo: &Path,
    file: &str,
    id: &str,
    source: &str,
    contract: &Value,
) -> Result<Vec<u8>> {
    Ok(match file {
        "Challenge.lean" => source.as_bytes().to_vec(),
        "lakefile.toml" => include_bytes!("lakefile.toml.in").to_vec(),
        "MathFlowBench/DeepScientistGenerated/A_probe/Probe.lean" => {
            b"import Mathlib\n\nnamespace DeepScientistGenerated\n\nend DeepScientistGenerated\n"
                .to_vec()
        }
        "docs/humanize/math-contract.json" => pretty(&contract_file(id, contract))?.into_bytes(),
        _ => git.blob(repo, &format!("base/{file}")).await?,
    })
}
async fn prepare(repo: &Path, workspace: &Path, id: &str, number: u8) -> Result<Value> {
    let git = Git {
        env: std::env::vars().collect(),
    };
    directory(repo, "repository")?;
    if git
        .identity(repo, &["rev-parse", "--show-toplevel"])
        .await?
        != repo.to_string_lossy()
    {
        return Err("imo2026_repository_identity".into());
    }
    if git.identity(repo, &["rev-parse", "HEAD"]).await? != PIN {
        return Err("imo2026_source_commit_mismatch".into());
    }
    let relative = format!("base/IMO2026/Q{number}/problem.lean");
    let original = git.blob(repo, &relative).await?;
    let decoded = std::str::from_utf8(&original).map_err(error)?;
    let source = decoded.strip_prefix('\u{feff}').unwrap_or(decoded);
    let declared = source_names(source);
    if declared != names(number) {
        return Err("imo2026_theorem_identity_mismatch".into());
    }
    if workspace.exists() {
        if !workspace.symlink_metadata().map_err(error)?.is_dir()
            || workspace.read_dir().map_err(error)?.next().is_some()
        {
            return Err("imo2026_workspace_must_be_fresh".into());
        }
    } else {
        mkdir(workspace)?;
    }
    directory(workspace, "workspace")?;
    let project = workspace.join("generated").join(id);
    let contract = contract(number, id, source);
    let mut originals = Vec::new();
    for file in TRUSTED {
        let bytes = protected_source(&git, repo, file, id, source, &contract).await?;
        write(&project.join(file), &bytes)?;
        originals.push((file, hash(bytes)));
    }
    write(&project.join("Submission.lean"), source.as_bytes())?;
    for args in [
        &["init", "--quiet"][..],
        &["config", "user.email", "deepscientist@localhost"],
        &["config", "user.name", "DeepScientist"],
        &["add", "--", "generated"],
        &["commit", "--quiet", "-m", "IMO2026 public solver baseline"],
    ] {
        git.bytes(
            workspace,
            args,
            4 * 1024 * 1024,
            "imo2026_workspace_git_init_failed",
        )
        .await?;
    }
    OpenOptions::new()
        .append(true)
        .open(workspace.join(".git/info/exclude"))
        .and_then(|mut f| f.write_all(b"\n/active-problem.json\n/generated/*/.lake/\n"))
        .map_err(error)?;
    let base = git.identity(workspace, &["rev-parse", "HEAD"]).await?;
    let evaluator = policy();
    let receipt_file = workspace.join("active-problem.json");
    let receipt = json!({
        "schema":"deepscientist.mathematics.imo2026-bootstrap-receipt.v1","adapterId":"imo2026","adapterVersion":"1",
        "receiptId":format!("imo2026-bootstrap:{id}:{}",&hash(format!("{PIN}\0{}",hash(source)))[..24]),
        "problemId":id,"sourceRepositoryUrl":REPO,"sourceRepositoryRoot":repo,"sourceCommit":PIN,"sourceRelativePath":relative,"sourceSha256":hash(&original),
        "theoremNames":declared,"workspaceRoot":workspace,"projectRoot":project,"activeProblemPath":receipt_file,"baseCommit":base,
        "trustedFiles":TRUSTED,"solverOwnedFiles":["Submission.lean"],"toolchain":fs::read_to_string(project.join("lean-toolchain")).map_err(error)?.trim(),
        "contract":contract,"evaluator":evaluator,"createdAt":SystemTime::now().duration_since(UNIX_EPOCH).map_err(error)?.as_millis() as u64});
    write(&receipt_file, pretty(&receipt)?.as_bytes())?;
    // Check the frozen inputs and the generated workspace at the same publication boundary as the original CLI.
    if git.identity(repo, &["rev-parse", "HEAD"]).await? != PIN {
        return Err("imo2026_source_commit_mismatch".into());
    }
    git.bytes(
        workspace,
        &["merge-base", "--is-ancestor", &base, "HEAD"],
        4 * 1024 * 1024,
        "imo2026_workspace_commit_mismatch",
    )
    .await?;
    for (file, expected) in originals {
        let path = project.join(file);
        if path.canonicalize().map_err(error)? != path
            || !path.is_file()
            || hash(fs::read(path).map_err(error)?) != expected
        {
            return Err("imo2026_trusted_file_hash_mismatch".into());
        }
    }
    Ok(receipt)
}
pub fn run(args: &[String]) -> Result<()> {
    if args.iter().any(|s| s == "--help") {
        println!(
            "Usage: theorem-os bootstrap-imo --repo DIR --problem ID --workspace DIR [--receipt FILE]\nSupported IDs: imo2026_q1, imo2026_q2, imo2026_q3, imo2026_q4, imo2026_q5, imo2026_q6"
        );
        return Ok(());
    }
    let mut flags = HashMap::new();
    let mut it = args.iter().map(String::as_str);
    while let Some(arg) = it.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(key, "--repo" | "--workspace" | "--problem" | "--receipt") {
            return Err(format!("Unknown argument: {key}"));
        }
        let v = inline
            .or_else(|| it.next().filter(|s| !s.starts_with("--")))
            .ok_or_else(|| format!("{key} requires a value"))?;
        if flags.insert(key, v).is_some() {
            return Err(format!("Duplicate argument: {key}"));
        }
    }
    let required = |key: &str| {
        flags
            .get(key)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("{key} is required"))
    };
    let id = required("--problem")?;
    let number = (1..=6)
        .find(|n| format!("imo2026_q{n}") == id)
        .ok_or_else(|| format!("Unsupported IMO2026 problem: {id}"))?;
    let cwd = std::env::current_dir().map_err(error)?;
    let abs = |s: &str| {
        let mut p = PathBuf::new();
        for component in cwd.join(s).components() {
            if component == std::path::Component::ParentDir {
                p.pop();
            } else {
                p.push(component);
            }
        }
        p
    };
    let repo = abs(required("--repo")?);
    let workspace = abs(required("--workspace")?);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(error)?;
    let receipt = runtime.block_on(prepare(&repo, &workspace, id, number))?;
    let path = flags
        .get("--receipt")
        .filter(|s| !s.is_empty())
        .map(|p| abs(p))
        .unwrap_or_else(|| workspace.join("active-problem.json"));
    if path != workspace.join("active-problem.json") {
        if path.exists() {
            return Err("Receipt path already exists".into());
        }
        write(&path, pretty(&receipt)?.as_bytes())?;
    }
    println!(
        "{}",
        json!({"problemId":id,"workspaceRoot":workspace,"projectRoot":receipt["projectRoot"],"activeProblemPath":receipt["activeProblemPath"],"receiptPath":path,"sourceCommit":PIN,"theoremNames":receipt["theoremNames"],"evaluator":receipt["evaluator"]})
    );
    Ok(())
}
