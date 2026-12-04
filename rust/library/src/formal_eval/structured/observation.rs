use super::super::{Result, digest, schema, text};
use crate::catalog::hash;
use serde_json::{Value, json};
use std::collections::HashSet;
use theoremos_lean::formalization_source::erase;

const INVALID: &str = "math_statement_elaboration_invalid";
pub fn validate(
    input: &Value,
    environment: &Value,
    value: &Value,
    protocol: Option<&str>,
) -> Result<()> {
    let observation = schema("evalObservation", value)?;
    if observation["caseId"] != input["caseId"]
        || observation["inputDigest"] != digest(input)
        || observation["environment"] != *environment
    {
        return Err("formalization_review_observation_identity_mismatch".into());
    }
    let invalid = "formalization_review_observation_invalid";
    let snapshot = &observation["snapshot"];
    if observation["status"] == "unavailable" {
        if !snapshot.is_null()
            || !observation["snapshotDigest"].is_null()
            || crate::trim(text(&observation["diagnostics"])).is_empty()
        {
            return Err(invalid.into());
        }
        return Ok(());
    }
    let header = text(&input["header"]);
    let source = format!(
        "{header}{}{}",
        if !header.is_empty() && !header.ends_with('\n') {
            "\n"
        } else {
            ""
        },
        text(&input["candidate"])
    );
    let targets = snapshot["targets"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or(invalid)?;
    if environment["compatibility"] != "matched"
        || snapshot["schema"] != "theorem-os.formalization-snapshot.v1"
        || snapshot["environment"] != environment["environment"]
        || snapshot["environmentDigest"] != environment["environmentDigest"]
        || snapshot["source"] != erase(&source)?
        || snapshot["sourceSha256"] != hash(text(&snapshot["source"]))
        || observation["sourceSha256"] != snapshot["sourceSha256"]
        || observation["snapshotDigest"] != digest(snapshot)
    {
        return Err(invalid.into());
    }
    let mut names = HashSet::new();
    let mut reports = Vec::new();
    for t in targets {
        let id = t.get("name").map(Value::to_string);
        if !names.insert(id)
            || !crate::terms::re!(r"^[0-9a-f]{64}$").is_match(text(&t["declarationHash"]))
        {
            return Err(invalid.into());
        }
        let mut report = json!({"context":t["context"]});
        if let Some(id) = t.get("name") {
            report["id"] = id.clone();
        }
        reports.push(report);
    }
    if json!(reports).to_string().len() > 4_000_000 {
        return Err(INVALID.into());
    }
    for t in targets {
        crate::formalization::context::validate(&t["context"], protocol == Some("kernel-v3"))?;
    }
    for (key, required, error) in [
        (
            "bindings",
            true,
            "formalization_review_observation_missing_bindings",
        ),
        (
            "semantic",
            protocol.is_some(),
            "formalization_review_observation_missing_semantic_context",
        ),
        (
            "structures",
            matches!(protocol, Some("kernel-v2" | "kernel-v3")),
            "formalization_review_observation_missing_structure_context",
        ),
    ] {
        if required && targets.iter().any(|t| t["context"].get(key).is_none()) {
            return Err(error.into());
        }
    }
    Ok(())
}
