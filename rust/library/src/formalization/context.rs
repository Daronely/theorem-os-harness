//! Authenticate the exported context of each original target.
use super::{Result, text};
use crate::knowledge::{archive::arr, schema::parse_root};
use serde_json::Map;
use serde_json::Value;
use std::collections::HashSet;

const INVALID: &str = "math_statement_elaboration_invalid";
fn bounded(value: &Value, min: usize, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| s.len() >= min && s.len() <= max)
}
fn name(value: &Value, min: usize) -> bool {
    value
        .as_str()
        .is_some_and(|s| (min..=1000).contains(&s.encode_utf16().count()))
}
fn dependencies(value: &Value, count: usize) -> bool {
    let mut last = None;
    value.as_array().is_some_and(|deps| {
        deps.len() <= count
            && deps.iter().all(|v| {
                let Some(id) = v.as_str().and_then(|s| s.strip_prefix('b')) else {
                    return false;
                };
                let Ok(index) = id.parse::<usize>() else {
                    return false;
                };
                let valid =
                    index < count && last.is_none_or(|n| index > n) && index.to_string() == id;
                last = Some(index);
                valid
            })
    })
}
pub(crate) fn validate(c: &Value, bounded_library: bool) -> Result<()> {
    let constants = c["constants"]
        .as_array()
        .filter(|a| a.len() <= 256)
        .ok_or(INVALID)?;
    if !bounded(&c["type"], 1, 24000)
        || crate::trim(text(&c["type"])).is_empty()
        || c.to_string().len() > if bounded_library { 4_000_000 } else { 256000 }
        || c["omitted"]
            .as_array()
            .is_none_or(|a| a.len() > 257 || a.iter().any(|v| !name(v, 0)))
        || constants.iter().any(|v| {
            !name(&v["name"], 0)
                || !name(&v["module"], 0)
                || !bounded(&v["type"], 0, 8000)
                || v.get("definition").is_some_and(|d| !bounded(d, 0, 12000))
        })
    {
        return Err(INVALID.into());
    }
    if let Some(r) = c.get("references")
        && (r["statement"].as_array().is_none_or(|a| {
            a.len() > 256
                || a.iter()
                    .any(|v| !name(&v["file"], 1) || !name(&v["name"], 1))
        }) || r["proof"].as_array().is_none_or(|a| !a.is_empty())
            || r.to_string().len() > 8000)
    {
        return Err(INVALID.into());
    }
    if let Some(bindings) = c.get("bindings") {
        let binders = bindings["binders"]
            .as_array()
            .filter(|b| b.len() <= 256)
            .ok_or(INVALID)?;
        if !bounded(&bindings["conclusion"], 1, 24000)
            || crate::trim(text(&bindings["conclusion"])).is_empty()
            || !dependencies(&bindings["conclusionDependencies"], binders.len())
        {
            return Err(INVALID.into());
        }
        for (i, b) in binders.iter().enumerate() {
            if b["id"] != format!("b{i}")
                || !name(&b["name"], 1)
                || !bounded(&b["type"], 1, 24000)
                || crate::trim(text(&b["type"])).is_empty()
                || !matches!(
                    b["kind"].as_str(),
                    Some("explicit" | "implicit" | "strictImplicit" | "instanceImplicit")
                )
                || !dependencies(&b["dependencies"], i)
            {
                return Err(INVALID.into());
            }
        }
    }
    if let Some(sem) = c.get("semantic")
        && ((!bounded_library && sem.to_string().len() > 240000)
            || parse_root("evalKernel", sem).is_none())
    {
        return Err(INVALID.into());
    }
    if let Some(entries) = c.get("structures") {
        let parsed = parse_root("evalStructures", entries).ok_or(INVALID)?;
        if parsed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| !constants.iter().any(|item| item["name"] == v["name"]))
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

fn project(context: &Value) -> Value {
    Value::Object(
        [
            "type",
            "constants",
            "omitted",
            "references",
            "bindings",
            "semantic",
            "structures",
        ]
        .into_iter()
        .filter_map(|key| Some((key.to_string(), context.get(key)?.clone())))
        .collect(),
    )
}
pub(super) fn with_entries<T: Send>(
    raw: &str,
    ids: &[String],
    bounded_library: bool,
    consume: impl FnOnce(Map<String, Value>) -> Result<T> + Send,
) -> Result<T> {
    if raw.len() > 4_000_000 {
        return Err(INVALID.into());
    }
    super::archive_json::read(raw, |reports| {
        let reports = reports
            .as_array()
            .filter(|items| items.len() == ids.len())
            .ok_or(INVALID)?;
        let mut expected = ids.iter().map(String::as_str).collect::<HashSet<_>>();
        let mut entries = Map::with_capacity(reports.len());
        for report in reports {
            let id = report["id"]
                .as_str()
                .filter(|id| expected.remove(id))
                .ok_or(INVALID)?;
            validate(&report["context"], bounded_library)?;
            entries.insert(id.to_owned(), project(&report["context"]));
        }
        consume(entries)
    })
}
/// Serialize on the parser's stack rather than converting a deep kernel term recursively through N-API.
pub fn parse_entries(raw: &str, ids: &[String], bounded_library: bool) -> Result<String> {
    with_entries(raw, ids, bounded_library, |entries| {
        serde_json::to_string(&entries.into_iter().collect::<Vec<_>>()).map_err(|e| e.to_string())
    })
}
pub(super) fn check(e: &Value, exports: &Value) -> Result<()> {
    let targets = arr(&e["snapshot"]["targets"]);
    let structures_required = matches!(
        e["request"]["contextProtocol"].as_str(),
        Some("kernel-v2" | "kernel-v3")
    );
    if structures_required
        && targets
            .iter()
            .any(|t| t["context"].get("structures").is_none())
    {
        return Err("formalization_context_missing_structures".into());
    }
    let reports = exports
        .as_array()
        .filter(|rs| rs.len() == targets.len())
        .ok_or("math_statement_elaboration_invalid")?;
    let mut seen = HashSet::new();
    for r in reports {
        let id = r["id"]
            .as_str()
            .ok_or("math_statement_elaboration_invalid")?;
        let t = targets
            .iter()
            .find(|t| t["name"] == id)
            .ok_or("math_statement_elaboration_invalid")?;
        if !seen.insert(id) {
            return Err("math_statement_elaboration_invalid".into());
        }
        let raw = &r["context"];
        let bounded = e["request"]["contextProtocol"] == "kernel-v3";
        if !raw.is_object() || raw.to_string().len() > if bounded { 4_000_000 } else { 256000 } {
            return Err(INVALID.into());
        }
        let context = project(raw);
        if structures_required && context.get("structures").is_none() {
            return Err("formalization_context_missing_structures".into());
        }
        if t["context"] != context
            || validate(&context, bounded).is_err()
            || (!bounded && !arr(&context["omitted"]).is_empty())
            || (e["request"]["schema"] == "theorem-os.formalization-request.v3"
                && context.get("bindings").is_none())
            || (e["request"].get("contextProtocol").is_some() && context.get("semantic").is_none())
        {
            return Err("formalization_compilation_evidence_invalid".into());
        }
    }
    Ok(())
}
