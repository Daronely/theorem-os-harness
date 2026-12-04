//! Build the ordinary independent worker context for the pristine tutorial startup path.
//! The human-readable instructions are generated from the hosted worker contract.
//! All task content and filenames below come from the frozen state and Git objects.
mod permissions;
pub use permissions::permissions;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Component, Path},
    process::Command,
};
use theoremos_lean::declarations::{self, Mode};
const REFERENCE: &str = "Read full proofs and namespace/section/instance context with git show COMMIT:PATH in this isolated worktree. Source references identify immutable content; they grant no proof acceptance.";
fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}
fn string<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .ok_or_else(|| format!("math_context_missing_required:{k}"))
}
fn array<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, String> {
    v[k].as_array()
        .ok_or_else(|| format!("math_context_missing_required:{k}"))
}
fn text(path: &Path) -> Result<&str, String> {
    path.to_str().ok_or_else(|| "math_path_invalid".into())
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
fn relative(path: &str) -> Result<&Path, String> {
    if path.is_empty()
        || path.contains(['\\', '\0'])
        || path
            .split('/')
            .any(|s| s.is_empty() || s == "." || s == "..")
        || Path::new(path)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err("math_path_invalid".into());
    }
    Ok(Path::new(path))
}
fn project_fields(v: &Value, keys: &[&str]) -> Value {
    let mut result = json!({});
    for k in keys {
        if let Some(field) = v.get(k) {
            result[*k] = field.clone();
        }
    }
    result
}
fn frozen_file(worktree: &Path, commit: &str, path: &Path) -> Result<String, String> {
    if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("math_context_missing_required:frozen-source-commit".into());
    }
    let read = |args: &[&str]| -> Result<Vec<u8>, String> {
        let output = Command::new("/usr/bin/git")
            .current_dir(worktree)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err("math_context_missing_required:frozen-source".into())
        }
    };
    let name = text(path)?;
    let tree = read(&["--literal-pathspecs", "ls-tree", "-z", commit, "--", name])?;
    if !tree.starts_with(b"100644 blob ") && !tree.starts_with(b"100755 blob ") {
        return Err("math_context_missing_required:frozen-source".into());
    }
    String::from_utf8(read(&["show", &format!("{commit}:{name}")])?).map_err(|e| e.to_string())
}
fn instructions(paths: HashMap<&str, String>) -> Result<String, String> {
    let mut src = include_str!("direct-instructions.txt");
    let mut result = String::new();
    while let Some((prefix, tail)) = src.split_once("{{") {
        let (key, next) = tail
            .split_once("}}")
            .ok_or("invalid direct worker template")?;
        result.push_str(prefix);
        result.push_str(paths.get(key).ok_or("unknown direct worker template key")?);
        src = next;
    }
    result.push_str(src);
    Ok(result)
}

