//! Bind a correspondence receipt to the original statements, frozen toolchain and Lean stdout.
mod compare;
pub use compare::compare;
mod files;
mod report;
use super::{Result, array, compilation, text};
use crate::{catalog::hash, knowledge::schema::parse_root, terms::re};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use theoremos_lean::{
    configuration::canonical_json,
    formalization_source::{MAX_BYTES, erase, targets},
};

const INVALID: &str = "formalization_reference_evidence_invalid";
const WORKFLOW: &str = "formalization_workflow_evidence_invalid";

fn input_valid(input: &Value) -> Result<()> {
    let pairs = array(&input["pairs"])?;
    if !matches!(
        input["environment"].as_str(),
        Some("standard" | "mathlib" | "mathlib-4.8")
    ) || input
        .get("purpose")
        .is_some_and(|p| !matches!(p.as_str(), Some("task-fidelity-v1" | "task-fidelity-v2")))
        || !(1..=16).contains(&pairs.len())
        || ["candidateSource", "referenceSource"].iter().any(|&key| {
            input[key]
                .as_str()
                .is_none_or(|s| s.is_empty() || s.len() > MAX_BYTES)
        })
    {
        return Err("reference_input_invalid".into());
    }
    for key in ["candidateTarget", "referenceTarget"] {
        let mut seen = HashSet::new();
        for pair in pairs {
            let name = text(&pair[key]);
            if pair.as_object().is_none_or(|p| p.len() != 2)
                || name.encode_utf16().count() > 1000
                || !re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$")
                    .is_match(name)
                || !seen.insert(name)
            {
                return Err("reference_input_invalid".into());
            }
        }
    }
    Ok(())
}

/// The caller supplies a parsed input. The returned array preserves the writer's file order.
pub fn source_files(input: &Value, version: u8, digest: &str) -> Result<Vec<(String, String)>> {
    input_valid(input)?;
    compilation::environment(
        &json!({"environment":input["environment"],"environmentDigest":digest}),
    )?;
    files::build(input, version, digest)
}
pub fn validate(input: &Value, value: &Value, environment: Option<&str>) -> Result<()> {
    let receipt = parse_root("referenceReceipt", value).ok_or(INVALID)?;
    validate_parsed(input, &receipt, environment)
}
fn validate_parsed(input: &Value, r: &Value, environment: Option<&str>) -> Result<()> {
    input_valid(input)?;
    let ver = text(&r["schema"])
        .strip_prefix("theoremos.formalization-reference.v")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|v| (1..=7).contains(v))
        .ok_or(INVALID)?;
    let v2 = input["purpose"] == "task-fidelity-v2";
    if (ver <= 3 && input.get("libraryPack").is_some())
        || (v2 && ver < 5)
        || (!v2
            && (input.get("purpose").is_some() || input["environment"] == "mathlib-4.8")
            && ver != 4)
    {
        return Err("formalization_reference_legacy_environment_unsupported".into());
    }
    let digest = text(&r["environmentDigest"]);
    if (!v2 && ver >= 5)
        || r["inputDigest"] != hash(&canonical_json(input))
        || r["libraryPack"] != input["libraryPack"]
        || r["candidateSourceSha256"] != hash(text(&input["candidateSource"]))
        || r["referenceSourceSha256"] != hash(text(&input["referenceSource"]))
        || r["environment"] != input["environment"]
        || environment.is_some_and(|e| e != digest)
        || compilation::environment(r).is_err()
    {
        return Err(INVALID.into());
    }
    let pairs = array(&r["pairs"])?;
    let names:Vec<_>=pairs.iter().map(|p| json!({"candidateTarget":p["candidateTarget"],"referenceTarget":p["referenceTarget"]})).collect();
    let established = r["status"] == "established";
    if json!(names) != input["pairs"]
        || established
            != pairs.iter().all(|p| {
                p["candidateToReference"]["status"] == "established"
                    && p["referenceToCandidate"]["status"] == "established"
            })
    {
        return Err(INVALID.into());
    }
    let files = match files::build(input, ver, digest) {
        Ok(f) => f,
        Err(e) => {
            if (ver >= 2
                && (e == "reference_target_mapping_incomplete"
                    || r["check"] != "unsupported"
                    || text(&r["reason"]).is_empty()))
                || established
                || !array(&r["files"])?.is_empty()
                || r.get("evidence").is_some()
            {
                return Err(INVALID.into());
            }
            return Ok(());
        }
    };
    let recorded = array(&r["files"])?;
    if files.len() != recorded.len()
        || files.iter().zip(recorded).any(|((file, source), r)| {
            r["file"] != *file || r["text"] != *source || r["sha256"] != hash(source)
        })
    {
        return Err(INVALID.into());
    }
    if r.get("evidence").is_none() {
        if established
            || (ver >= 2 && (r["check"] != "unavailable" || text(&r["reason"]).is_empty()))
        {
            return Err(INVALID.into());
        }
        return Ok(());
    }
    if ver >= 2 && r["check"] != "completed" {
        return Err(INVALID.into());
    }
    report::check(input, r, &files, ver)
}

