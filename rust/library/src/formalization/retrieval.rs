//! Reconstruct the advisory lexical and symbol lookup packets from the frozen plan.
use super::{Result, compilation, text};
use crate::{catalog::hash, knowledge::archive::arr, terms::re};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use theoremos_lean::configuration::canonical_json;

const INVALID: &str = "formalization_retrieval_input_mismatch";

fn candidates(plan: &Value) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for d in arr(&plan["definitions"]) {
        if d["implementation"] == "existing" {
            for name in arr(&d["leanNames"]) {
                out.push((text(name).into(), json!({"kind":"definition","id":d["id"]})));
            }
        }
    }
    for object in arr(&plan["objects"]) {
        let source = theoremos_lean::declarations::masked(text(&object["leanType"]));
        let bound = re!(r"(?:[({⦃]|(?-u:\b)forall[\s\u{feff}]+|∀[\s\u{feff}]*)([\p{L}\p{N}_'\s\u{feff}]+)[\s\u{feff}]*:")
            .captures_iter(&source)
            .flat_map(|c| c.get(1).unwrap().as_str().split(theoremos_lean::declarations::whitespace))
            .collect::<HashSet<_>>();
        for token in re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'.]*").find_iter(&source) {
            if bound.contains(token.as_str()) {
                continue;
            }
            let name = match token.as_str() {
                "Type" | "Prop" | "Sort" | "forall" | "fun" | "let" | "in" | "by" => continue,
                "ℕ" => "Nat",
                "ℤ" => "Int",
                "ℚ" => "Rat",
                "ℝ" => "Real",
                "ℂ" => "Complex",
                name => name,
            };
            out.push((name.into(), json!({"kind":"object","id":object["id"]})));
        }
    }
    out
}
fn parts(name: &str) -> Vec<&str> {
    let mut start = 0;
    let mut out = Vec::new();
    for (i, c) in name.char_indices() {
        if i + c.len_utf8() - start > 256 {
            out.push(&name[start..i]);
            start = i;
        }
    }
    if start < name.len() {
        out.push(&name[start..])
    }
    out
}
fn queries(
    candidates: &[(String, Value)],
    included: Option<&HashSet<String>>,
    lexical: bool,
) -> Vec<Value> {
    let mut result = Vec::<Value>::new();
    let mut indexes = HashMap::<String, usize>::new();
    for (name, origin) in candidates {
        if included.is_some_and(|set| !set.contains(name)) {
            continue;
        }
        let chunks = if lexical {
            parts(name)
        } else {
            vec![name.as_str()]
        };
        for q in chunks {
            if lexical && !re!(r"[\p{L}\p{N}]").is_match(q) {
                continue;
            }
            let key = if lexical { q.to_lowercase() } else { q.into() };
            let index = *indexes.entry(key).or_insert_with(|| {
                let field = if lexical { "query" } else { "name" };
                result.push(json!({(field):q, "origins":[]}));
                result.len() - 1
            });
            let origins = result[index]["origins"].as_array_mut().unwrap();
            if !origins.contains(origin) {
                origins.push(origin.clone())
            }
        }
    }
    result
}
pub fn symbol_program(query: &[Value]) -> String {
    let encoded = query
        .iter()
        .map(|q| text(&q["name"]))
        .map(|s| {
            let chars = s
                .chars()
                .map(|c| format!("Char.ofNat {}", c as u32))
                .collect::<Vec<_>>()
                .join(", ");
            format!("(String.ofList [{chars}])")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let program = &compilation::QUERIES["symbolQuery"];
    format!(
        "{}  let requested : List String := [{encoded}]{}",
        text(&program[0]),
        text(&program[1])
    )
}

fn symbols(config: &Value, query: &[Value], result: &Value) -> Result<()> {
    let env = compilation::active_mathlib();
    if result["environment"] != "mathlib"
        || result["environmentDigest"] != env["dependencyDigest"]
        || result["toolchain"] != env["toolchain"]
        || result["mathlibRevision"] != env["mathlibRevision"]
    {
        return Err("lean_library_symbols_environment_changed".into());
    }
    if result["querySha256"] != hash(&symbol_program(query)) {
        return Err("lean_library_symbols_query_changed".into());
    }
    let found = arr(&result["symbols"]);
    if !found
        .iter()
        .map(|s| text(&s["name"]))
        .eq(query.iter().map(|q| text(&q["name"])))
    {
        return Err("lean_library_symbols_names_changed".into());
    }
    if result["symbolsSha256"] != hash(&canonical_json(&result["symbols"])) {
        return Err("lean_library_symbols_results_changed".into());
    }
    for s in found {
        let fields = arr(&s["fields"]);
        if s["exists"] == true
            && ((!fields.is_empty() && s["structure"] != true)
                || fields
                    .iter()
                    .map(|f| text(&f["name"]))
                    .collect::<HashSet<_>>()
                    .len()
                    != fields.len())
        {
            return Err("lean_library_symbols_fields_invalid".into());
        }
    }
    if ["environmentDigest", "toolchain", "mathlibRevision"]
        .iter()
        .any(|&k| result[k] != config[k])
    {
        return Err(INVALID.into());
    }
    Ok(())
}
fn hints(result: &Value, revision: &Value) -> Result<()> {
    let queries = arr(&result["queries"]);
    let mut seen = HashSet::new();
    let mut positions = HashSet::new();
    let mut last_hint = None;
    for hint in arr(&result["hints"]) {
        let key = format!(
            "{}\0{}\0{}",
            text(&hint["sourceFile"]),
            canonical_json(&hint["sourceLine"]),
            text(&hint["qualifiedName"])
        );
        if !seen.insert(key)
            || hint["packageRevision"] != *revision
            || !text(&hint["sourceFile"]).starts_with(".lake/packages/mathlib/")
        {
            return Err(INVALID.into());
        }
        let mut indexes = HashSet::new();
        let mut last_occurrence = None;
        for o in arr(&hint["occurrences"]) {
            let i = o["queryIndex"].as_f64().ok_or(INVALID)? as usize;
            let rank = o["rank"].as_f64().ok_or(INVALID)? as usize;
            let query = queries.get(i).ok_or(INVALID)?;
            let pos = (rank - 1) * queries.len() + i;
            if rank > query["resultCount"].as_f64().unwrap() as usize
                || !indexes.insert(i)
                || !positions.insert(pos)
                || last_occurrence.is_some_and(|last| last >= pos)
            {
                return Err(INVALID.into());
            }
            if last_occurrence.is_none() {
                if last_hint.is_some_and(|last| last >= pos) {
                    return Err(INVALID.into());
                }
                last_hint = Some(pos);
            }
            last_occurrence = Some(pos);
        }
    }
    for (i, q) in queries.iter().enumerate() {
        let n = q["resultCount"].as_f64().ok_or(INVALID)?;
        let total = q["totalMatches"].as_f64().ok_or(INVALID)?;
        if n > total
            || q["truncated"] != (n < total)
            || (0..n as usize).any(|rank| !positions.contains(&(rank * queries.len() + i)))
        {
            return Err(INVALID.into());
        }
    }
    Ok(())
}
pub(super) fn check(e: &Value) -> Result<()> {
    let request = &e["request"];
    let input = &e["generation"]["input"];
    let Some(config) = request.get("retrieval") else {
        return if input.get("retrieval").is_none() {
            Ok(())
        } else {
            Err(INVALID.into())
        };
    };
    let result = input.get("retrieval").ok_or(INVALID)?;
    let plan = input.get("plan").ok_or(INVALID)?;
    check_packet(config, plan, result)
}

pub fn symbol_queries(plan: &Value) -> Vec<Value> {
    queries(&candidates(plan), None, false)
}

fn selected_names(queries: &[Value], symbols: &Value) -> (HashSet<String>, Vec<Value>) {
    let mut selected = HashSet::new();
    let mut omitted = Vec::new();
    for (q, s) in queries.iter().zip(arr(&symbols["symbols"])) {
        if s["exists"] == true || arr(&q["origins"]).iter().any(|o| o["kind"] == "definition") {
            selected.insert(text(&q["name"]).into());
        } else {
            let mut q = q.clone();
            q["reason"] = "not-in-environment".into();
            omitted.push(q);
        }
    }
    (selected, omitted)
}

pub fn lexical_queries(
    plan: &Value,
    resolution: Option<(&[Value], &Value)>,
) -> (Vec<Value>, Vec<Value>) {
    let selection = resolution.map(|(query, packet)| selected_names(query, packet));
    let queries = queries(
        &candidates(plan),
        selection.as_ref().map(|(names, _)| names),
        true,
    );
    (
        queries,
        selection.map(|(_, omitted)| omitted).unwrap_or_default(),
    )
}

pub fn check_packet(config: &Value, plan: &Value, result: &Value) -> Result<()> {
    let version = text(&config["schema"]).rsplit('.').next().ok_or(INVALID)?;
    let algorithm = match version {
        "v1" => "installed-plan-lexical-blend-v1",
        "v2" => "installed-plan-lexical-symbols-v1",
        "v3" => "installed-plan-resolved-objects-v1",
        _ => return Err(INVALID.into()),
    };
    if result["schema"] != format!("theorem-os.formalization-retrieval.{version}")
        || result["algorithm"] != algorithm
    {
        return Err(INVALID.into());
    }
    let exact_queries = if version == "v1" {
        Vec::new()
    } else {
        let expected = symbol_queries(plan);
        if result["librarySymbolQueries"] != json!(expected) {
            return Err(INVALID.into());
        }
        symbols(config, &expected, &result["librarySymbols"])?;
        expected
    };
    let (expected, omitted) = lexical_queries(
        plan,
        (version == "v3").then_some((exact_queries.as_slice(), &result["librarySymbols"])),
    );
    if version == "v3" && result["omittedObjectQueries"] != json!(omitted) {
        return Err(INVALID.into());
    }
    let observed = arr(&result["queries"])
        .iter()
        .map(|q| json!({"query":q["query"],"origins":q["origins"]}))
        .collect::<Vec<_>>();
    if result["configurationDigest"] != hash(&canonical_json(config))
        || result["corpusSha256"] != config["corpusSha256"]
        || result["environmentDigest"] != config["environmentDigest"]
        || result["planDigest"] != hash(&canonical_json(plan))
        || observed != expected
    {
        return Err(INVALID.into());
    }
    hints(result, &config["mathlibRevision"])
}
