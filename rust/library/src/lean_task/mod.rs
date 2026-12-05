//! Authenticate ordinary Lean tasks against their root commit and the host's pinned environments.
mod prepare;
use crate::{author::pack::import_name, catalog, host_release, io, knowledge::schema::parse_root};
pub use prepare::{bootstrap, bytes_for};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::LazyLock,
    time::Duration,
};
use theoremos_lean::{
    configuration::canonical,
    constraints,
    declarations::{self, Mode, whitespace},
};

type Result<T> = std::result::Result<T, String>;
type Env = HashMap<String, String>;
const IDENTITY: &str = "lean_task_identity_changed";
const INVALID: &str = "lean_task_seed_invalid";
const ENV_CHANGED: &str = "lean_task_environment_changed";
const PROJECT: &str = "generated/problem";
const SUBMISSION: &str = "Submission.lean";
pub const SOURCE_LIMIT: usize = 2 << 20;
static ENVIRONMENTS: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("environments.json")).unwrap());

pub fn current_environment(id: &str) -> Option<&'static Value> {
    ENVIRONMENTS.iter().find(|value| value["id"] == id)
}
pub fn environment_digest(id: &str) -> Option<&'static str> {
    ENVIRONMENTS
        .iter()
        .find(|v| v["id"] == id)?
        .get("dependencyDigest")?
        .as_str()
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn regular(path: &Path) -> Result<()> {
    canonical(path)?;
    if !fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("lean_task_path_invalid".into());
    }
    Ok(())
}
struct Baseline<'a> {
    workspace: &'a Path,
    commit: &'a str,
    env: &'a Env,
}
impl Baseline<'_> {
    async fn bytes(&self, args: &[&str], limit: usize) -> Result<Vec<u8>> {
        let args: Vec<_> = ["--no-replace-objects"]
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        let out = theoremos_solver::git::run(
            self.workspace.to_str().ok_or(IDENTITY)?,
            &args,
            self.env,
            &[],
            limit,
            Duration::from_secs(30),
        )
        .await;
        if out.error.is_some() || !out.status.is_some_and(|s| s.success()) {
            return Err("lean_task_seed_unavailable".into());
        }
        Ok(out.stdout)
    }
    async fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.bytes(args, 1 << 20).await?)
            .trim_matches(whitespace)
            .to_owned())
    }
    async fn blob(&self, file: &str, limit: usize) -> Result<Vec<u8>> {
        self.bytes(
            &[
                "cat-file",
                "blob",
                &format!("{}:{PROJECT}/{file}", self.commit),
            ],
            limit + 1,
        )
        .await
    }
    async fn check_tree(&self, expected: &[String]) -> Result<()> {
        let tree = self
            .bytes(&["ls-tree", "-r", "-z", self.commit], 1 << 20)
            .await?;
        let mut names = Vec::new();
        for entry in std::str::from_utf8(&tree)
            .map_err(|_| INVALID)?
            .split_terminator('\0')
        {
            let (id, path) = entry
                .strip_prefix("100644 blob ")
                .and_then(|s| s.split_once('\t'))
                .ok_or(INVALID)?;
            if !matches!(id.len(), 40 | 64) || !catalog::hex(id) {
                return Err(INVALID.into());
            }
            names.push(path);
        }
        let mut expected: Vec<_> = expected.iter().map(|p| format!("{PROJECT}/{p}")).collect();
        names.sort_unstable();
        expected.sort_unstable();
        if expected != names {
            return Err(INVALID.into());
        }
        Ok(())
    }
}
fn environment(receipt: &Value, seed: &Value) -> Result<Value> {
    if seed["lakeProject"] != receipt["lakeProject"] {
        return Err(ENV_CHANGED.into());
    }
    if let Some(project) = seed.get("lakeProject") {
        let env = lake_project_environment(project);
        if [seed, receipt].iter().any(|record| {
            record["environment"] != "standard"
                || record["environmentDigest"] != env["dependencyDigest"]
                || record.get("libraryBinding").is_some()
        }) || receipt["toolchain"] != env["toolchain"]
        {
            return Err(ENV_CHANGED.into());
        }
        return Ok(env);
    }
    let legacy = [seed, receipt]
        .iter()
        .all(|v| v.get("environment").is_none() && v.get("environmentDigest").is_none());
    let env = if legacy {
        ENVIRONMENTS.first()
    } else {
        ENVIRONMENTS.iter().find(|v| {
            v["id"] == seed["environment"]
                && v["dependencyDigest"] == seed["environmentDigest"]
                && receipt["environment"] == seed["environment"]
                && receipt["environmentDigest"] == seed["environmentDigest"]
        })
    }
    .ok_or(ENV_CHANGED)?;
    if receipt["toolchain"] != env["toolchain"] {
        return Err(ENV_CHANGED.into());
    }
    Ok(env.clone())
}