fn attach_library(input: &mut Value, request: &Value, receipt: &Value) -> Result<()> {
    let mut imported = files::imports(text(&input["candidateSource"]), false)?;
    imported.extend(files::imports(text(&input["referenceSource"]), false)?);
    let Some(pack) = receipt.get("libraryPack") else {
        if request.get("library").is_some() && !imported.is_empty() {
            return Err("formalization_library_pack_missing".into());
        }
        return Ok(());
    };
    let config = request
        .get("library")
        .ok_or("formalization_library_not_configured")?;
    let frozen: HashMap<_, _> = array(&config["modules"])?
        .iter()
        .map(|m| (text(&m["file"]), text(&m["digest"])))
        .collect();
    let mut modules = HashSet::new();
    for m in array(&pack["modules"])? {
        let f = text(&m["file"]);
        if frozen.get(f).copied() != Some(hash(text(&m["source"])).as_str()) {
            return Err("formalization_library_source_changed".into());
        }
        modules.insert(f);
    }
    if imported.iter().any(|f| !modules.contains(f.as_str())) {
        return Err("formalization_library_source_changed".into());
    }
    input["libraryPack"] = pack.clone();
    Ok(())
}

pub(super) fn configuration(w: &Value) -> Result<()> {
    if let Some(reference) = w.get("reference") {
        let source = text(&reference["source"]);
        let target_list = targets(source)?;
        let names: HashSet<_> = array(&target_list)?
            .iter()
            .map(|p| text(&p["name"]))
            .collect();
        let pairs = array(&reference["pairs"])?;
        if reference["sourceSha256"] != hash(source)
            || names.len() != pairs.len()
            || ["candidateTarget", "referenceTarget"].iter().any(|&key| {
                pairs
                    .iter()
                    .map(|p| text(&p[key]))
                    .collect::<HashSet<_>>()
                    .len()
                    != pairs.len()
            })
            || pairs
                .iter()
                .any(|p| !names.contains(text(&p["referenceTarget"])))
        {
            return Err("formalization_reference_configuration_invalid".into());
        }
    }
    Ok(())
}
pub(super) fn check(e: &Value) -> Result<()> {
    let r = &e["request"];
    let w = &r["workflow"];
    let observed = &e["workflow"];
    if observed.is_null() {
        return Ok(());
    }
    let verify = |mut input: Value, receipt: &Value| -> Result<()> {
        attach_library(&mut input, r, receipt)?;
        validate_parsed(&input, receipt, r["environmentDigest"].as_str())?;
        if receipt["status"] != "established" {
            return Err(WORKFLOW.into());
        }
        Ok(())
    };
    match (w.get("reference"), observed.get("reference")) {
        (Some(config), Some(receipt)) => verify(
            json!({
                "candidateSource": e["candidate"]["source"],"referenceSource":config["source"],
                "environment":r["environment"],"pairs":config["pairs"]
            }),
            receipt,
        )?,
        (None, None) => (),
        _ => return Err(WORKFLOW.into()),
    }
    for review in array(&observed["reviews"])? {
        match (r.get("fidelityPolicy"), review.get("correspondence")) {
            (Some(_), Some(receipt)) => {
                let f = &review["review"]["fidelity"];
                let contract = &f["sourceContract"];
                if contract.is_null() {
                    return Err(WORKFLOW.into());
                }
                verify(
                    json!({
                        "candidateSource":erase(text(&e["snapshot"]["source"]))?,
                        "referenceSource":contract["source"],"environment":e["snapshot"]["environment"],"pairs":contract["pairs"],
                        "purpose": if f["policy"]=="task-preserving-v2" {"task-fidelity-v2"} else {"task-fidelity-v1"}
                    }),
                    receipt,
                )?;
            }
            (None, None) => (),
            _ => return Err(WORKFLOW.into()),
        }
    }
    Ok(())
}
