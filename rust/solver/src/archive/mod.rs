//! Validate legacy S1 JSON before authorizing a write. Shape and field order come
//! from the same generated schema as the TypeScript archive reader.
mod diagnostic;
pub use diagnostic::diagnostic;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

static SPEC: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schema.json")).unwrap());
static REGEX: LazyLock<HashMap<String, Regex>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for node in SPEC["nodes"].as_array().unwrap() {
        if node[0] == "string" {
            for check in node[1].as_array().unwrap() {
                if check[0] == "regex" {
                    let pattern = check[1].as_str().unwrap();
                    map.entry(pattern.to_string())
                        .or_insert_with(|| Regex::new(pattern).unwrap());
                }
            }
        }
    }
    map
});
static LEAN_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$").unwrap()
});

fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}
fn len(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

fn refined(rule: &str, v: &Value) -> Result<(), &'static str> {
    let n = |k: &str| v[k].as_f64().unwrap_or(0.);
    let ok = match rule {
        "turn-usage" => n("reportedTurns") <= n("startedTurns"),
        "request-usage" => {
            n("reportedRequests") <= n("startedRequests")
                && n("pendingRequests") <= n("startedRequests") - n("reportedRequests")
        }
        "candidate-count" => {
            n("candidateCount") == len(&v["candidates"]) as f64 + n("omittedCandidates")
        }
        "projection-reuse" => v.get("projectionReuse").is_none() || v["status"] == "elaborated",
        "no-nul" => !v.as_str().unwrap().contains('\0'),
        "research-identity" => {
            v["taskId"] == v["basis"]["taskId"] && v["taskDigest"] == v["basis"]["taskDigest"]
        }
        "next-check-origin" => {
            (v["origin"] == "definition-contract") == v.get("gapDeliveryId").is_none()
        }
        "lean-name" => LEAN_NAME.is_match(v.as_str().unwrap()),
        "expert-knowledge" => v
            .as_str()
            .is_some_and(|s| !trim(s).is_empty() && !s.contains('\0')),
        "unique-assets" => {
            let mut ids = HashSet::new();
            v.as_array()
                .unwrap()
                .iter()
                .all(|card| ids.insert(&card["assetId"]))
        }
        "expert-set" => {
            // Zod trims the card name before the outer refinement hashes it.
            let mut cards = v["cards"].clone();
            let array = cards.as_array_mut().unwrap();
            array.sort_by(|a, b| a["assetId"].as_str().cmp(&b["assetId"].as_str()));
            for card in array {
                card["name"] = trim(card["name"].as_str().unwrap()).into();
            }
            cards.sort_all_objects();
            v["digest"] == format!("{:x}", Sha256::digest(cards.to_string()))
        }
        "proof-ready" => {
            let present = |k: &str| v[k].as_str().is_some_and(|s| !s.is_empty());
            if matches!(v["status"].as_str(), Some("frozen" | "checked"))
                && !(present("snapshotCommit") && present("sourceDigest"))
            {
                return Err("snapshotCommit");
            }
            if v["status"] == "checked" && (!present("evidence") || len(&v["receiptIds"]) == 0) {
                return Err("receiptIds");
            }
            if (v["evidence"] == "conditional" && len(&v["conditions"]) == 0)
                || (v["evidence"] == "unconditional" && len(&v["conditions"]) > 0)
            {
                return Err("conditions");
            }
            true
        }
        _ => unreachable!("unrecognized generated refinement"),
    };
    if ok { Ok(()) } else { Err("") }
}

fn field(path: &str, name: &str) -> String {
    if path.is_empty() {
        name.into()
    } else {
        format!("{path}.{name}")
    }
}