fn lake_project_environment(project: &Value) -> Value {
    let mut env = current_environment("standard").unwrap().clone();
    env["files"]["lakefile.toml"] = project["lakefile"].clone();
    env["files"]["lake-manifest.json"] = project["manifest"].clone();
    env["dependencyDigest"] = digest(theoremos_lean::configuration::canonical_json(&json!([
        env["dependencyDigest"],
        project
    ])))
    .into();
    env
}

fn inspect(source: &str, seed: &Value, saved_index: Option<&Value>) -> Result<(Value, Value)> {
    let task = seed["task"].as_str().ok_or(INVALID)?;
    if source.is_empty()
        || source.len() > SOURCE_LIMIT
        || source
            .bytes()
            .chain(task.bytes())
            .any(|b| matches!(b,0..=8|11|12|14..=31|127))
    {
        return Err("lean_task_input_invalid".into());
    }
    let index = |regions: &[declarations::Region<'_>]| {
        regions.iter().zip(declarations::qualified_names(source,regions))
        .map(|(r,name)|json!({"name":name,"kind":r.kind,"declarationHash":digest(&r.declaration_type)})).collect::<Vec<_>>()
    };
    let historical = saved_index.and_then(|saved| {
        let legacy = declarations::scan(source, Mode::LegacyWhere);
        let old_index = Value::Array(index(&legacy));
        (&old_index == saved).then_some((legacy, old_index))
    });
    let (regions, index) = if let Some(historical) = historical {
        historical
    } else {
        let regions = declarations::scan(source, Mode::Named);
        let index = Value::Array(index(&regions));
        (regions, index)
    };
    if regions.len() > 2048 {
        return Err("lean_task_declarations_limit".into());
    }
    let records = index.as_array().unwrap();
    let mut names = HashSet::new();
    let mut counts = HashMap::new();
    for item in records {
        let name = item["name"].as_str().unwrap();
        if !names.insert(name) {
            return Err("lean_task_declaration_names_ambiguous".into());
        }
        *counts.entry(name.rsplit('.').next().unwrap()).or_insert(0) += 1;
    }
    let mut definitions = HashSet::new();
    for v in seed["definitionTargets"].as_array().into_iter().flatten() {
        if !definitions.insert(v.as_str().ok_or(INVALID)?)
            || !records
                .iter()
                .any(|r| r["kind"] != "theorem" && r["name"] == *v)
        {
            return Err("lean_task_definition_target_invalid".into());
        }
    }
    let mut obligations = Vec::new();
    for r in records {
        let name = r["name"].as_str().unwrap();
        if r["kind"] == "theorem" || definitions.contains(name) {
            if counts[name.rsplit('.').next().unwrap()] > 1 {
                return Err(format!("lean_task_target_name_ambiguous: {name}"));
            }
            obligations.push(json!({"name":name,"declarationHash":r["declarationHash"]}));
        }
    }
    if obligations.is_empty() {
        return Err("lean_task_targets_missing".into());
    }
    if !declarations::all_theorems_indexed(source, &regions) {
        return Err("lean_task_declaration_invalid".into());
    }
    Ok((index, json!(obligations)))
}
fn binding(
    receipt: &Value,
    env: &Value,
    names: &[&String],
    config: Option<&String>,
    manifest: &[u8],
    workspace: &Path,
) -> Result<()> {
    let binding = &receipt["libraryBinding"];
    let id = receipt["contract"]["problemId"].as_str().ok_or(IDENTITY)?;
    if let Some(path) = config {
        let target = host_release::Target {
            toolchain: env["toolchain"].as_str().unwrap(),
            lake_manifest: manifest,
            runtime_digest: env["dependencyDigest"].as_str().unwrap(),
        };
        if host_release::resolve_host(Path::new(path), workspace, id, None, target)?["binding"]
            != *binding
        {
            return Err("library_host_binding_changed".into());
        }
    } else if binding.get("hostConfiguration").is_some() {
        return Err("library_host_binding_changed".into());
    }
    if !binding.is_null() {
        let modules: Vec<_>=names.iter().map(|file|json!({"file":file,"module":import_name(file),"sha256":receipt["libraryPack"]["files"][*file]})).collect();
        let pack = receipt["libraryPack"]["digest"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| digest("null"));
        if binding["taskId"] != id
            || binding["runtimeEnvironmentDigest"] != env["dependencyDigest"]
            || binding["environment"]["toolchain"] != env["toolchain"]
            || binding["environment"]["mathlib"] != env["mathlibRevision"]
            || binding["effectivePackDigest"] != pack
            || binding["moduleSetSha256"] != digest(catalog::canonical(json!(modules)))
        {
            return Err("lean_task_library_binding_mismatch".into());
        }
    }
    Ok(())
}

