//! Decode Lean's marked declaration and axiom output before issuing a receipt.
use super::reports;
use crate::catalog::hash;
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use theoremos_lean::declarations::whitespace;

static AXIOMS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)depends on axioms:[\s\x{feff}]*\[([^\]]*)\]").unwrap());
static NO_AXIOMS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i)does not depend on any axioms").unwrap());

fn section<'a>(text: &'a str, begin: &str, end: &str) -> Option<(&'a str, &'a str)> {
    text.split_once(begin)?.1.split_once(end)
}
fn error(reason: String) -> Value {
    json!({"error":reason})
}

pub fn declaration_exports(
    stdout: &str,
    queries: &[Value],
    options: &Value,
) -> Result<Value, String> {
    let mut out = json!({"hashes":{},"types":{},"axioms":{},"usedDependencies":{},"references":{},"direct":{}});
    for q in queries {
        let name = q["name"]
            .as_str()
            .ok_or("math_lean_declaration_query_invalid")?;
        if let Some(files) = options["files"].as_array() {
            let files = files.iter().filter_map(Value::as_str).collect::<Vec<_>>();
            let marker = q["referenceMarker"]
                .as_str()
                .ok_or("math_lean_declaration_query_invalid")?;
            let collected = reports::parse(stdout, marker, &files, &Value::Null)?;
            if collected["status"] == "complete" {
                if options["directProof"] == true {
                    let direct = reports::parse(
                        stdout,
                        &marker.replacen("DS_DECL_REFERENCES_", "DS_DIRECT_REFERENCES_", 1),
                        &files,
                        &Value::Null,
                    )?;
                    if let Some(refs) = direct["references"]["proof"].as_array()
                        && refs.iter().all(|r| {
                            collected["references"]["proof"]
                                .as_array()
                                .unwrap()
                                .contains(r)
                        })
                    {
                        out["direct"][name] = json!(refs);
                    }
                }
                out["references"][name] = collected["references"].clone();
            }
        }
        if let Some(candidates) = options["dependencyCandidates"].as_array() {
            let marker = q["dependencyMarker"]
                .as_str()
                .ok_or("math_lean_declaration_query_invalid")?;
            let mut lines = stdout
                .split('\n')
                .filter_map(|line| line.split_once(marker).map(|(_, v)| v));
            let reported = lines
                .next()
                .and_then(|s| serde_json::from_str::<Vec<String>>(s).ok());
            match reported {
                Some(values)
                    if lines.next().is_none()
                        && values.iter().all(|v| candidates.iter().any(|c| c == v)) =>
                {
                    out["usedDependencies"][name] = json!(values)
                }
                _ => {
                    return Ok(error(format!(
                        "Lean did not export a valid proof dependency report for {name}."
                    )));
                }
            }
        }
    }
    for q in queries {
        let get = |key: &str| q[key].as_str().ok_or("math_lean_declaration_query_invalid");
        let name = get("name")?;
        let Some((ty, rest)) = section(stdout, get("declarationBegin")?, get("declarationEnd")?)
        else {
            return Ok(error(format!(
                "Lean did not export the requested theorem declaration: {name}"
            )));
        };
        let ty = ty.trim_matches(whitespace);
        if ty.is_empty() {
            return Ok(error(format!(
                "Lean exported an empty theorem declaration: {name}"
            )));
        }
        let Some((axioms, _)) = section(rest, get("axiomBegin")?, get("axiomEnd")?) else {
            return Ok(error(format!(
                "Lean did not export axiom dependencies for the requested theorem: {name}"
            )));
        };
        let deps: Vec<_> = if let Some(list) = AXIOMS
            .captures(axioms)
            .and_then(|c| c.get(1))
            .filter(|s| !s.is_empty())
        {
            list.as_str()
                .split(',')
                .map(|s| s.trim_matches(whitespace))
                .filter(|s| !s.is_empty())
                .collect()
        } else if NO_AXIOMS.is_match(axioms) {
            vec![]
        } else {
            return Ok(error(format!(
                "Lean returned an unrecognized axiom dependency report for the requested theorem: {name}"
            )));
        };
        let digest = hash(ty);
        for key in [
            Some(name),
            q["localName"].as_str().filter(|s| !s.is_empty()),
        ]
        .into_iter()
        .flatten()
        {
            out["types"][key] = json!(ty);
            out["hashes"][key] = json!(digest);
            out["axioms"][key] = json!(deps);
        }
    }
    Ok(out)
}

/// Render the same versioned collector used by archived knowledge queries.
pub fn reference_commands(
    name: &str,
    modules: &[Value],
    marker: &str,
    options: Option<&Value>,
) -> Result<Vec<String>, String> {
    let version = if options.is_some() {
        "complete-proof-knowledge-collector-v2"
    } else {
        "complete-proof-knowledge-collector-v1"
    };
    let template = super::template(version)?;
    let pairs = modules
        .iter()
        .map(|m| format!("({}, {})", m["module"], m["file"]))
        .collect::<Vec<_>>()
        .join(", ");
    let digest = hash(
        &json!(
            modules
                .iter()
                .map(|m| json!([m["module"], m["file"]]))
                .collect::<Vec<_>>()
        )
        .to_string(),
    );
    let bound = options.unwrap_or(&Value::Null);
    let max_bytes = reports::limit(bound, "maxBytes", 8000)?.to_string();
    let count = reports::limit(bound, "maxReferences", 256)?.to_string();
    let fuel = reports::limit(bound, "fuel", 200000)?.to_string();
    static TOKENS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\("__MODULE__", "__FILE__"\)|"__ROOT__"|__REFERENCES__|78e481341d59a1f98bde1083b9ff9710b22ff10f930d38cfdae0d2d8b00591dd|2000000|256000|4096"#).unwrap()
    });
    let root = json!(name).to_string();
    Ok(template["references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            TOKENS
                .replace_all(line.as_str().unwrap(), |m: &regex::Captures<'_>| {
                    match &m[0] {
                        r#"("__MODULE__", "__FILE__")"# => pairs.as_str(),
                        r#""__ROOT__""# => root.as_str(),
                        "__REFERENCES__" => marker,
                        "2000000" => fuel.as_str(),
                        "4096" => count.as_str(),
                        "256000" => max_bytes.as_str(),
                        _ => digest.as_str(),
                    }
                })
                .into_owned()
        })
        .collect())
}
