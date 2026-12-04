//! Interpret only the collector reports retained in the archive.
use super::super::archive::{COLLATOR, arr};
use crate::catalog::{digest, hash};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(super) const ARTIFACT: &str = "math_knowledge_enrichment_artifact_changed";
const V1: &str = "complete-proof-knowledge-collector-v1";

fn rendered(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let message = serde_json::from_str::<Value>(line).ok();
            message
                .as_ref()
                .and_then(|m| m["data"].as_str().or_else(|| m["message"].as_str()))
                .unwrap_or(line)
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn safe_integer(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|x| x.fract() == 0. && (0. ..=9_007_199_254_740_991.).contains(x))
}

/// A reference report can explicitly record why its closure could not be exported.
pub(super) fn references(
    stdout: &str,
    marker: &str,
    declared: &Value,
    version: &str,
) -> Result<Value, &'static str> {
    let current = version != V1;
    let modules = arr(&declared["modules"]);
    let files = modules
        .iter()
        .filter_map(|m| m["file"].as_str())
        .collect::<Vec<_>>();
    let options = if current {
        json!({"maxBytes":256000,"maxReferences":4096,"fuel":2000000,"expectedModules":modules,"expectedTheoremName":declared["name"]})
    } else {
        json!({})
    };
    // Archived stdout may already contain a rendered diagnostic in a JSON envelope.
    let limits = if current {
        (256000, 4096, 2000000)
    } else {
        (8000, 256, 200000)
    };
    parse_output(&rendered(stdout), marker, &files, &options, limits)
        .map_err(|failure| failure.reason)
}

#[derive(Debug)]
struct Failure {
    reason: &'static str,
    detail: Option<(&'static str, usize, usize)>,
}
impl From<&'static str> for Failure {
    fn from(reason: &'static str) -> Self {
        Self {
            reason,
            detail: None,
        }
    }
}
pub(super) fn limit(options: &Value, key: &str, default: usize) -> Result<usize, String> {
    match options.get(key).filter(|v| !v.is_null()) {
        Some(v) => safe_integer(v)
            .map(|n| n as usize)
            .filter(|&n| key != "maxBytes" || n > 0)
            .ok_or_else(|| "math_lean_reference_limits_invalid".into()),
        None => Ok(default),
    }
}

