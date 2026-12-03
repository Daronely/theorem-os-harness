//! Bind conditional helper checks to the assignment and dependency versions recorded at dispatch.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};

fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical_json(v)))
}
fn without(v: &Value, fields: &[&str]) -> Value {
    let mut result = v.clone();
    if let Some(o) = result.as_object_mut() {
        for k in fields {
            o.shift_remove(*k);
        }
    }
    result
}
pub fn task_version(task: &Value) -> String {
    digest(&without(
        task,
        &[
            "status",
            "ownerId",
            "preferredOwnerId",
            "statementReview",
            "informalStatement",
            "informalProof",
            "citations",
            "consumerGoalIds",
        ],
    ))
}
fn references(inputs: &Value) -> &[Value] {
    inputs.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn contains(inputs: &[Value], task_id: &Value, version: &Value) -> bool {
    inputs
        .iter()
        .any(|r| r["taskId"] == *task_id && r["taskDigest"] == *version)
}
fn unique_subset(subset: &Value, inputs: &[Value]) -> bool {
    let Some(refs) = subset.as_array() else {
        return false;
    };
    let mut ids = HashSet::new();
    refs.iter().all(|r| {
        r["taskId"].as_str().is_some_and(|id| ids.insert(id))
            && contains(inputs, &r["taskId"], &r["taskDigest"])
    })
}
pub fn connection(task: &Value, assignment: &Value) -> bool {
    let check = &assignment["connectionCheck"];
    let consumer = &check["consumer"];
    let deps = &assignment["dependencies"];
    let linked = references(&check["inputs"]);
    if check["schema"] != "theorem-os.consumer-connection.v1"
        || matches!(task["kind"].as_str(), Some("research" | "sketch"))
        || task["conditional"] == false
        || consumer["taskId"] != task["id"]
        || assignment["taskId"] != task["id"]
        || assignment["taskDigest"] != consumer["taskDigest"]
        || consumer["taskDigest"] != task_version(task)
        || check["seedCommit"] != assignment["seedCommit"]
        || check.get("routeId") != assignment.get("routeId")
        || ["workerId", "assignmentId"]
            .iter()
            .any(|k| check.get(k).is_some() && check.get(k) != assignment.get(k))
        || ["environmentDigest", "problemReceiptDigest"]
            .iter()
            .any(|k| check[k].as_str().is_none_or(str::is_empty))
        || linked.is_empty()
        || !unique_subset(&check["inputs"], references(deps))
    {
        return false;
    }
    if let Some(assumed) = check.get("assumedInputs")
        && (["workerId", "assignmentId"]
            .iter()
            .any(|k| check.get(k) != assignment.get(k))
            || !unique_subset(assumed, linked))
    {
        return false;
    }
    check["dependenciesDigest"] == digest(&Value::Array(references(deps).to_vec()))
        && check["basisDigest"] == digest(&without(check, &["basisDigest"]))
}
pub fn authorize(
    task: &Value,
    assignment: &Value,
    conditions: &[Value],
    environment: &str,
    problem: &str,
) -> Result<(), String> {
    const INVALID: &str = "math_task_condition_version_invalid";
    let check = &assignment["connectionCheck"];
    let connected = !check.is_null();
    if connected
        && (!connection(task, assignment)
            || check["environmentDigest"] != environment
            || check["problemReceiptDigest"] != problem)
    {
        return Err(INVALID.into());
    }
    for t in conditions {
        let version = Value::String(task_version(t));
        if (task["conditional"] != true && !connected)
            || t["kind"] != "lemma"
            || t["declaration"] == "definition"
            || t["type"]
                .as_str()
                .is_none_or(|s| s.trim_matches(whitespace).is_empty())
            || !contains(references(&assignment["dependencies"]), &t["id"], &version)
            || (connected
                && !contains(
                    references(check.get("assumedInputs").unwrap_or(&check["inputs"])),
                    &t["id"],
                    &version,
                ))
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

static DECLARATION_TYPE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    // Match JavaScript whitespace, including BOM and excluding NEL.
    let space = r"[\t\n\x0B\x0C\r \u{00A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}]";
    regex::Regex::new(&format!(
        r"^(?:@\[[^\]]*\]{space}*)*(?:(?:private|protected|noncomputable|nonrec|unsafe|partial|public|meta){space}+)*(?:theorem|lemma|def|abbrev|example)(?:{space}|$)"
    )).unwrap()
});

pub fn type_contract_error(task: &Value) -> Option<String> {
    let raw = task["type"].as_str().filter(|_| task["kind"] == "lemma")?;
    let masked = theoremos_lean::declarations::masked(raw);
    DECLARATION_TYPE.is_match(masked.trim_start_matches(whitespace)).then(|| {
        let id = task["id"].as_str().unwrap_or_default();
        format!("Task {id}: helper type starts with a Lean declaration command. Supply a closed type term, for example `∀ (n : Nat), n = n`, instead of `theorem name (n : Nat) : n = n`. Keep the declaration name in theoremName and explicitly quantify every parameter and instance in type. Revise the task contract; the host has not changed its statement or inferred missing binders.")
    })
}
