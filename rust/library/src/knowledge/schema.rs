//! Structural parser for the checked-in schema compiled from the archive writer.
use regex::Regex;
use serde_json::{Map, Value};
use std::{collections::HashMap, sync::LazyLock};
use theoremos_lean::declarations::whitespace;

static SCHEMA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schema.json")).unwrap());
pub(crate) fn object_field(root: &str, key: &str, value: &Value) -> Option<Value> {
    let node = &SCHEMA["nodes"][SCHEMA["roots"][root].as_u64()? as usize];
    parse(&SCHEMA["nodes"][node[1][key].as_u64()? as usize], value)
}
pub(crate) fn formalization_plan(value: &Value) -> Option<Value> {
    let generation = &SCHEMA["nodes"][SCHEMA["roots"]["directEvidence"].as_u64()? as usize];
    let generation = &SCHEMA["nodes"][generation[1]["generation"].as_u64()? as usize];
    let input = &SCHEMA["nodes"][generation[1]["input"].as_u64()? as usize];
    parse(&SCHEMA["nodes"][input[1]["plan"].as_u64()? as usize], value)
}
static PATTERNS: LazyLock<HashMap<String, Regex>> = LazyLock::new(|| {
    let mut patterns = HashMap::new();
    for node in SCHEMA["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n[0] == "string")
    {
        for check in node[1]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c[0] == "regex")
        {
            let pattern = check[1].as_str().unwrap();
            patterns
                .entry(pattern.into())
                .or_insert_with(|| Regex::new(pattern).unwrap());
        }
    }
    patterns
});
static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap()
});

