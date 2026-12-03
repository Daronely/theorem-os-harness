//! Validate exported kernel terms and bind a structured review to its quoted source fragments.
use super::{Result, compilation, text};
use crate::{catalog::hash, knowledge::archive::arr};
use serde_json::{Value, json};
use std::collections::HashSet;
use theoremos_lean::configuration::canonical_json;

fn names_unique(items: &Value) -> bool {
    arr(items)
        .iter()
        .map(|v| text(&v["name"]))
        .collect::<HashSet<_>>()
        .len()
        == arr(items).len()
}
pub(super) fn refinement(kind: &str, v: &Value) -> bool {
    match kind {
        "expression" => expression(v),
        "semantic" => v.to_string().len() <= 4_000_000 && names_unique(&v["localMeaningClosure"]),
        "meaning" => {
            v.get("value").is_some() == v.get("rawValue").is_some()
                && !(matches!(v["kind"].as_str(), Some("theorem" | "axiom"))
                    && v.get("value").is_some())
        }
        "structures" => {
            names_unique(&v["entries"])
                && arr(&v["entries"])
                    .iter()
                    .all(|s| names_unique(&s["fields"]))
        }
        "field-type" => v
            .as_str()
            .is_some_and(|s| s.len() <= 8000 && !s.contains('⋯') && !crate::trim(s).is_empty()),
        "structured-review" => {
            v["verdict"] == "approved"
                && crate::formal_eval::structured::output::evidence(v).is_ok()
        }
        _ => false,
    }
}
fn expression(root: &Value) -> bool {
    let mut stack = vec![("expr", root)];
    while let Some((kind, v)) = stack.pop() {
        if kind == "name" && v.is_null() {
            continue;
        }
        match kind {
            "natural" => {
                if !v.as_str().is_some_and(|s| {
                    s == "0"
                        || !s.starts_with('0')
                            && !s.is_empty()
                            && s.bytes().all(|c| c.is_ascii_digit())
                }) {
                    return false;
                }
                continue;
            }
            "text" => {
                if !v.is_string() {
                    return false;
                }
                continue;
            }
            "bool" => {
                if !v.is_boolean() {
                    return false;
                }
                continue;
            }
            "binder" => {
                if !matches!(
                    v.as_str(),
                    Some("explicit" | "implicit" | "strictImplicit" | "instanceImplicit")
                ) {
                    return false;
                }
                continue;
            }
            "levels" => {
                let Some(levels) = v.as_array() else {
                    return false;
                };
                stack.extend(levels.iter().map(|l| ("level", l)));
                continue;
            }
            _ => (),
        }
        let Some(items) = v.as_array() else {
            return false;
        };
        let Some((tag, children)) = items.split_first() else {
            return false;
        };
        let fields: &[&str] = match (kind, tag.as_str().unwrap_or_default()) {
            ("name", "str") => &["name", "text"],
            ("name", "num") => &["name", "natural"],
            ("level", "zero") => &[],
            ("level", "succ") => &["level"],
            ("level", "max" | "imax") => &["level", "level"],
            ("level", "param") => &["natural"],
            ("expr", "bvar" | "nat") => &["natural"],
            ("expr", "string") => &["text"],
            ("expr", "sort") => &["level"],
            ("expr", "const") => &["name", "levels"],
            ("expr", "app") => &["expr", "expr"],
            ("expr", "lam" | "forall") => &["binder", "expr", "expr"],
            ("expr", "let") => &["bool", "expr", "expr", "expr"],
            ("expr", "projection") => &["name", "natural", "expr"],
            _ => return false,
        };
        if fields.len() != children.len() {
            return false;
        }
        stack.extend(fields.iter().copied().zip(children));
    }
    true
}
pub(crate) fn candidate_text(header: &str, candidate: &str, snapshot: &Value) -> String {
    let mut fields = Vec::<String>::new();
    for t in arr(&snapshot["targets"]) {
        let c = &t["context"];
        fields.push(text(&c["type"]).into());
        for constant in arr(&c["constants"]) {
            fields.extend(["name", "type", "definition"].map(|k| text(&constant[k]).into()));
        }
        for s in arr(&c["structures"]["entries"]) {
            fields.push(text(&s["name"]).into());
            for f in arr(&s["fields"]) {
                fields.extend(["name", "type"].map(|k| text(&f[k]).into()))
            }
        }
        for b in arr(&c["bindings"]["binders"]) {
            fields.push(text(&b["type"]).into())
        }
        if let Some(semantic) = c.get("semantic") {
            fields.push(text(&semantic["rawType"]).into());
            fields.push(semantic["kernelType"].to_string());
            for item in arr(&semantic["localMeaningClosure"]) {
                fields.extend(["name", "rawType", "rawValue"].map(|k| text(&item[k]).into()));
                fields.push(item["type"].to_string());
                fields.push(item.get("value").map(Value::to_string).unwrap_or_default());
            }
        }
    }
    format!("{header}\n{candidate}\n{}", fields.join("\n"))
}
pub fn review_input(e: &Value, role: Option<(&Value, &Value)>) -> Result<Value> {
    let request = &e["request"];
    let env = compilation::environment(request)?;
    let case_id = format!("case_{}", text(&e["inputDigest"]));
    let observation = json!({
        "schema":"theorem-os.formalization-review-observation.v2","caseId":case_id,"inputDigest":e["inputDigest"],"sourceSha256":e["snapshot"]["sourceSha256"],
        "environment":{"sourceToolchain":env["toolchain"],"sourceMathlibRevision":env["mathlibRevision"],"environment":request["environment"],
            "toolchain":env["toolchain"],"mathlibRevision":env["mathlibRevision"],"environmentDigest":request["environmentDigest"],"compatibility":"matched",
            "revisionBasis":if env["mathlibRevision"].is_null() {"no-mathlib"} else {"supplied-provenance"}},
        "status":"elaborated","snapshot":e["snapshot"],"snapshotDigest":e["snapshotDigest"],"diagnostics":""
    });
    let mut input = json!({"schema":"theorem-os.formalization-review-input.v2","role":"recheck","caseId":case_id,"baseInputDigest":e["inputDigest"],"original":request["statement"],"header":"","candidate":e["candidate"]["source"],"observation":observation,"translation":e["translation"]});
    if let Some((plan, id)) = role {
        input["planDigest"] = plan.clone();
        input["reviewerId"] = id.clone()
    }
    if let Some(policy) = request.get("fidelityPolicy") {
        input["fidelityPolicy"] = policy.clone();
    }
    Ok(input)
}
pub(super) fn review(e: &Value, review: &Value, role: Option<(&Value, &Value)>) -> Result<String> {
    let request = &e["request"];
    let input = review_input(e, role)?;
    let digest = hash(&canonical_json(&input));
    if review["schema"] != "theorem-os.formalization-semantic-review.v2"
        || review["caseId"] != input["caseId"]
        || review["inputDigest"] != digest
    {
        return Err("formalization_review_output_identity_mismatch".into());
    }
    let source = candidate_text("", text(&e["candidate"]["source"]), &e["snapshot"]);
    for c in arr(&review["correspondences"]) {
        if !text(&request["statement"]).contains(text(&c["originalFragment"]))
            || !source.contains(text(&c["candidateFragment"]))
        {
            return Err("formalization_review_fragment_not_found".into());
        }
    }
    super::fidelity::check(e, review)?;
    Ok(digest)
}
