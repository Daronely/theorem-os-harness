use super::{INVALID, Result, array, files::QUERY, text};
use crate::{catalog::hash, knowledge::schema::parse_root};
use serde_json::{Value, json};
use std::collections::HashMap;
use theoremos_lean::configuration::FILES;

fn trace(step: &Value, version: u8) -> Result<()> {
    let schema = match version {
        2 => "referenceTransformation2",
        3 => "referenceTransformation3",
        5 | 6 => "referenceTransformation6",
        _ => "referenceTransformation4",
    };
    let s = parse_root(schema, step).ok_or(INVALID)?;
    let rule = text(&s["ruleId"]);
    let (kind, condition) = match rule {
        "finite-family-reindex" => ("forall-suffix", Some("finite-index-universe")),
        "cardinality-prime-product" => ("forall-suffix", Some("prime-product-nonzero")),
        "finite-cardinality-value" => ("forall-suffix", Some("cardinality-nonzero")),
        "finite-proper-condition" => ("forall-suffix", None),
        "group-center-product" | "boolean-false" => ("forall-conclusion", None),
        _ => ("forall-conclusion", Some("group-instance")),
    };
    let conditions = array(&s["sideConditions"])?;
    if s["position"]["kind"] != kind
        || match condition {
            None => !conditions.is_empty(),
            Some(expected) => {
                conditions.is_empty()
                    || (version >= 4 && conditions.len() != 1)
                    || conditions.iter().any(|c| c["kind"] != expected)
            }
        }
    {
        return Err(INVALID.into());
    }
    let before = &s["before"];
    let after = &s["after"];
    let ctx = array(&before["context"])?;
    if before["context"] != after["context"]
        || s["position"]["binderCount"].as_f64() != Some(ctx.len() as f64)
        || ctx
            .iter()
            .enumerate()
            .any(|(i, c)| c["index"].as_f64() != Some(i as f64))
        || if rule == "finite-family-reindex" {
            array(&after["universes"])?
                .iter()
                .any(|u| !array(&before["universes"]).unwrap().contains(u))
        } else {
            before["universes"] != after["universes"]
        }
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn pairs(input: &Value, receipt: &Value, report: &Value, version: u8) -> Result<()> {
    let expected = array(&receipt["pairs"])?;
    let pairs = array(&report["pairs"])?;
    if report["schema"] != format!("theoremos.reference-report.v{version}")
        || pairs.len() != expected.len()
    {
        return Err(INVALID.into());
    }
    for (i, (pair, result)) in pairs.iter().zip(expected).enumerate() {
        if [
            "candidateTarget",
            "referenceTarget",
            "candidateToReference",
            "referenceToCandidate",
        ]
        .iter()
        .any(|&k| pair[k] != result[k])
        {
            return Err(INVALID.into());
        }
        let forward = &pair["candidateToReference"];
        let back = &pair["referenceToCandidate"];
        let established = forward["status"] == "established";
        let identity = pair["definitionallyEqual"] == true;
        let represented = version >= 2 && pair["representationCorrespondence"] == true;
        if version >= 2 {
            let steps = array(&pair["transformations"])?;
            if pair["representationCorrespondence"].as_bool() != Some(!steps.is_empty())
                || (represented && !established)
            {
                return Err(INVALID.into());
            }
            if version == 7
                && (!pair["definitionallyEqual"].is_boolean()
                    || pair["binderPermutation"] != false
                    || represented
                    || forward["status"] != back["status"]
                    || (established
                        && (!identity
                            || forward["reason"]
                                != "definitional-identity-with-opposite-assumption"
                            || back["reason"] != forward["reason"])))
            {
                return Err(INVALID.into());
            }
            for step in steps {
                trace(step, version)?;
            }
        }
        let namespace = if version == 7 {
            "TheoremOSDefinitionalIdentity"
        } else {
            "TheoremOSCorrespondence"
        };
        let identity_allowed = input.get("purpose").is_some() && identity;
        if established
            && ((!identity_allowed
                && (pair["candidateBaseline"] != false || pair["referenceBaseline"] != false))
                || (!identity && pair["binderPermutation"] != true && !represented)
                || forward["proofDeclaration"] != format!("{namespace}.candidateToReference{i}")
                || back["proofDeclaration"] != format!("{namespace}.referenceToCandidate{i}"))
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

fn process(record: &Value, e: &Value, schema: &str) -> bool {
    record["schema"] == schema
        && record["authority"] == "advisory-lean-process"
        && record["exitCode"].as_f64() == Some(0.)
        && record["timedOut"] == false
        && record["aborted"] == false
        && ["sourceDigest", "environmentDigest", "toolIdentity"]
            .iter()
            .all(|&k| record[k] == e[k])
}
fn digest(s: &Value) -> bool {
    s.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
pub(super) fn check(
    input: &Value,
    receipt: &Value,
    files: &[(String, String)],
    version: u8,
) -> Result<()> {
    let e = &receipt["evidence"];
    let l = &e["latest"];
    if !process(l, e, "theoremos.lean-diagnostics-latest.v1") {
        return Err(INVALID.into());
    }
    let mut sources: HashMap<_, _> = files
        .iter()
        .filter(|(f, _)| f.ends_with(".lean"))
        .map(|(f, s)| (f.as_str(), hash(s)))
        .collect();
    let mut pairs_for_digest = Vec::new();
    for item in array(&l["sourceFiles"])? {
        let f = text(&item["file"]);
        if item.as_object().is_none_or(|o| o.len() != 2)
            || sources.remove(f).as_deref() != item["digest"].as_str()
            || !digest(&item["digest"])
        {
            return Err(INVALID.into());
        }
        pairs_for_digest.push(json!([f, item["digest"]]));
    }
    let cfg = array(&l["configuration"])?;
    if !sources.is_empty() || cfg.len() != FILES.len() {
        return Err(INVALID.into());
    }
    let mut config_for_digest = Vec::new();
    for (item, &file) in cfg.iter().zip(FILES) {
        let expected = files
            .iter()
            .find(|(f, s)| f == file && !s.is_empty())
            .map(|(_, s)| hash(s));
        if item["file"] != file
            || item.get("digest").is_none()
            || if file == ".lake/package-overrides.json" && input["environment"] != "standard" {
                !digest(&item["digest"])
            } else {
                item["digest"] != json!(expected)
            }
        {
            return Err(INVALID.into());
        }
        config_for_digest.push(text(&item["digest"]));
    }
    let raw = text(&e["reportText"]);
    if e["sourceDigest"] != hash(&json!([config_for_digest, pairs_for_digest]).to_string())
        || e["reportSha256"] != hash(raw)
    {
        return Err(INVALID.into());
    }
    let report: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
    pairs(input, receipt, &report, version)?;
    let artifacts = array(&e["artifacts"])?;
    let refs = array(&l["diagnosticArtifacts"])?;
    let mut by_digest: HashMap<_, _> = refs.iter().map(|r| (text(&r["digest"]), r)).collect();
    if refs.len() != artifacts.len() || by_digest.len() != refs.len() {
        return Err(INVALID.into());
    }
    let marker = format!("THEOREMOS_REFERENCE_REPORT:{raw}");
    let mut found = false;
    for record in artifacts {
        let digest = text(&record["digest"]);
        let raw = text(&record["text"]);
        let reference = by_digest.remove(digest).ok_or(INVALID)?;
        let a: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
        if hash(raw) != digest
            || reference["captureComplete"] != true
            || reference["path"] != format!(".lake/diagnostic-artifacts/{digest}.json")
            || reference["sourceDigest"] != e["sourceDigest"]
            || reference["environmentDigest"] != e["environmentDigest"]
            || !process(&a, e, "theoremos.lean-diagnostics.v1")
            || a["sourceCurrent"] != true
            || a["captureComplete"] != true
            || a["sourceFiles"] != l["sourceFiles"]
            || ["stdout", "stderr"].iter().any(|&k| {
                a[k].as_str()
                    .is_none_or(|s| a[format!("{k}Sha256")] != hash(s))
            })
        {
            return Err(INVALID.into());
        }
        if a["file"] == QUERY
            && text(&a["stdout"])
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .any(|m| {
                    matches!(m["severity"].as_str(), Some("info" | "information"))
                        && m["fileName"] == QUERY
                        && m["data"] == marker
                })
        {
            found = true;
        }
    }
    if !found {
        return Err(INVALID.into());
    }
    Ok(())
}