fn parse(node: &Value, value: &Value) -> Option<Value> {
    let kind = node[0].as_str()?;
    let child = |id: &Value, value: &Value| parse(&SCHEMA["nodes"][id.as_u64()? as usize], value);
    let ok = match kind {
        "object" => {
            let object = value.as_object()?;
            let fields = node[1].as_object()?;
            if node[2] == "strict" && object.keys().any(|k| !fields.contains_key(k)) {
                return None;
            }
            let mut parsed = Map::new();
            for (key, id) in fields {
                if let Some(value) = object.get(key) {
                    parsed.insert(key.clone(), child(id, value)?);
                } else {
                    let field = &SCHEMA["nodes"][id.as_u64()? as usize];
                    match field[0].as_str()? {
                        "optional" => (),
                        "default" => {
                            parsed.insert(key.clone(), parse(field, &field[1])?);
                        }
                        _ => return None,
                    }
                }
            }
            if node[2] == "passthrough" {
                parsed.extend(
                    object
                        .iter()
                        .filter(|(key, _)| !fields.contains_key(*key))
                        .map(|(k, v)| (k.clone(), v.clone())),
                );
            }
            return Some(Value::Object(parsed));
        }
        "record" => {
            let mut result = Map::new();
            for (k, v) in value.as_object()? {
                child(&node[1], &Value::String(k.clone()))?;
                result.insert(k.clone(), child(&node[2], v)?);
            }
            return Some(Value::Object(result));
        }
        "array" => {
            let entries = value.as_array()?;
            let n = entries.len() as u64;
            if n < node[2].as_u64()? || node[3].as_u64().is_some_and(|max| n > max) {
                return None;
            }
            return entries
                .iter()
                .map(|v| child(&node[1], v))
                .collect::<Option<Vec<_>>>()
                .map(Value::Array);
        }
        "default" => return child(&node[2], value),
        "reference-library-pack" => {
            use crate::author::pack;
            let pack: pack::Pack = serde_json::from_value(value.clone()).ok()?;
            pack::validate(&pack).ok()?;
            if pack.requires.as_ref().is_some_and(|r| !r.is_empty()) {
                return None;
            }
            return serde_json::to_value(pack).ok();
        }
        "eval-refinement" => {
            let value = child(&node[2], value)?;
            return crate::formal_eval::refinement(node[1].as_str()?, &value).then_some(value);
        }
        "formal-refinement" => {
            let value = child(&node[2], value)?;
            return crate::formalization::refinement(node[1].as_str()?, &value).then_some(value);
        }
        "auto-demand" => {
            let parsed = child(&node[1], value)?;
            for key in ["taskId", "taskDigest"] {
                if parsed["gap"]["consumer"][key] != parsed["consumer"][key] {
                    return None;
                }
            }
            return Some(parsed);
        }
        "union" => return node[1].as_array()?.iter().find_map(|id| child(id, value)),
        "cli-pointer" => {
            let pointer = value.as_str()?;
            if !pointer.is_empty()
                && (!pointer.starts_with('/')
                    || pointer
                        .split('~')
                        .skip(1)
                        .any(|p| !p.starts_with(['0', '1'])))
            {
                return None;
            }
            return child(&node[1], value);
        }
        "auto-lemma" => {
            value["kind"] == "lemma"
                && value["type"]
                    .as_str()
                    .is_some_and(|v| !v.trim_matches(whitespace).is_empty())
                && value["dependsOn"].is_array()
        }
        "optional" => return child(&node[1], value),
        "nullable" if !value.is_null() => return child(&node[1], value),
        "null" | "nullable" => value.is_null(),
        "never" => false,
        "unknown" => true,
        "enrichment-path" => {
            let path = value.as_str()?;
            let root = node[1] == true && matches!(path, "" | ".");
            if !root
                && (path.contains(['\\', '\0'])
                    || path.split('/').any(|p| matches!(p, "" | "." | "..")))
            {
                return None;
            }
            return child(&node[2], value);
        }
        "declaration-file" => {
            let s = value.as_str()?;
            if !s.ends_with(".lean") || !super::archive::allowed(s) {
                return None;
            }
            return child(&node[1], value);
        }
        "lean-name" => {
            if !crate::terms::re!(
                r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$"
            )
            .is_match(value.as_str()?)
            {
                return None;
            }
            return child(&node[1], value);
        }
        "declaration-type" => {
            let mut text = value.as_str()?.trim_end_matches(whitespace);
            if !text.contains(['\r', '\n']) {
                text = text.trim_start_matches(whitespace);
            }
            if text.is_empty() || text.len() as u64 > node[1].as_u64()? {
                return None;
            }
            return Some(text.into());
        }
        "nonzero" => {
            if value.as_f64()? == 0.0 {
                return None;
            }
            return child(&node[1], value);
        }
        "boolean" => value.is_boolean(),
        "literal" if node[1].is_number() => {
            return (value.as_f64() == node[1].as_f64()).then(|| node[1].clone());
        }
        "literal" => value == &node[1],
        "enum" => node[1].as_array()?.contains(value),
        "discriminator" => {
            let tag = value.get(node[1].as_str()?)?;
            let key = match tag {
                Value::String(key) => key.as_str(),
                Value::Bool(true) => "true",
                Value::Bool(false) => "false",
                _ => return None,
            };
            return child(node[2].get(key)?, value);
        }
        "bytes" => {
            if value.as_str()?.len() as u64 > node[1].as_u64()? {
                return None;
            }
            return child(&node[2], value);
        }
        "record-count" => {
            let n = value.as_object()?.len() as u64;
            if n < node[1].as_u64()? || node[2].as_u64().is_some_and(|max| n > max) {
                return None;
            }
            return child(&node[3], value);
        }
        "no-nul" => {
            if value.as_str()?.contains('\0') {
                return None;
            }
            return child(&node[1], value);
        }
        "number" => {
            let n = value.as_f64()?;
            node[1]
                .as_array()?
                .iter()
                .all(|c| match c[0].as_str().unwrap() {
                    "int" => n.fract() == 0.,
                    "min" => {
                        n > c[1].as_f64().unwrap() || (c[2] == true && n == c[1].as_f64().unwrap())
                    }
                    "max" => {
                        n < c[1].as_f64().unwrap() || (c[2] == true && n == c[1].as_f64().unwrap())
                    }
                    _ => unreachable!(),
                })
        }
        "string" => {
            let mut s = value.as_str()?;
            for check in node[1].as_array()? {
                match check[0].as_str()? {
                    "trim" => s = s.trim_matches(whitespace),
                    "startsWith" if !s.starts_with(check[1].as_str()?) => return None,
                    "regex" if !PATTERNS[check[1].as_str()?].is_match(s) => return None,
                    "url" if url::Url::parse(s).is_err() => return None,
                    "uuid" if !UUID.is_match(s) => return None,
                    "min" if (s.encode_utf16().count() as f64) < check[1].as_f64()? => return None,
                    "max" if (s.encode_utf16().count() as f64) > check[1].as_f64()? => return None,
                    _ => (),
                }
            }
            return Some(Value::String(s.into()));
        }
        _ => unreachable!(),
    };
    ok.then(|| value.clone())
}
pub(crate) fn parse_root(root: &str, value: &Value) -> Option<Value> {
    parse(
        &SCHEMA["nodes"][SCHEMA["roots"][root].as_u64()? as usize],
        value,
    )
}

pub(crate) fn artifact_declaration(value: &Value) -> Option<Value> {
    let artifact = &SCHEMA["nodes"][SCHEMA["roots"]["artifact"].as_u64()? as usize];
    parse(
        &SCHEMA["nodes"][artifact[1]["declaration"].as_u64()? as usize],
        value,
    )
}
