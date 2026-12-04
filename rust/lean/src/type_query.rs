//! Project a closed type or term query into the same proof-erased snapshot the host hashes.
use crate::{
    configuration::canonical_json,
    declarations::{self, Mode, Text, whitespace},
};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

pub(crate) static SCOPE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end|variable|open)(?:[ \t]+([^\n]*))?[ \t]*\r?$").unwrap()
});
static MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z_][A-Za-z0-9_']*(?:\.[A-Za-z_][A-Za-z0-9_']*)*$").unwrap()
});
const QUERY: &str = "TypeDiagnostic.lean";
const OUTPUT: &str = ".lake/type-diagnostic.json";
// Lean parses both user-supplied strings as terms. Replacing a marker in an
// individual template before concatenation also preserves marker text inside a query.
const PREAMBLE: &str = include_str!("../resources/type-query.lean.in");
const APPLICATION: &str = include_str!("../resources/type-query-application.lean.in");

pub fn commands(ty: &str, output: &str, application: Option<&str>) -> String {
    let mut code = PREAMBLE.replace("\"__TYPE__\"", &json!(ty).to_string());
    match application {
        Some(term) => {
            code.push_str(&APPLICATION.replace("\"__APPLICATION__\"", &json!(term).to_string()))
        }
        None => {
            code.push_str("  let report := Lean.Json.mkObj [(\"type\", Lean.toJson rendered)]\n")
        }
    }
    code.push_str("  Lean.Core.liftIOCore <| IO.FS.writeFile ");
    code.push_str(&json!(output).to_string());
    code.push_str(" report.compress");
    code
}
pub fn context(source: &str, name: &str) -> Result<(Vec<String>, Vec<String>), String> {
    let regions = declarations::scan(source, Mode::Named);
    let names = declarations::qualified_names(source, &regions);
    let requested = name.strip_prefix("_root_.").unwrap_or(name);
    let index = names
        .iter()
        .position(|q| q == requested)
        .or_else(|| {
            if requested == name {
                regions.iter().position(|r| r.name == name)
            } else {
                None
            }
        })
        .ok_or("Lean type query declaration was not found.")?;
    let text = Text::new(source);
    let mut frames = vec![Vec::new()];
    let mut ends = Vec::new();
    let mut region_idx = 0;
    for scope in SCOPE.captures_iter(&text.masked) {
        let hit = scope.get(0).unwrap();
        if hit.start() >= regions[index].start {
            break;
        }
        while regions
            .get(region_idx)
            .is_some_and(|r| r.end <= hit.start())
        {
            region_idx += 1;
        }
        if regions
            .get(region_idx)
            .is_some_and(|r| r.start <= hit.start())
        {
            continue;
        }
        let line = || {
            text.context(hit.range())
                .trim_matches(whitespace)
                .to_owned()
        };
        match &scope[1] {
            "namespace" | "section" => {
                let name = scope
                    .get(2)
                    .map(|arg| {
                        text.context(arg.range())
                            .trim_matches(whitespace)
                            .to_owned()
                    })
                    .unwrap_or_default();
                frames.push(vec![line()]);
                ends.push(if name.is_empty() {
                    "end".into()
                } else {
                    format!("end {name}")
                });
            }
            "mutual" => {
                frames.push(Vec::new());
                ends.push(String::new());
            }
            "end" if frames.len() > 1 => {
                frames.pop();
                ends.pop();
            }
            "open" => frames.last_mut().unwrap().push(line()),
            _ => (),
        }
    }
    Ok((
        frames.into_iter().flatten().collect(),
        ends.into_iter().rev().filter(|s| !s.is_empty()).collect(),
    ))
}

