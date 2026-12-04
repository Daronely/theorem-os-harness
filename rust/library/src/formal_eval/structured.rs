//! Decide when a blind review needs a second independent reading, then compare their findings.
pub mod observation;
pub mod output;
use super::{Result, text};
use crate::{knowledge::archive::arr, terms::re};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const ASPECTS: [&str; 6] = [
    "domains",
    "assumptions",
    "conclusions",
    "definitions",
    "quantifierScope",
    "instanceCoherence",
];

pub fn replay(value: &Value) -> Result<Value> {
    super::schema("evalStructuredReplay", value)
}
pub fn recheck_reasons(input: &Value, review: &Value) -> Vec<String> {
    let mut reasons = BTreeSet::new();
    match text(&review["verdict"]) {
        "unknown" => {
            reasons.insert("unresolved-review");
        }
        "changes_requested" => {
            reasons.insert("proposed-rejection");
        }
        _ => (),
    }
    for correspondence in arr(&review["correspondences"]) {
        if !arr(&correspondence["sourceReadings"]).is_empty() {
            reasons.insert("source-ambiguity");
        }
        if correspondence["relation"] == "equivalent" {
            reasons.insert("equivalence-conversion");
        }
    }
    for (aspect, reason) in [
        ("quantifierScope", "quantifier-scope"),
        ("instanceCoherence", "instance-coherence"),
    ] {
        if review["checks"][aspect] != "faithful" {
            reasons.insert(reason);
        }
    }
    for target in arr(&input["observation"]["snapshot"]["targets"]) {
        let context = &target["context"];
        if !arr(&context["omitted"]).is_empty() {
            reasons.insert("incomplete-definition-export");
        }
        let mut carriers = BTreeSet::new();
        for binder in arr(&context["bindings"]["binders"]) {
            if re!(r"∀|(?-u:\b)Exists(?-u:\b)").is_match(text(&binder["type"])) {
                reasons.insert("nested-quantifiers");
            }
            if binder["kind"] == "instanceImplicit" {
                let deps: BTreeSet<_> = arr(&binder["dependencies"]).iter().map(text).collect();
                if !carriers.is_disjoint(&deps) {
                    reasons.insert("multiple-structures-on-carrier");
                }
                carriers.extend(deps);
            }
        }
    }
    reasons.into_iter().map(str::to_owned).collect()
}
pub fn agreement(reviews: &[Value]) -> Result<Value> {
    let first = reviews.first().ok_or("formalization_review_panel_empty")?;
    let differences: Vec<_> = ASPECTS
        .into_iter()
        .filter(|a| {
            reviews
                .iter()
                .any(|v| v["checks"][*a] != first["checks"][*a])
        })
        .collect();
    let shared: Vec<_> = ASPECTS
        .into_iter()
        .filter(|a| reviews.iter().all(|v| v["checks"][*a] == "mismatch"))
        .collect();
    let verdict = text(&first["verdict"]);
    let agree = reviews.iter().all(|v| v["verdict"] == verdict)
        && (verdict != "changes_requested" || !shared.is_empty());
    Ok(
        json!({"verdict":if agree {verdict}else{"unknown"},"resolution":if !agree{"review-disagreement"}else if verdict=="changes_requested"{"shared-mismatch-aspect"}else{"independent-agreement"},"aspectDisagreements":differences,"sharedMismatches":shared}),
    )
}