pub async fn read(file: &Path, vars: &Env) -> Result<Value> {
    let file = io::absolute(file)?;
    regular(&file)?;
    if file.metadata().map_err(|e| e.to_string())?.len() > (4 * SOURCE_LIMIT) as u64 {
        return Err("lean_task_receipt_invalid".into());
    }
    let raw =
        serde_json::from_str(&io::text(&file, 4 * SOURCE_LIMIT)?).map_err(|e| e.to_string())?;
    let receipt = parse_root("leanTaskReceipt", &raw).ok_or("lean_task_receipt_invalid")?;
    let ws = file.parent().ok_or(IDENTITY)?;
    let project = ws.join(PROJECT);
    canonical(&project)?;
    canonical(&ws.join(".git"))?;
    let git = Baseline {
        workspace: ws,
        commit: receipt["baseCommit"].as_str().ok_or(IDENTITY)?,
        env: vars,
    };
    if !ws.join(".git").is_dir()
        || receipt["workspaceRoot"] != json!(ws)
        || receipt["projectRoot"] != json!(project)
        || receipt["activeProblemPath"] != json!(file)
        || file != ws.join("active-problem.json")
        || git.text(&["rev-parse", "--show-toplevel"]).await? != ws.to_str().ok_or(IDENTITY)?
        || git.text(&["rev-list", "--max-parents=0", "HEAD"]).await? != git.commit
    {
        return Err(IDENTITY.into());
    }
    let message = git.text(&["show", "-s", "--format=%B", git.commit]).await?;
    let seed: Value = serde_json::from_str(
        message
            .strip_prefix("TheoremOS Lean task seed\n\n")
            .ok_or(INVALID)?,
    )
    .map_err(|_| INVALID)?;
    let seed = parse_root("leanTaskSeed", &seed).ok_or(INVALID)?;
    let env = environment(&receipt, &seed)?;
    if seed["libraryPack"] != receipt["libraryPack"]
        || seed["libraryBinding"] != receipt["libraryBinding"]
    {
        return Err(IDENTITY.into());
    }
    let frozen = seed["libraryPack"]["files"].as_object();
    let mut modules: Vec<_> = frozen.into_iter().flat_map(|m| m.keys()).collect();
    modules.sort_unstable();
    if frozen.is_some() && (modules.is_empty() || modules.iter().any(|f| !catalog::module_file(f)))
    {
        return Err(IDENTITY.into());
    }
    let trusted: Vec<_> = ["Challenge.lean"]
        .into_iter()
        .chain(env["files"].as_object().unwrap().keys().map(String::as_str))
        .collect();
    let owned: Vec<_> = [SUBMISSION]
        .into_iter()
        .chain(modules.iter().map(|s| s.as_str()))
        .collect();
    let expected = trusted
        .iter()
        .chain(&owned)
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    git.check_tree(&expected).await?;
    let source = git.blob("Challenge.lean", SOURCE_LIMIT).await?;
    let source = std::str::from_utf8(&source).map_err(|_| INVALID)?;
    if seed["sourceHash"] != digest(source) {
        return Err(INVALID.into());
    }
    let (declarations, obligations) = inspect(source, &seed, receipt.get("declarations"))?;
    if declarations != receipt["declarations"]
        || obligations != receipt["publicObligations"]
        || contract(source, seed["task"].as_str().unwrap()) != receipt["contract"]
    {
        return Err(IDENTITY.into());
    }
    if json!(trusted) != receipt["trustedFiles"]
        || json!(owned) != receipt["solverOwnedFiles"]
        || git.blob(SUBMISSION, SOURCE_LIMIT).await? != source.as_bytes()
    {
        return Err(IDENTITY.into());
    }
    let mut manifest = Vec::new();
    for name in trusted {
        let path = project.join(name);
        regular(&path)?;
        let bytes = git.blob(name, SOURCE_LIMIT).await?;
        let expected = if name == "Challenge.lean" {
            &seed["sourceHash"]
        } else {
            &env["files"][name]
        };
        if *expected != digest(&bytes) || bytes != fs::read(&path).map_err(|e| e.to_string())? {
            return Err(format!("lean_task_protected_file_changed:{name}"));
        }
        if name == "lake-manifest.json" {
            manifest = bytes
        }
    }
    for name in &owned {
        regular(&project.join(name))?;
    }
    for name in &modules {
        if frozen.unwrap()[*name] != digest(git.blob(name, 4 << 20).await?) {
            return Err(IDENTITY.into());
        }
    }
    binding(
        &receipt,
        &env,
        &modules,
        vars.get("THEOREMOS_LIBRARY_HOST_CONFIG"),
        &manifest,
        ws,
    )?;
    Ok(receipt)
}