pub fn build(
    state: &Value,
    task_text: &str,
    worktree: &Path,
    tools: &Path,
    env_file: &Path,
    feedback: Option<&str>,
) -> Result<Value, String> {
    let problem = &state["problem"];
    if !matches!(problem["kind"].as_str(), Some("example" | "lean-task"))
        || (state.get("cooperation").is_some()
            && !(state["planApproval"] == true
                && state["agentTeam"]["transport"] == "native-agent-control"))
        || state.get("researchSkill").is_some()
        || !env_file.to_string_lossy().ends_with(".json")
    {
        return Err("math_native_context_scope".into());
    }
    let contract = &problem["contract"];
    let commit = string(problem, "baseCommit")?;
    let project_relative = relative(string(problem, "projectRelative")?)?;
    let project = worktree.join(project_relative);
    let mut files = vec![];
    let mut edit_paths = vec![];
    let mut order = json!({});
    let mut proof_files = vec![];
    let targets: Vec<_> = array(problem, "targets")?
        .iter()
        .map(|target| project_fields(target, &["theoremName", "declarationHash", "proofPath"]))
        .collect();
    for target in &targets {
        let file = string(target, "proofPath")?;
        if !proof_files.contains(&file) {
            proof_files.push(file);
        }
    }
    let mut frozen_library = Vec::new();
    for owned in array(problem, "ownedFiles")? {
        let file = owned
            .as_str()
            .ok_or("math_context_missing_required:owned-file")?;
        let path = relative(file)?;
        if path.file_name().is_some_and(|n| n == "Solution.lean") {
            return Err("math_native_context_scope".into());
        }
        if let Some(digest) = problem["frozenFiles"].get(file) {
            let path = project_relative.join(path);
            let source = frozen_file(worktree, commit, &path)?;
            if *digest != hash(&source) {
                return Err(format!("math_context_stale_required:frozen-source:{file}"));
            }
            frozen_library.push(json!({"path":path,"commit":commit,"digest":digest}));
            continue;
        }
        edit_paths.push(text(&project.join(path))?.to_owned());
        let relative = project_relative.join(path);
        let source = frozen_file(worktree, commit, &relative)?;
        let regions = declarations::scan(&source, Mode::Named);
        let mut context = source.clone();
        let records = problem["declarations"][file]
            .as_array()
            .ok_or("math_context_missing_required:frozen-declarations")?;
        if source.len() > 65536 || regions.len() != records.len() {
            return Err("math_native_context_scope".into());
        }
        let declarations: Vec<_> = records
            .iter()
            .map(|v| project_fields(v, &["name", "qualifiedName", "header", "body"]))
            .collect();
        let names: Vec<_> = declarations.iter().map(|v| v["name"].clone()).collect();
        order[file] = json!(names);
        for (region, record) in regions.iter().zip(&declarations).rev() {
            if record["name"] != region.name
                || record["header"] != region.declaration_type
                || record
                    .get("body")
                    .is_some_and(|b| *b != hash(source[region.body..region.end].trim()))
            {
                return Err(format!("math_context_stale_required:frozen-source:{file}"));
            }
            let target = targets.iter().any(|t| {
                t["proofPath"] == file
                    && t["theoremName"].as_str().and_then(|n| n.rsplit('.').next())
                        == region.name.rsplit('.').next()
            });
            if region.kind == "theorem" || target {
                context.replace_range(
                    region.body..region.end,
                    "\n/- Proof body omitted by the host context compiler. -/\n",
                );
            }
        }
        files.push(json!({"commit":commit,"path":relative,"contextDigest":problem["sourceStructure"][file],"imports":problem["sourceImports"][file],"declarations":declarations,"context":context}));
    }
    // The hosted example reconstructs its Problem from the public receipt. Preserve that receipt's
    // file order when serializing the provider message even if the archive writer sorts object keys.
    let receipt: Value = serde_json::from_slice(
        &std::fs::read(string(problem, "activeProblemPath")?).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let trusted:Vec<_>=array(&receipt,"trustedFiles")?.iter().map(|f|{
        let f=f.as_str().ok_or("math_context_missing_required:trusted-file")?;
        Ok(json!({"commit":commit,"path":project_relative.join(relative(f)?),"digest":problem["trustedFiles"][f]}))
    }).collect::<Result<_,String>>()?;
    let command = if tools.extension().is_some_and(|e| e == "native") {
        quote(text(tools)?)
    } else {
        format!("bun {}", quote(text(tools)?))
    };
    let instructions = instructions(HashMap::from([
        ("worktree", text(worktree)?.to_owned()),
        ("workspace", quote(text(worktree)?)),
        ("project", quote(text(&project)?)),
        ("index", quote(text(&worktree.join("DECLARATIONS.jsonl"))?)),
        ("editable", edit_paths.join(", ")),
        ("command", command.clone()),
        (
            "proof-files",
            proof_files
                .iter()
                .map(|f| format!("--file {}", quote(f)))
                .collect::<Vec<_>>()
                .join(" "),
        ),
        ("environment", text(env_file)?.to_owned()),
    ]))?;
    let mut source_references =
        json!({"baseCommit":commit,"retrieval":REFERENCE,"files":files,"trustedFiles":trusted});
    if !frozen_library.is_empty() {
        source_references["frozenLibraryFiles"] = json!(frozen_library);
    }
    let mut sections = vec![
        (
            "original-problem",
            "problem",
            format!(
                "{task_text}\n\nOriginal problem:\n{}",
                string(contract, "formalStatement")?
            ),
        ),
        (
            "original-assumptions",
            "problem",
            format!(
                "Frozen assumptions and problem identity:\n{}",
                json!({"problemReceiptDigest":problem["receiptDigest"],"statementHash":contract["statementHash"],"leanStatementHash":contract["leanStatementHash"],"informalStatement":contract["informalStatement"],"assumptions":contract["assumptions"]})
            ),
        ),
        (
            "frozen-sources",
            "sources",
            format!(
                "Frozen source context and immutable retrieval references:\n{}",
                source_references
            ),
        ),
    ];
    if source_references.get("frozenLibraryFiles").is_some() {
        sections.push((
            "frozen-library",
            "sources",
            "The frozen library files are available in the worktree. Inspect them for existing declarations and import them where useful. Do not edit those files.".into(),
        ));
    }
    if let Some(digest) = state["continuationDigest"].as_str() {
        let snapshot = env_file
            .parent()
            .ok_or("math_path_invalid")?
            .join("continuation.json");
        let access = format!(
            "{command} continuation search --snapshot {} --sha256 {} --query",
            quote(text(&snapshot)?),
            quote(digest),
        );
        sections.push((
            "continuation",
            "sources",
            format!(
                "The host imported proof sources from an earlier run. Treat them and the frozen worker drafts as advisory material. Independently check any proof you reuse. Search the frozen archive with `{access} 'QUERY'`."
            ),
        ));
    }
    if let Some(f) = feedback.filter(|f| !f.is_empty()) {
        sections.push((
            "current-feedback",
            "feedback",
            format!("Current host feedback (preserve the frozen original problem):\n{f}"),
        ));
    }
    sections.extend([
        (
            "declaration-order",
            "sources",
            format!("Frozen declaration order by file:\n{order}"),
        ),
        (
            "original-targets",
            "problem",
            format!("Original targets:\n{}", json!(targets)),
        ),
    ]);
    let content = sections
        .iter()
        .map(|(_, _, s)| s.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let included = sections
        .iter()
        .map(|(id, kind, text)| json!({"id":id,"kind":kind,"required":true,"bytes":text.len()}))
        .collect::<Vec<_>>();
    let max_bytes = 512 * 1024;
    let mut manifest = json!({"schema":"theorem-os.task-context.v1","evidence":"recorded-not-replayed","maxBytes":max_bytes,"usedBytes":0,"mandatoryBytes":0,"maxOptionalBytes":65536,"optionalBytes":0,
        "contentDigest":hash(&json!({"instructions":instructions,"message":content}).to_string()),"requiredTaskIds":[],"included":included,"omitted":[]});
    let message = loop {
        let message = format!("{content}\n\nContext compilation manifest:\n{manifest}");
        let size = instructions.len() + message.len();
        if manifest["usedBytes"] == size {
            break message;
        }
        if size > max_bytes {
            return Err(format!(
                "math_context_mandatory_overflow:{size}>{max_bytes}"
            ));
        }
        manifest["usedBytes"] = size.into();
        manifest["mandatoryBytes"] = size.into();
    };
    Ok(json!({"instructions":instructions,"message":message,"manifest":manifest}))
}
