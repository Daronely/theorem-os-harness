//! Review checkpoints shared by direct and structured runs. Sessions own cumulative turn usage.
use super::{Result, digest, schema, text};
use crate::{catalog::hash, io};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
const CHANGED: &str = "formalization_review_receipt_changed";

pub fn read_frozen(file: &Path, limit: usize) -> Result<String> {
    io::canonical(file)?;
    if file
        .symlink_metadata()
        .map_err(|e| e.to_string())?
        .permissions()
        .mode()
        & 0o222
        != 0
    {
        return Err("formalization_review_evidence_not_frozen".into());
    }
    io::text(file, limit)
}

pub fn recover(
    version: u8,
    value: &Value,
    request_digest: &str,
    cases: &[String],
) -> Result<Value> {
    let kind = if version == 1 {
        "evalReviewState1"
    } else {
        "evalReviewState2"
    };
    let mut state = schema(kind, value)?;
    let invalid = if version == 1 {
        "formalization_review_state_changed"
    } else {
        "formalization_review_request_changed"
    };
    if state["requestDigest"] != request_digest {
        return Err(invalid.into());
    }
    let known: HashSet<_> = cases.iter().map(String::as_str).collect();
    for attempt in state["attempts"].as_array_mut().unwrap() {
        if version == 1 && !known.contains(text(&attempt["caseId"])) {
            return Err(invalid.into());
        }
        if matches!(attempt["status"].as_str(), Some("opening" | "running")) {
            attempt["status"] = json!("interrupted");
        }
    }
    if version == 2 {
        unique_threads(&state["attempts"])?;
    }
    Ok(state)
}
pub fn unique_threads(attempts: &Value) -> Result<()> {
    let mut threads = HashSet::new();
    if attempts.as_array().is_none_or(|a| {
        a.iter()
            .filter_map(|attempt| attempt["threadId"].as_str())
            .any(|id| !threads.insert(id))
    }) {
        return Err("formalization_review_thread_reused".into());
    }
    Ok(())
}
pub fn attach_thread(attempts: &Value, attempt_id: &str, thread: &str) -> Result<()> {
    if thread.is_empty()
        || attempts.as_array().is_none_or(|a| {
            a.iter()
                .any(|other| other["id"] != attempt_id && other["threadId"] == thread)
        })
    {
        return Err("formalization_review_thread_reused".into());
    }
    Ok(())
}
pub fn completed_attempt(directory: &Path, attempt: &Value) -> Result<()> {
    if let Some(turns) = attempt["turns"].as_array() {
        let mut ids = HashSet::new();
        if turns.is_empty()
            || turns.iter().any(|t| {
                !matches!(t["sessionStatus"].as_str(), Some("completed" | "submitted"))
                    || t["turnId"]
                        .as_str()
                        .is_none_or(|id| id.is_empty() || !ids.insert(id))
            })
            || turns.last().is_none_or(|t| {
                t["turnId"] != attempt["turnId"] || t["sessionStatus"] != attempt["sessionStatus"]
            })
        {
            return Err(CHANGED.into());
        }
    }
    for r in attempt["outputFeedback"].as_array().into_iter().flatten() {
        let path = text(&r["file"]);
        if !path.starts_with(&format!("output-feedback/{}/", text(&attempt["id"])))
            || r["sha256"] != hash(&read_frozen(&directory.join(path), 8_000_000)?)
        {
            return Err(CHANGED.into());
        }
    }
    Ok(())
}
pub fn receipt(version: u8, value: &Value) -> Result<Value> {
    schema(
        if version == 1 {
            "evalReviewReceipt1"
        } else {
            "evalReviewReceipt2"
        },
        value,
    )
}
pub fn legacy_output(input: &Value, output: &Value) -> Result<Value> {
    let output = schema("evalLegacyOutput", output)?;
    if output["caseId"] != input["caseId"] || output["inputDigest"] != digest(input) {
        return Err("formalization_review_output_identity_mismatch".into());
    }
    let mut checks = output["checks"].as_object().unwrap().values();
    if output["verdict"] == "approved" && !checks.all(|v| v == "faithful")
        || output["verdict"] == "changes_requested" && !checks.any(|v| v == "mismatch")
    {
        return Err(
            "Approval requires all faithful checks; rejection requires a concrete mismatch.".into(),
        );
    }
    Ok(output)
}

/// Persist the cumulative usage most recently reported for this role. A correction
/// turn shares its thread, so adding successive usage events would double-count it.
pub fn usage(previous: &Value, current_turn: Option<&str>, event: Option<Value>) -> Result<Value> {
    let mut attempt = previous.clone();
    let (key, value) = match event {
        Some(usage) if usage.is_object() => ("usage", usage),
        Some(_) => return Err("formalization_review_usage_invalid".into()),
        None => ("usageIncomplete", json!(true)),
    };
    attempt[key] = value.clone();
    if let Some(id) = current_turn {
        let turn = attempt["turns"]
            .as_array_mut()
            .and_then(|turns| turns.last_mut())
            .filter(|t| t["messageId"] == id)
            .ok_or("formalization_review_turn_changed")?;
        turn[key] = value;
    }
    Ok(attempt)
}

/// Re-open the exact payload, instructions and output stored by the completed structured role.
pub fn recover_role(
    directory: &Path,
    binding: &Value,
    payload: &Value,
    role_instructions: &str,
    output_schema: &Value,
) -> Result<Value> {
    let role = text(&binding["role"]);
    let id = text(&binding["caseId"]);
    if !matches!(role, "primary" | "backtranslate" | "recheck")
        || !crate::terms::re!(r"^case_[0-9a-f]{64}$").is_match(id)
    {
        return Err(CHANGED.into());
    }
    let file = directory
        .join("role-receipts")
        .join(format!("{id}-{role}.json"));
    let raw = read_frozen(&file, 8_000_000)?;
    let receipt = schema("evalRoleReceipt", &super::decoded(&raw)?)?;
    let attempt = &receipt["attempt"];
    let payload_digest = digest(payload);
    if receipt["requestDigest"] != binding["requestDigest"]
        || receipt["caseId"] != id
        || receipt["role"] != role
        || receipt["inputDigest"] != payload_digest
        || attempt["inputDigest"] != payload_digest
        || attempt["caseId"] != id
        || attempt["role"] != role
        || attempt["status"] != "completed"
        || text(&attempt["threadId"]).is_empty()
        || text(&attempt["turnId"]).is_empty()
        || !matches!(
            attempt["sessionStatus"].as_str(),
            Some("completed" | "submitted")
        )
    {
        return Err(CHANGED.into());
    }
    completed_attempt(directory, attempt)?;
    let workspace = directory.join(text(&attempt["workspace"]));
    let input_text = theoremos_lean::configuration::canonical_json(payload) + "\n";
    let output_schema_text = theoremos_lean::configuration::canonical_json(output_schema) + "\n";
    super::role_workspace::check(
        &workspace,
        &input_text,
        role_instructions,
        &output_schema_text,
        8_000_000,
    )?;
    let raw = read_frozen(&workspace.join("OUTPUT.json"), 8_000_000)?;
    if hash(&raw) != receipt["outputFileSha256"] {
        return Err(CHANGED.into());
    }
    // The role-specific parser may normalize its output before computing the signed digest.
    Ok(
        json!({"attempt":attempt,"output":super::decoded(&raw)?,"outputDigest":receipt["outputDigest"]}),
    )
}
