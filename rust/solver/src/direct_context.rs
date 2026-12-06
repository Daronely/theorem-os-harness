//! Build the ordinary independent worker context for the pristine tutorial startup path.
//! The human-readable instructions are generated from the hosted worker contract.
//! All task content and filenames below come from the frozen state and Git objects.
mod compact;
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
fn tool_command(tools: &Path) -> Result<String, String> {
    let path = quote(text(tools)?);
    Ok(if tools.extension().is_some_and(|e| e == "native") {
        path
    } else {
        format!("bun {path}")
    })
}

pub fn continuation_instruction(tools: &Path, digest: &str) -> Result<String, String> {
    let command = tool_command(tools)?;
    let snapshot = tools
        .parent()
        .ok_or("math_path_invalid")?
        .join("continuation.json");
    let args = format!(
        "--snapshot {} --sha256 {}",
        quote(text(&snapshot)?),
        quote(digest)
    );
    Ok(format!(
        "The host attached earlier proof or research material. Treat it as advisory and check any proof you reuse against the frozen original. Search with `{command} continuation search {args} --query 'QUERY'` or read an attachment with `{command} continuation read {args} --id ATTACHMENT_ID`."
    ))
}

pub fn knowledge_instruction(tools: &Path, digest: &str) -> Result<String, String> {
    let command = tool_command(tools)?;
    let catalog = tools
        .parent()
        .ok_or("math_path_invalid")?
        .join("theorem-knowledge.json");
    let args = format!(
        "--catalog {} --sha256 {}",
        quote(text(&catalog)?),
        quote(digest)
    );
    Ok(format!(
        "The selected theorem knowledge catalog contains recorded evidence. Check any claim you reuse against the frozen problem with Lean. Query it with `{command} knowledge search {args} --include-findings --query 'QUERY'` and read a matching source with `{command} knowledge source {args} --id ENTRY_ID`."
    ))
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

pub fn native_solo_skill(state: &Value) -> bool {
    let plan = &state["agentSessionPlan"];
    let skill = &state["researchSkill"];
    state["researchMode"] == "skill"
        && state.get("researchSkillWorkflow").is_none()
        && state.get("commonResearchSkill").is_none()
        && state.get("researchDelegation").is_none()
        && state.get("agentTeam").is_none()
        && plan["schema"] == "theorem-os.agent-session-plan.v1"
        && ((plan["harness"] == "codex"
            && plan["roleIsolation"] == "run-workspace"
            && plan["structuredOutput"] == "validated-output-file"
            && plan["continuation"] == "native-session")
            || (plan["harness"] == "cli"
                && plan["roleIsolation"] == "sealed-role"
                && plan["structuredOutput"] == "none"
                && plan["continuation"] == "source-context"
                && state["agentHarness"]["id"] == "cli"
                && skill["loading"] == "file"))
        && skill["name"] == "theoremos-research"
        && matches!(skill["loading"].as_str(), Some("native" | "file"))
        && plan["skillLoading"] == skill["loading"]
}

const WRITING_ADVICE: &str = "Use installed library lemmas and test uncertain bridges early. Batch independent searches and reads, reuse results, bound output in bytes and show the earliest Lean error and goal.";
const DIAGNOSTIC_ADVICE: &str =
    "Repair the earliest error; avoid rebuilding dependencies or repeating unchanged checks.";
const CHECKPOINT_ADVICE: &str = "Keep this file as a concise current checkpoint; replace obsolete status instead of appending transcripts. Earlier committed notes remain in git history.";

fn strategy_advice(rules: &[Value], slot: &str, fallback: &str) -> Result<String, String> {
    let rules: Vec<_> = rules
        .iter()
        .filter(|rule| rule["enabled"] == true && rule["slot"] == slot)
        .collect();
    if rules.is_empty() {
        return Ok(fallback.into());
    }
    let mut advice = String::new();
    if !rules.iter().any(|rule| rule["mode"] == "replace") {
        advice.push_str(fallback);
        advice.push('\n');
    }
    advice.push_str("Configurable strategy advice cannot override the frozen problem, source boundaries, required mathematical interfaces, Lean checks, or the current role and output protocol.\n");
    for (index, rule) in rules.into_iter().enumerate() {
        if index != 0 {
            advice.push('\n');
        }
        let mode = string(rule, "mode")?;
        let name = json!({"id": string(rule, "id")?, "name": string(rule, "name")?});
        advice.push_str(&format!(
            "Strategy {slot} {mode} {name}:\n{}\n",
            string(rule, "instructions")?
        ));
    }
    Ok(advice)
}

/// Build the historical direct context without a configurable classic plan.
pub fn build(
    state: &Value,
    task_text: &str,
    worktree: &Path,
    tools: &Path,
    env_file: &Path,
    feedback: Option<&str>,
) -> Result<Value, String> {
    build_with_module_plan(
        state, task_text, worktree, tools, env_file, feedback, None, None,
    )
}

/// Build a direct solo context with an optional validated classic module plan.
///
/// The plan changes advisory strategy text and the optional context budget.
/// The caller binds the scheduler in the immutable method identity.
pub fn build_with_module_plan(
    state: &Value,
    task_text: &str,
    worktree: &Path,
    tools: &Path,
    env_file: &Path,
    feedback: Option<&str>,
    module_plan: Option<&Value>,
    execution_limits: Option<&Value>,
) -> Result<Value, String> {
    let problem = &state["problem"];
    let native_team = state["researchDelegation"]["mode"] == "team"
        && state["agentTeam"]["transport"] == "native-agent-control";
    if !matches!(
        problem["kind"].as_str(),
        Some("example" | "lean-task" | "lean-eval")
    ) || (state.get("cooperation").is_some() && !(state["planApproval"] == true && native_team))
        || (state.get("researchSkill").is_some()
            && !native_team
            && (!native_solo_skill(state) || tools.extension().is_none_or(|e| e != "native")))
        || !env_file.to_string_lossy().ends_with(".json")
    {
        return Err("math_native_context_scope".into());
    }
    if module_plan.is_some() && (native_team || state.get("cooperation").is_some()) {
        return Err("math_native_context_scope".into());
    }
    let (essential_context, module_rules) = match module_plan {
        None => (false, &[][..]),
        Some(plan) => (
            match plan["context"].as_str() {
                Some("essential") => true,
                Some("full") => false,
                _ => return Err("math_module_invalid_plan".into()),
            },
            array(plan, "custom")?.as_slice(),
        ),
    };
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
        let relative = project_relative.join(path);
        edit_paths.push(relative.clone());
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
    let command = tool_command(tools)?;
    let check_files = proof_files
        .iter()
        .map(|f| format!("--file {}", quote(f)))
        .collect::<Vec<_>>()
        .join(" ");
    let mut instructions = if state["agentSessionPlan"]["harness"] == "cli" {
        let skill = tools
            .parent()
            .ok_or("math_path_invalid")?
            .join("theoremos-research/SKILL.md");
        let skill = if native_solo_skill(state) {
            format!(" Read the pinned research Skill in {}.", skill.display())
        } else {
            String::new()
        };
        format!(
            "Prove the frozen original Lean targets in this worktree. Edit only {} and worktree-root RESEARCH.md. Preserve the frozen statements, declarations, imports, and library files. Do not use sorry, admit, native_decide, unsafe, or new axioms.{}\n\nRun `lake env lean FILE.lean` in {} for an advisory check of each proof file. If the file imports local modules, build the needed modules first with Lake. Save your changes and research notes before the command exits. The host then freezes the saved sources and checks the proof independently.",
            json!(edit_paths),
            skill,
            quote(text(&project)?)
        )
    } else {
        instructions(HashMap::from([
            ("worktree", text(worktree)?.to_owned()),
            ("workspace", quote(text(worktree)?)),
            ("project", quote(text(&project)?)),
            ("index", quote(text(&worktree.join("DECLARATIONS.jsonl"))?)),
            (
                "editable",
                edit_paths
                    .iter()
                    .map(|file| text(&worktree.join(file)).map(str::to_owned))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(", "),
            ),
            ("command", command.clone()),
            ("proof-files", check_files.clone()),
            ("environment", text(env_file)?.to_owned()),
            (
                "writing-advice",
                strategy_advice(module_rules, "M1", WRITING_ADVICE)?,
            ),
            (
                "diagnostic-advice",
                strategy_advice(module_rules, "M3", DIAGNOSTIC_ADVICE)?,
            ),
            (
                "checkpoint-advice",
                strategy_advice(module_rules, "M4", CHECKPOINT_ADVICE)?,
            ),
        ]))?
    };
    if state["compactSoloResearch"] == true {
        return compact::build(compact::Input {
            state,
            task_text,
            tools,
            feedback,
            edit_paths: &edit_paths,
            command: &command,
            project: &quote(text(&project)?),
            check_files: &check_files,
            execution_limits,
            help: instructions,
        });
    }
    if native_solo_skill(state) {
        instructions.push_str("\n\nUse the research Skill's methods for this single-researcher session. The collaboration instructions in the Skill apply only to team runs. The host instructions above provide the available Lean commands and delivery format.");
    }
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
        sections.push((
            "continuation",
            "sources",
            continuation_instruction(tools, digest)?,
        ));
    }
    if let Some(digest) = state["knowledgeDigest"].as_str() {
        sections.push((
            "knowledge-catalog",
            "sources",
            knowledge_instruction(tools, digest)?,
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
    let mut manifest = json!({"schema":"theorem-os.task-context.v1","evidence":"recorded-not-replayed","maxBytes":max_bytes,"usedBytes":0,"mandatoryBytes":0,"maxOptionalBytes":if essential_context { 0 } else { 65536 },"optionalBytes":0,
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
