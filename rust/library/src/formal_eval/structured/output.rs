//! Bind every verdict to its fragment-level evidence and to the frozen reviewer input.
use super::{ASPECTS, Result, arr, text};
use crate::{
    formal_eval::{digest, schema},
    formalization::{candidate_text, validate_fidelity},
};
use serde_json::Value;
use std::collections::HashSet;

pub(crate) fn evidence(review: &Value) -> Result<()> {
    let items = arr(&review["correspondences"]);
    let mut issues = Vec::new();
    for aspect in ASPECTS {
        let mut checks = items.iter().filter(|i| i["aspect"] == aspect).peekable();
        let expected = if checks.peek().is_none() {
            ""
        } else {
            checks
                .map(|c| match text(&c["relation"]) {
                    "mismatch" => 2,
                    "unresolved" => 1,
                    _ => 0,
                })
                .max()
                .map(|i| ["faithful", "uncertain", "mismatch"][i])
                .unwrap()
        };
        if review["checks"][aspect] != expected {
            issues.push(format!(
                "(root): Each check needs consistent fragment-level evidence: {aspect}"
            ));
        }
    }
    for (index, item) in items.iter().enumerate() {
        let mut issue = |message: &str| issues.push(format!("correspondences.{index}: {message}"));
        let relation = text(&item["relation"]);
        let readings = arr(&item["sourceReadings"]);
        if relation == "equivalent"
            && ["forwardArgument", "reverseArgument"]
                .iter()
                .any(|&k| crate::trim(text(&item[k])).is_empty())
        {
            issue("An equivalent reformulation requires both conversion arguments.");
        }
        if readings.len() == 1 {
            issue(
                "Use no alternative readings for an unambiguous source, or at least two supported readings for an ambiguity.",
            );
        }
        if readings
            .iter()
            .map(|r| crate::trim(text(&r["mathematics"])))
            .collect::<HashSet<_>>()
            .len()
            != readings.len()
        {
            issue("Alternative source readings must be distinct.");
        }
        if relation == "mismatch" {
            if item["mismatchEvidence"].is_null() {
                issue(
                    "A mismatch requires the complete source claim, candidate claim and a separation argument.",
                );
            }
            if readings.iter().any(|r| r["relation"] != "mismatch") {
                issue(
                    "A mismatch must hold for every supported source reading; otherwise this correspondence is unresolved.",
                );
            }
        } else if !item["mismatchEvidence"].is_null() {
            issue("Only a mismatch may carry mismatch evidence.");
        }
        if matches!(relation, "direct" | "equivalent")
            && readings.iter().any(|r| r["relation"] != "faithful")
        {
            issue(
                "Faithfulness must hold for every supported source reading; otherwise this correspondence is unresolved.",
            );
        }
    }
    let mut checks = ASPECTS.iter().map(|a| text(&review["checks"][a]));
    let valid = match text(&review["verdict"]) {
        "approved" => checks.all(|v| v == "faithful"),
        "changes_requested" => checks.any(|v| v == "mismatch"),
        "unknown" => checks.any(|v| v == "uncertain"),
        _ => false,
    };
    if !valid {
        issues.push("(root): Verdict must follow the evidenced checks.".into());
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("\n"))
    }
}

pub fn review(input: &Value, value: &Value) -> Result<Value> {
    let fidelity = input.get("fidelityPolicy").is_some();
    let review = schema(
        if fidelity {
            "evalFidelityOutput"
        } else {
            "evalReviewedOutput"
        },
        value,
    )?;
    evidence(&review)?;
    if review["caseId"] != input["caseId"] || review["inputDigest"] != digest(input) {
        return Err("formalization_review_output_identity_mismatch".into());
    }
    let snapshot = &input["observation"]["snapshot"];
    let source = candidate_text(text(&input["header"]), text(&input["candidate"]), snapshot);
    let original = text(&input["original"]);
    let mut errors = Vec::new();
    for (index, item) in arr(&review["correspondences"]).iter().enumerate() {
        let aspect = text(&item["aspect"]);
        if !original.contains(text(&item["originalFragment"])) {
            errors.push(format!("correspondences[{index}].originalFragment ({aspect}): not a contiguous verbatim substring of INPUT.json.original"));
        }
        if !source.contains(text(&item["candidateFragment"])) {
            errors.push(format!("correspondences[{index}].candidateFragment ({aspect}): not a contiguous verbatim substring of the header, candidate or observed type/definition/binder types"));
        }
    }
    if !errors.is_empty() {
        return Err(format!(
            "formalization_review_fragment_not_found:\n{}",
            errors.join("\n")
        ));
    }
    if fidelity {
        validate_fidelity(
            snapshot,
            original,
            review["verdict"] == "approved",
            &review["fidelity"],
        )?;
    }
    Ok(review)
}
pub fn translation(observation: &Value, value: &Value) -> Result<Value> {
    let value = schema("evalTranslation", value)?;
    fn names(v: &Value) -> Vec<&str> {
        let mut result = arr(v).iter().map(|t| text(&t["name"])).collect::<Vec<_>>();
        result.sort_unstable();
        result
    }
    if value["snapshotDigest"] != observation["snapshotDigest"]
        || names(&value["targets"]) != names(&observation["snapshot"]["targets"])
    {
        return Err("formalization_review_translation_identity_mismatch".into());
    }
    Ok(value)
}