pub fn problem(workspace: &Path, receipt_file: &Path, env: &Env) -> Result<Value> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let receipt = read(receipt_file, env).await?;
        let problem =
            theoremos_solver::problem::from_authenticated_receipt(workspace, &receipt, env).await?;
        constraints::check(
            Path::new(receipt["projectRoot"].as_str().unwrap()),
            &problem,
        )
        .map_err(|e| e["message"].as_str().unwrap_or(INVALID).to_owned())?;
        Ok(problem)
    })
}

pub(crate) fn task_id(source: &str) -> String {
    contract(source, "")["problemId"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn contract(source: &str, task: &str) -> Value {
    let statement_hash = |kind: &str, statement: &str| {
        digest(
            json!({
                "schema":format!("deepscientist.mathematics.{kind}-statement.v1"),
                "statement":statement.trim_matches(whitespace), "assumptions":[]
            })
            .to_string(),
        )
    };
    let lean_hash = statement_hash("lean", source);
    json!({
        "problemId":format!("lean-task-{}", &lean_hash[..16]), "informalStatement":task, "formalStatement":source,
        "assumptions":[], "knownTraps":["Preserve the original declarations and frozen project inputs."],
        "acceptanceCriteria":["Every original target passes independent Lean kernel verification without sorry or unapproved axioms."],
        "officialVerificationCommand":"User-provided Lean task: independent host verification, not an official benchmark.",
        "statementHash":statement_hash("informal",task), "leanStatementHash":lean_hash
    })
}
