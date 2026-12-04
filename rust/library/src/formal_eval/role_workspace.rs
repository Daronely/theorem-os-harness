//! Persist the exact input, instructions, schema and correction record visible to one reviewer.
use super::{Result, frozen, review_state::read_frozen, text};
use crate::{catalog::hash, io};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path};
use theoremos_lean::configuration::canonical_json;

pub fn prepare(workspace: &Path, input: &str, instructions: &str, schema: &str) -> Result<()> {
    io::canonical(workspace)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(workspace)
        .map_err(|e| e.to_string())?;
    for (name, contents) in files(input, instructions, schema) {
        frozen(&workspace.join(name), contents)?;
    }
    Ok(())
}
fn files<'a>(
    input: &'a str,
    instructions: &'a str,
    schema: &'a str,
) -> [(&'static str, &'a str); 3] {
    [
        ("INPUT.json", input),
        ("ROLE.md", instructions),
        ("OUTPUT.schema.json", schema),
    ]
}
pub fn check(
    workspace: &Path,
    input: &str,
    instructions: &str,
    schema: &str,
    limit: usize,
) -> Result<()> {
    for (name, contents) in files(input, instructions, schema) {
        if read_frozen(&workspace.join(name), limit)? != contents {
            return Err("formalization_review_protocol_changed".into());
        }
    }
    Ok(())
}

pub fn feedback(directory: &Path, attempt: &Value, turn: &Value) -> Result<Value> {
    let id = text(&attempt["id"]);
    let turn_id = text(&turn["turnId"]);
    let trigger = text(&turn["trigger"]);
    if !crate::terms::re!(r"^[a-f0-9-]{36}$").is_match(id)
        || turn_id.is_empty()
        || !matches!(
            trigger,
            "active-turn-validation" | "completed-turn-validation"
        )
    {
        return Err("formalization_review_turn_changed".into());
    }
    let uuid = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let relative = format!("output-feedback/{id}/{}.json", uuid.trim());
    let file = directory.join(&relative);
    io::canonical(&file)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(file.parent().unwrap())
        .map_err(|e| e.to_string())?;
    let contents = canonical_json(
        &json!({"schema":"theorem-os.formalization-output-feedback.v1","attemptId":id,"caseId":attempt["caseId"],"role":attempt["role"],
        "inputDigest":attempt["inputDigest"],"turnId":turn_id,"trigger":trigger,"error":turn["error"],"message":turn["message"],"outputText":turn["outputText"],
        "outputSha256":turn["outputText"].as_str().map(hash)}),
    );
    frozen(&file, &contents)?;
    Ok(json!({"file":relative,"sha256":hash(&contents)}))
}