fn check(id: &Value, v: Option<&Value>, path: &str) -> Result<(), String> {
    let node = &SPEC["nodes"][id.as_u64().unwrap() as usize];
    let kind = node[0].as_str().unwrap();
    if kind == "any" || (matches!(kind, "optional" | "default") && v.is_none()) {
        return Ok(());
    }
    let v = v.ok_or_else(|| path.to_owned())?;
    let ok = match kind {
        "optional" | "default" => return check(&node[1], Some(v), path),
        "nullable" => {
            return if v.is_null() {
                Ok(())
            } else {
                check(&node[1], Some(v), path)
            };
        }
        "boolean" => v.is_boolean(),
        "enum" => node[1].as_array().unwrap().contains(v),
        "literal" => v == &node[1],
        "object" => {
            let actual = v.as_object().ok_or_else(|| path.to_owned())?;
            let fields = node[1].as_array().unwrap();
            for row in fields {
                let k = row[0].as_str().unwrap();
                check(&row[1], actual.get(k), &field(path, k))?;
            }
            node[2] != "strict"
                || actual
                    .keys()
                    .all(|k| fields.iter().any(|f| f[0].as_str() == Some(k)))
        }
        "array" => {
            let items = v.as_array().ok_or_else(|| path.to_owned())?;
            let min = node[2].as_u64().unwrap() as usize;
            if items.len() < min
                || node[3]
                    .as_u64()
                    .is_some_and(|max| items.len() > max as usize)
            {
                return Err(path.to_owned());
            }
            for (i, item) in items.iter().enumerate() {
                check(&node[1], Some(item), &field(path, &i.to_string()))?;
            }
            true
        }
        "record" => {
            let items = v.as_object().ok_or_else(|| path.to_owned())?;
            for (k, item) in items {
                let p = field(path, k);
                check(&node[1], Some(&Value::String(k.clone())), &p)?;
                check(&node[2], Some(item), &p)?;
            }
            true
        }
        "discriminated" => {
            let key = node[1].as_str().unwrap();
            let select = v
                .get(key)
                .and_then(Value::as_str)
                .and_then(|s| node[2].get(s))
                .ok_or_else(|| {
                    if v.is_object() {
                        field(path, key)
                    } else {
                        path.into()
                    }
                })?;
            return check(select, Some(v), path);
        }
        "union" => node[1]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| check(i, Some(v), path).is_ok()),
        "refine" => {
            check(&node[2], Some(v), path)?;
            return refined(node[1].as_str().unwrap(), v).map_err(|sub| {
                if sub.is_empty() {
                    path.into()
                } else {
                    field(path, sub)
                }
            });
        }
        "string" | "number" => {
            let mut text = v.as_str();
            let number = v.as_f64();
            if (kind == "string" && text.is_none()) || (kind == "number" && number.is_none()) {
                return Err(path.into());
            }
            node[1].as_array().unwrap().iter().all(|c| {
                let n = || number.unwrap_or_else(|| text.unwrap().encode_utf16().count() as f64);
                match c[0].as_str().unwrap() {
                    "min" => {
                        n() > c[1].as_f64().unwrap()
                            || (c[2] == true && n() == c[1].as_f64().unwrap())
                    }
                    "max" => {
                        n() < c[1].as_f64().unwrap()
                            || (c[2] == true && n() == c[1].as_f64().unwrap())
                    }
                    "int" => n().fract() == 0.,
                    "regex" => REGEX[c[1].as_str().unwrap()].is_match(text.unwrap()),
                    "trim" => {
                        text = text.map(trim);
                        true
                    }
                    _ => unreachable!(),
                }
            })
        }
        _ => unreachable!("unrecognized generated schema type"),
    };
    if ok { Ok(()) } else { Err(path.into()) }
}

pub fn validate(v: &Value) -> Result<(), String> {
    check(&SPEC["root"], Some(v), "").map_err(|p| format!("math_resume_state_invalid:{p}"))
}

/// Reconstruct the fields returned by the historical archive reader, including
/// defaults, trimmed strings and explicitly passthrough evidence.
pub fn parse(v: &Value) -> Result<Value, String> {
    validate(v)?;
    let mut state = project(&SPEC["root"], v);
    clean_failure(&mut state);
    if let Some(workers) = state.get_mut("workers").and_then(Value::as_array_mut) {
        for worker in workers {
            clean_failure(worker);
        }
    }
    Ok(state)
}
fn clean_failure(record: &mut Value) {
    if let Some(failure) = record.get_mut("lastFailure").and_then(Value::as_object_mut)
        && let Some(raw) = failure.shift_remove("diagnostic")
        && let Some(safe) = diagnostic(&raw)
    {
        failure.insert("diagnostic".into(), safe);
    }
}
fn project(id: &Value, v: &Value) -> Value {
    let node = &SPEC["nodes"][id.as_u64().unwrap() as usize];
    match node[0].as_str().unwrap() {
        "object" => {
            let mut result = serde_json::Map::new();
            for row in node[1].as_array().unwrap() {
                let key = row[0].as_str().unwrap();
                let child = &row[1];
                if let Some(value) = v.get(key) {
                    result.insert(key.into(), project(child, value));
                } else {
                    let rule = &SPEC["nodes"][child.as_u64().unwrap() as usize];
                    if rule[0] == "default" {
                        result.insert(key.into(), project(&rule[1], &rule[2]));
                    }
                }
            }
            if node[2] == "passthrough" {
                for (k, value) in v.as_object().unwrap() {
                    if !result.contains_key(k) {
                        result.insert(k.clone(), value.clone());
                    }
                }
            }
            Value::Object(result)
        }
        "array" => Value::Array(
            v.as_array()
                .unwrap()
                .iter()
                .map(|value| project(&node[1], value))
                .collect(),
        ),
        "record" => Value::Object(
            v.as_object()
                .unwrap()
                .iter()
                .map(|(k, value)| (k.clone(), project(&node[2], value)))
                .collect(),
        ),
        "refine" => project(&node[2], v),
        "nullable" if !v.is_null() => project(&node[1], v),
        "optional" | "default" => project(&node[1], v),
        "discriminated" => project(&node[2][v[node[1].as_str().unwrap()].as_str().unwrap()], v),
        "union" => project(
            node[1]
                .as_array()
                .unwrap()
                .iter()
                .find(|child| check(child, Some(v), "").is_ok())
                .unwrap(),
            v,
        ),
        "string" if node[1].as_array().unwrap().iter().any(|c| c[0] == "trim") => {
            trim(v.as_str().unwrap()).into()
        }
        _ => v.clone(),
    }
}