pub fn parse(stdout: &str, marker: &str, files: &[&str], options: &Value) -> Result<Value, String> {
    let limits = (
        limit(options, "maxBytes", 8000)?,
        limit(options, "maxReferences", 256)?,
        limit(options, "fuel", 200000)?,
    );
    Ok(match parse_output(stdout, marker, files, options, limits) {
        Ok(references) => json!({"status":"complete","references":references}),
        Err(Failure {
            reason,
            detail: None,
        }) => json!({"status":"unavailable","reason":reason}),
        Err(Failure {
            reason,
            detail: Some((phase, observed, limit)),
        }) => {
            json!({"status":"unavailable","reason":reason,"phase":phase,"observed":observed,"limit":limit})
        }
    })
}
fn parse_output(
    stdout: &str,
    marker: &str,
    files: &[&str],
    options: &Value,
    (max_bytes, max_refs, fuel): (usize, usize, usize),
) -> Result<Value, Failure> {
    let output = rendered(stdout);
    let mut lines = output
        .split('\n')
        .filter_map(|line| line.split_once(marker).map(|(_, text)| text));
    let text = lines.next().ok_or("missing-report")?;
    if lines.next().is_some() {
        return Err("ambiguous-report".into());
    }
    if text.len() > max_bytes {
        return Err(Failure {
            reason: "output-byte-limit",
            detail: Some(("report", text.len(), max_bytes)),
        });
    }
    let report: Value = serde_json::from_str(text).map_err(|_| "malformed-report")?;
    if report.is_null() {
        return Err("legacy-unknown".into());
    }
    let modules = arr(&options["expectedModules"]);
    let pairs = if report.is_object() {
        if report["schema"] != "theorem-os.lean-references.v2"
            || !report["theoremName"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 1000)
            || !report["moduleDigest"].as_str().is_some_and(digest)
            || !report["limits"].is_object()
        {
            return Err("malformed-report".into());
        }
        let limits = &report["limits"];
        let module_digest = hash(
            &json!(
                modules
                    .iter()
                    .map(|m| json!([m["module"], m["file"]]))
                    .collect::<Vec<_>>()
            )
            .to_string(),
        );
        if limits["maxBytes"].as_f64() != Some(max_bytes as f64)
            || limits["maxReferences"].as_f64() != Some(max_refs as f64)
            || limits["fuel"].as_f64() != Some(fuel as f64)
            || (options.get("expectedModules").is_some() && report["moduleDigest"] != module_digest)
            || (options.get("expectedTheoremName").is_some()
                && report["theoremName"] != options["expectedTheoremName"])
        {
            return Err("identity-mismatch".into());
        }
        match report["complete"].as_bool() {
            Some(true) => &report["references"],
            Some(false) => {
                let phase = report["phase"].as_str().ok_or("malformed-report")?;
                let limit = safe_integer(&report["limit"]).ok_or("malformed-report")?;
                let observed = safe_integer(&report["observed"]).ok_or("malformed-report")?;
                if report.get("references").is_some()
                    || !matches!(phase, "statement" | "proof" | "report")
                {
                    return Err("malformed-report".into());
                }
                let reason = match report["reason"].as_str() {
                    Some("traversal-budget-exhausted")
                        if phase != "report" && limit == fuel as f64 && observed > limit =>
                    {
                        "traversal-budget-exhausted"
                    }
                    Some("reference-count-limit")
                        if phase != "report" && limit == max_refs as f64 && observed > limit =>
                    {
                        "reference-count-limit"
                    }
                    Some("output-byte-limit")
                        if phase == "report" && limit == max_bytes as f64 && observed > limit =>
                    {
                        "output-byte-limit"
                    }
                    Some("proof-unavailable")
                        if phase == "proof" && limit == 0. && observed == 0. =>
                    {
                        "proof-unavailable"
                    }
                    _ => return Err("malformed-report".into()),
                };
                let phase = match phase {
                    "statement" => "statement",
                    "proof" => "proof",
                    _ => "report",
                };
                return Err(Failure {
                    reason,
                    detail: Some((phase, observed as usize, limit as usize)),
                });
            }
            None => return Err("malformed-report".into()),
        }
    } else if options.get("expectedModules").is_none()
        && options.get("expectedTheoremName").is_none()
    {
        &report
    } else {
        return Err("identity-mismatch".into());
    };
    let groups = pairs
        .as_array()
        .filter(|v| v.len() == 2 && v.iter().all(Value::is_array))
        .ok_or("malformed-report")?;
    let mut result = json!({});
    for (group, field) in groups.iter().zip(["statement", "proof"]) {
        if arr(group).len() > max_refs {
            return Err(Failure {
                reason: "reference-count-limit",
                detail: Some((field, arr(group).len(), max_refs)),
            });
        }
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for pair in arr(group) {
            let pair = pair
                .as_array()
                .filter(|p| p.len() == 2)
                .ok_or("invalid-reference")?;
            let name = pair[0]
                .as_str()
                .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 1000)
                .ok_or("invalid-reference")?;
            let file = pair[1]
                .as_str()
                .filter(|s| files.contains(s))
                .ok_or("invalid-reference")?;
            if seen.insert((name, file)) {
                entries.push((file, name))
            }
        }
        entries.sort_by(|(af, an), (bf, bn)| {
            COLLATOR
                .compare(af, bf)
                .then_with(|| COLLATOR.compare(an, bn))
        });
        result[field] = json!(
            entries
                .iter()
                .map(|(file, name)| json!({"name":name,"file":file}))
                .collect::<Vec<_>>()
        );
    }
    Ok(result)
}

pub(super) fn context(text: &str, item: &Value, version: &str) -> Result<Vec<Value>, &'static str> {
    if text.len() > 4_000_000 {
        return Err(ARTIFACT);
    }
    let reports: Value = serde_json::from_str(text).map_err(|_| ARTIFACT)?;
    let report = reports
        .as_array()
        .filter(|v| v.len() == 1)
        .and_then(|v| v.first())
        .filter(|r| r["id"] == item["id"])
        .ok_or(ARTIFACT)?;
    let context = report
        .get("context")
        .filter(|v| v.is_object())
        .ok_or(ARTIFACT)?;
    if version != V1 && context.get("unavailable").is_some() {
        if report.as_object().unwrap().len() != 2
            || context.as_object().unwrap().len() != 3
            || context["unavailable"] != "statement-type-export-bound"
            || context["limit"].as_f64() != Some(24000.)
            || !safe_integer(&context["bytes"]).is_some_and(|n| n > 24000.)
            || item.get("statementContext").is_some()
        {
            return Err(ARTIFACT);
        }
        return Ok(vec![json!("statement-context:statement-type-export-bound")]);
    }
    // The archived schema already validated the type, constants and omissions. Match
    // the reader's projection (unknown top-level keys do not become evidence).
    let mut projected = json!({});
    for field in [
        "type",
        "constants",
        "omitted",
        "references",
        "bindings",
        "semantic",
        "structures",
    ] {
        if let Some(value) = context.get(field) {
            projected[field] = value.clone()
        }
    }
    if Some(&projected) != item.get("statementContext")
        || context.to_string().len() > 256000
        || context["type"].as_str().is_none_or(|s| {
            s.trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
        })
    {
        return Err(ARTIFACT);
    }
    if let Some(refs) = context.get("references")
        && (refs.to_string().len() > 8000
            || !arr(&refs["proof"]).is_empty()
            || arr(&refs["statement"]).iter().any(|r| {
                ["name", "file"].iter().any(|k| {
                    r[k].as_str()
                        .is_none_or(|s| s.is_empty() || s.encode_utf16().count() > 1000)
                })
            }))
    {
        return Err(ARTIFACT);
    }
    Ok(arr(&context["omitted"]).to_vec())
}
