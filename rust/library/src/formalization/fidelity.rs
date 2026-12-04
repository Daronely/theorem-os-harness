//! Bind a reviewer's account of the source to every observed Lean binder and target.
use super::{Result, text};
use crate::knowledge::archive::arr;
use serde_json::Value;
use std::collections::HashSet;
use theoremos_lean::formalization_source;

fn same_names(a: &[Value], field: &str, b: &[Value]) -> bool {
    let names = a.iter().map(|v| text(&v[field])).collect::<HashSet<_>>();
    let observed = b.iter().map(|v| text(&v["name"])).collect::<HashSet<_>>();
    names.len() == a.len() && observed.len() == b.len() && names == observed
}
pub(super) fn check(e: &Value, review: &Value) -> Result<()> {
    let fidelity = review.get("fidelity");
    if e["request"].get("fidelityPolicy").is_none() {
        return if fidelity.is_some() {
            Err("formalization_workflow_evidence_invalid".into())
        } else {
            Ok(())
        };
    }
    let fidelity = fidelity.ok_or("formalization_workflow_evidence_invalid")?;
    validate(
        &e["snapshot"],
        text(&e["request"]["statement"]),
        true,
        fidelity,
    )
}
pub(crate) fn validate(
    snapshot: &Value,
    original: &str,
    approved: bool,
    fidelity: &Value,
) -> Result<()> {
    let contract = &fidelity["sourceContract"];
    if approved && contract.is_null() {
        return Err("formalization_fidelity_source_contract_required".into());
    }
    let targets = arr(&snapshot["targets"]);
    let described = arr(&fidelity["targets"]);
    if snapshot.is_null() {
        return if approved || !described.is_empty() || !contract.is_null() {
            Err("formalization_fidelity_snapshot_unavailable".into())
        } else {
            Ok(())
        };
    }
    if targets.is_empty()
        || !same_names(described, "targetName", targets)
        || !same_names(
            targets,
            "name",
            arr(&formalization_source::targets(text(&snapshot["source"]))?),
        )
    {
        return Err("formalization_fidelity_target_coverage_invalid".into());
    }
    for item in described {
        let name = &item["targetName"];
        let bindings = &targets.iter().find(|t| t["name"] == *name).unwrap()["context"]["bindings"];
        if bindings.is_null()
            || item["conclusionDependencies"] != bindings["conclusionDependencies"]
            || !arr(&item["binderIds"])
                .iter()
                .eq(arr(&bindings["binders"]).iter().map(|b| &b["id"]))
        {
            return Err(format!(
                "formalization_fidelity_binding_evidence_invalid:{}",
                text(name)
            ));
        }
    }
    if !contract.is_null() {
        let source = text(&contract["source"]);
        if !formalization_source::has_erased(source)? {
            return Err("formalization_fidelity_source_contract_not_erased".into());
        }
        let source_names = formalization_source::targets(source)?;
        let pairs = arr(&contract["pairs"]);
        if !same_names(pairs, "candidateTarget", targets)
            || !same_names(pairs, "referenceTarget", arr(&source_names))
        {
            return Err("formalization_fidelity_source_contract_mapping_invalid".into());
        }
    }
    for item in described {
        let name = &item["targetName"];
        if !original.contains(text(&item["originalFragment"])) {
            return Err(format!(
                "formalization_fidelity_original_fragment_not_found:{}",
                text(name)
            ));
        }
    }
    Ok(())
}
