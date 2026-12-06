//! The default CLI context sends only what the solver needs to start. Explicit Skill
//! sessions and pinned historical runs still use the original direct context.
use super::*;

pub(super) struct Input<'a> {
    pub state: &'a Value,
    pub task_text: &'a str,
    pub tools: &'a Path,
    pub feedback: Option<&'a str>,
    pub edit_paths: &'a [std::path::PathBuf],
    pub command: &'a str,
    pub project: &'a str,
    pub check_files: &'a str,
    pub execution_limits: Option<&'a Value>,
    pub help: String,
}

pub(super) fn build(input: Input<'_>) -> Result<Value, String> {
    let Input {
        state,
        task_text,
        tools,
        feedback,
        edit_paths,
        command,
        project,
        check_files,
        execution_limits,
        help,
    } = input;
    let problem = &state["problem"];
    let contract = &problem["contract"];
    let library = if problem["leanTaskEnvironment"] == "standard" {
        "The project uses the Lean standard library. Tactics such as simp and omega are available. Mathlib tactics such as ring and nlinarith are unavailable."
    } else {
        "Pinned Mathlib imports are allowed in Mathlib projects without cycles."
    };
    let instructions = format!(
        "Prove the frozen original Lean targets.\n\
         Read the Lean sources in the worktree. Edit only {} and worktree-root RESEARCH.md. For a proof-only task, put helper facts inside the original proof using have or let. Preserve original declarations, imports and frozen definitions. No sorry, admit, native_decide, unsafe, new axioms or external solutions.\n\
         {library}\n\
         Check early from any directory and use Lean's errors to revise:\n\
         {command} check-lean --workspace {project} {check_files} --timeout-seconds 0 --brief\n\
         For temporary `example` proofs, create `.scratch/tmp/Probe.lean` inside the Lean project. Include its imports and use the same command with `--file .scratch/tmp/Probe.lean`. Keep probes out of the submission files.\n\
         Save progress in RESEARCH.md before the final check. A clean check of all targets hands off to independent Lean verification. Tool help and scratch paths: .scratch/theoremos-help.md.\n\
         For exec_command, set login=false and omit justification and sandbox_permissions.",
        json!(edit_paths),
    );
    let candidate = &state["candidate"];
    let same_thread = candidate["status"] == "completed"
        && state["threadId"].is_string()
        && state["threadId"] == candidate["provenance"]["threadId"];
    let mut sections = if same_thread {
        vec![(
            "same-thread-skill-research",
            "continuation",
            "Continue from the Lean sources and RESEARCH.md.".into(),
        )]
    } else {
        let mut task = task_text.trim().to_owned();
        let statement = string(contract, "informalStatement")?.trim();
        if !statement.is_empty() && statement != task {
            task.push_str("\n\n");
            task.push_str(statement);
        }
        if let Some(assumptions) = contract["assumptions"]
            .as_array()
            .filter(|items| !items.is_empty())
        {
            task.push_str(&format!("\n\nAssumptions: {}", json!(assumptions)));
        }
        let targets = array(problem, "targets")?
            .iter()
            .map(|target| string(target, "theoremName"))
            .collect::<Result<Vec<_>, _>>()?;
        vec![
            ("original-problem", "problem", task),
            (
                "original-targets",
                "problem",
                format!(
                    "Lean targets: {}.\n\n{}",
                    targets.join(", "),
                    string(contract, "formalStatement")?.trim()
                ),
            ),
        ]
    };
    if let Some(limits) = execution_limits {
        sections.push((
            "execution-limits",
            "feedback",
            format!("Execution limits (milliseconds):\n{limits}"),
        ));
    }
    if let Some(feedback) = feedback.filter(|f| !f.is_empty()) {
        sections.push(("host-feedback", "feedback", feedback.to_owned()));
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
    let message = sections
        .iter()
        .map(|(_, _, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let included = sections.iter().map(|(id, kind, text)| {
        json!({"id": id, "kind": kind, "required": true, "bytes": text.len()})
    }).collect::<Vec<_>>();
    let max_bytes = 512 * 1024;
    let bytes = instructions.len() + message.len();
    if bytes > max_bytes {
        return Err(format!(
            "math_context_mandatory_overflow:{bytes}>{max_bytes}"
        ));
    }
    let manifest = json!({
        "schema": "theorem-os.task-context.v1", "evidence": "recorded-not-replayed",
        "maxBytes": max_bytes, "usedBytes": bytes, "mandatoryBytes": bytes,
        "maxOptionalBytes": 64 * 1024, "optionalBytes": 0,
        "contentDigest": hash(&json!({"instructions": instructions, "message": message}).to_string()),
        "requiredTaskIds": [], "included": included, "omitted": [],
    });
    let references = tools
        .parent()
        .ok_or("math_path_invalid")?
        .join("theoremos-research/SKILL.md");
    let help = format!(
        "# TheoremOS research tools\n\n{}\n\nOptional research references: {}\n",
        help.trim(),
        json!(references)
    );
    Ok(
        json!({"instructions": instructions, "message": message, "manifest": manifest, "help": help}),
    )
}
