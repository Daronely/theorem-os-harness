//! Validate the independent review of an already compiled formalization.
use super::Result;
use serde_json::Value;

pub const ASPECTS: [&str; 6] = [
    "domains",
    "assumptions",
    "conclusions",
    "definitions",
    "quantifierScope",
    "instanceCoherence",
];
fn fields(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.encode_utf16().count() <= 32_000
            && !s
                .trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
    })
}

pub fn check_review<'a>(
    original: &str,
    source: &str,
    types: impl Iterator<Item = &'a str> + Clone,
    review: &Value,
) -> Result<()> {
    let invalid = || String::from("formalization_audit_review_invalid");
    if !fields(review, &["verdict", "summary", "checks", "issues"])
        || !text(&review["summary"])
        || !matches!(
            review["verdict"].as_str(),
            Some("approved" | "changes_requested" | "unknown")
        )
        || !fields(&review["checks"], &ASPECTS)
        || !ASPECTS.iter().all(|k| review["checks"][k].is_boolean())
    {
        return Err(invalid());
    }
    let issues = review["issues"]
        .as_array()
        .filter(|items| items.len() <= 256)
        .ok_or_else(invalid)?;
    if issues.iter().any(|issue| {
        !fields(
            issue,
            &["aspect", "originalFragment", "leanFragment", "explanation"],
        ) || !issue["aspect"]
            .as_str()
            .is_some_and(|v| ASPECTS.contains(&v))
            || !["originalFragment", "leanFragment", "explanation"]
                .iter()
                .all(|k| text(&issue[k]))
    }) {
        return Err(invalid());
    }
    if review["verdict"] == "approved"
        && (!issues.is_empty() || ASPECTS.iter().any(|k| review["checks"][k] != true))
    {
        return Err("formalization_audit_approval_invalid".into());
    }
    if review["verdict"] == "changes_requested" && issues.is_empty() {
        return Err("formalization_audit_changes_without_issue".into());
    }
    for issue in issues {
        if !original.contains(issue["originalFragment"].as_str().unwrap()) {
            return Err("formalization_audit_original_fragment_not_found".into());
        }
        let fragment = issue["leanFragment"].as_str().unwrap();
        if !source.contains(fragment) && !types.clone().any(|ty| ty.contains(fragment)) {
            return Err("formalization_audit_lean_fragment_not_found".into());
        }
    }
    Ok(())
}
