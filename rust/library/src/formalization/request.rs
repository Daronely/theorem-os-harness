//! Read the same frozen request used by the author, inspector and evidence verifier.
use super::{Result, compilation, reference, text};
use crate::{
    catalog::hash,
    io,
    knowledge::{archive::arr, schema::parse_root},
    lean_task,
};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

fn distinct(rows: &Value, key: &str) -> bool {
    arr(rows)
        .iter()
        .map(|r| text(&r[key]))
        .collect::<HashSet<_>>()
        .len()
        == arr(rows).len()
}
pub(super) fn workflow(r: &Value) -> Result<()> {
    let v3 = r["schema"] == "theorem-os.formalization-request.v3";
    let planned = r.get("workflow").is_some();
    let semantic = r.get("contextProtocol").is_some();
    let direct = r["reviewMode"] == "direct";
    if r["statementOnly"] == true && !direct {
        return Err("formalization_statement_only_requires_direct".into());
    }
    if let Some(lib) = r.get("library")
        && (!v3
            || r["environment"] != "mathlib"
            || lib["environmentDigest"] != r["environmentDigest"]
            || !distinct(&lib["modules"], "file"))
    {
        return Err("formalization_library_configuration_invalid".into());
    }
    if direct
        && (!v3
            || [
                "workflow",
                "fidelityPolicy",
                "retrieval",
                "exemplars",
                "falsification",
            ]
            .iter()
            .any(|k| r.get(*k).is_some()))
    {
        return Err("formalization_direct_review_configuration_invalid".into());
    }
    if r.get("fidelityPolicy").is_some() && !(v3 && planned) {
        return Err("formalization_fidelity_requires_planned_v3".into());
    }
    if let Some(config) = r.get("retrieval") {
        if !(v3 && planned && r["environment"] == "mathlib") {
            return Err("formalization_retrieval_requires_planned_mathlib_v3".into());
        }
        let env = compilation::environment(r)?;
        if config["environmentDigest"] != r["environmentDigest"]
            || config["toolchain"] != env["toolchain"]
            || config["mathlibRevision"] != env["mathlibRevision"]
        {
            return Err("formalization_retrieval_environment_mismatch".into());
        }
    }
    if r.get("exemplars").is_some() && !(v3 && planned) {
        return Err("formalization_exemplars_require_planned_v3".into());
    }
    if r.get("compatibility").is_some() && !(v3 && semantic) {
        return Err("formalization_compatibility_requires_semantic_v3".into());
    }
    if r.get("falsification").is_some()
        && !(v3 && planned && semantic && r["environment"] == "mathlib")
    {
        return Err("formalization_falsification_requires_semantic_mathlib_v3".into());
    }
    if !v3 && semantic {
        return Err("formalization_request_context_protocol_version_mismatch".into());
    }
    if !v3 && (r["schema"] == "theorem-os.formalization-request.v2") != planned {
        return Err("formalization_request_workflow_version_mismatch".into());
    }
    if let Some(w) = r.get("workflow") {
        if !distinct(&w["reviewers"], "id") {
            return Err("formalization_reviewer_id_duplicate".into());
        }
        reference::configuration(w)?;
    }
    Ok(())
}
pub fn parse(v: &Value) -> Result<Value> {
    let r = parse_root("formalizationRequest", v).ok_or("formalization_request_invalid")?;
    workflow(&r)?;
    if r["statementSha256"] != hash(text(&r["statement"]))
        || r["environmentDigest"].as_str() != lean_task::environment_digest(text(&r["environment"]))
    {
        return Err("formalization_request_identity_changed".into());
    }
    Ok(r)
}
pub fn read(directory: &Path) -> Result<Value> {
    let file = io::resolve(&directory.join("request.json"))?;
    let raw = io::text(&file, 2_000_000)?;
    parse(&serde_json::from_str(&raw).map_err(|e| e.to_string())?)
}

pub fn review_config(v: &Value) -> Result<Value> {
    parse_root("formalizationReviewConfig", v)
        .ok_or_else(|| "formalization_review_configuration_invalid".into())
}
pub fn exemplar_corpus(v: &Value) -> Result<Value> {
    parse_root("formalizationCorpus", v)
        .filter(|c| distinct(&c["items"], "id"))
        .ok_or_else(|| "formalization_exemplar_corpus_invalid".into())
}