fn erase_proofs(raw: &str) -> String {
    let proofs: Vec<_> = declarations::scan(raw, Mode::Named)
        .into_iter()
        .filter(|r| {
            ["theorem", "lemma"].iter().any(|prefix| {
                raw[r.start..r.body]
                    .strip_prefix(prefix)
                    .and_then(|s| s.chars().next())
                    .is_some_and(whitespace)
            })
        })
        .collect();
    // Complete declarations can be copied in one pass. A work in progress may contain
    // a nested declaration, where the saved offsets apply to a changing UTF-16 string.
    if proofs.windows(2).all(|pair| pair[0].end <= pair[1].start) {
        let mut result = String::with_capacity(raw.len());
        let mut cursor = 0;
        for r in proofs {
            result.push_str(&raw[cursor..r.body]);
            result.push_str(" by sorry\n");
            cursor = r.end;
        }
        result.push_str(&raw[cursor..]);
        return result;
    }
    let mut offsets = std::collections::BTreeMap::new();
    for r in &proofs {
        for byte in [r.start, r.body, r.end] {
            offsets.insert(byte, 0);
        }
    }
    let mut cursor = 0;
    let mut units = 0;
    for (&byte, offset) in &mut offsets {
        units += raw[cursor..byte].encode_utf16().count();
        *offset = units;
        cursor = byte;
    }
    let mut result = raw.encode_utf16().collect::<Vec<_>>();
    for r in proofs.into_iter().rev() {
        let start = offsets[&r.start].min(result.len());
        let body = offsets[&r.body].min(result.len());
        let end = offsets[&r.end].min(result.len());
        let header = String::from_utf16_lossy(&result[start..body]);
        if ["theorem", "lemma"].iter().any(|p| {
            header
                .strip_prefix(p)
                .and_then(|s| s.chars().next())
                .is_some_and(whitespace)
        }) {
            result.splice(body..end, " by sorry\n".encode_utf16());
        }
    }
    String::from_utf16_lossy(&result)
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text))
}
pub fn projection(input: &Value) -> Result<Value, String> {
    let get = |key: &str| {
        input[key]
            .as_str()
            .ok_or("math_type_diagnostics_input_invalid")
    };
    let file = get("file")?;
    let files = input["files"]
        .as_array()
        .ok_or("math_type_diagnostics_input_invalid")?;
    let modules = input["modules"]
        .as_array()
        .ok_or("math_type_diagnostics_module_invalid")?;
    let source = files
        .iter()
        .find(|entry| entry["file"] == file)
        .and_then(|f| f["source"].as_str())
        .ok_or("math_type_diagnostics_input_invalid")?;
    let (before, after) = context(source, get("context")?)?;
    let module = modules
        .iter()
        .find(|m| m["file"] == file)
        .and_then(|m| m["module"].as_str())
        .filter(|name| MODULE.is_match(name))
        .ok_or("math_type_diagnostics_module_invalid")?;
    let mut projected = Vec::new();
    let mut hashes = Vec::new();
    for entry in files {
        let file = entry["file"]
            .as_str()
            .ok_or("math_type_diagnostics_input_invalid")?;
        let raw = entry["source"]
            .as_str()
            .ok_or("math_type_diagnostics_input_invalid")?;
        let source = if file.ends_with(".lean") && file != "lakefile.lean" {
            erase_proofs(raw)
        } else {
            raw.to_owned()
        };
        hashes.push(json!({"file":file,"digest":digest(&source)}));
        projected.push(json!({"file":file,"source":source}));
    }
    let mut lines = vec!["import Lean".into(), format!("import {module}")];
    lines.extend(before);
    lines.push(commands(get("type")?, OUTPUT, input["expression"].as_str()));
    lines.extend(after);
    let commands = lines.join("\n") + "\n";
    let hash = digest(&canonical_json(
        &json!({"schema":"theoremos.lean-type-projection.v1","modules":modules,"files":hashes,"query":QUERY,"commands":commands}),
    ));
    Ok(json!({"files":projected,"query":QUERY,"output":OUTPUT,"commands":commands,"digest":hash}))
}
