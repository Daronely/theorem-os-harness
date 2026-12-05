//! The outline and local verification kit use exactly the candidate and evaluator report saved with the run.
use crate::{ErrBox, Resp, error, full, json_text};
use chrono::{Datelike, Local, Timelike};
use hyper::Response;
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, value::RawValue};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode, whitespace},
};
use theoremos_library::{
    lean_task::{bytes_for, current_environment},
    stored_zip,
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Declaration<'a> {
    name: &'a str,
    kind: &'a str,
    role: &'static str,
    #[serde(rename = "type")]
    ty: Box<RawValue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    type_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    uses: Option<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    used_by: Option<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    axioms: Option<Vec<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nonstandard_axioms: Option<Vec<&'a str>>,
}
#[derive(Serialize)]
struct Outline<'a> {
    references: &'static str,
    declarations: Vec<Declaration<'a>>,
    omitted: usize,
}
fn names(values: &Value) -> impl Iterator<Item = &str> {
    values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().or_else(|| v["name"].as_str()))
}
fn type_preview(text: &str) -> Result<(Box<RawValue>, bool), ErrBox> {
    // Browser previews use String.slice, measured in UTF-16 code units (including a possible final half-pair).
    let text = text.trim_matches(whitespace);
    let mut units = 0;
    for (i, ch) in text.char_indices() {
        if units + ch.len_utf16() > 2000 {
            let mut encoded = serde_json::to_string(&text[..i])?;
            if units == 1999 {
                use std::fmt::Write;
                encoded.pop();
                write!(encoded, "\\u{:04x}\"", ch.encode_utf16(&mut [0; 2])[0])?;
            }
            return Ok((RawValue::from_string(encoded)?, true));
        }
        units += ch.len_utf16();
    }
    Ok((serde_json::value::to_raw_value(text)?, false))
}
fn outline<'a>(
    source: &str,
    report: &'a Value,
    declarations: &'a [declarations::Region<'_>],
    qualified: &'a [String],
) -> Result<Outline<'a>, ErrBox> {
    let original = declarations::qualified_names(source, &declarations::scan(source, Mode::Named))
        .into_iter()
        .collect::<HashSet<_>>();
    let results: HashMap<_, _> = report
        .pointer("/evaluator/verification/verification/results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row["theoremName"].as_str()?, row)))
        .collect();
    let mut targets = Vec::new();
    let mut helpers = Vec::new();
    for (decl, name) in declarations.iter().zip(qualified) {
        if !original.contains(name) {
            helpers.push((decl, name.as_str()));
        } else if decl.kind == "theorem" {
            targets.push((decl, name.as_str()));
        }
    }
    let added = helpers
        .iter()
        .map(|(_, name)| *name)
        .collect::<HashSet<_>>();
    let mut uses = HashMap::new();
    let mut used_by: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut recorded = !targets.is_empty();
    for &(_, target) in &targets {
        let Some(references) = results
            .get(target)
            .and_then(|row| row["declarationReferences"].as_object())
        else {
            recorded = false;
            continue;
        };
        let dependencies: Vec<_> = references
            .get("proof")
            .into_iter()
            .flat_map(names)
            .filter(|&name| name != target && added.contains(name))
            .collect();
        for &helper in &dependencies {
            used_by.entry(helper).or_default().push(target);
        }
        uses.insert(target, dependencies);
    }
    let omitted = (targets.len() + helpers.len()).saturating_sub(128);
    let mut entries = Vec::new();
    for ((decl, name), role) in targets
        .into_iter()
        .map(|d| (d, "target"))
        .chain(helpers.into_iter().map(|d| (d, "helper")))
        .take(128)
    {
        let row = results.get(name);
        let text = row
            .and_then(|r| r["elaboratedDeclarationType"].as_str())
            .unwrap_or(&decl.declaration_type);
        let (ty, type_truncated) = type_preview(text)?;
        let axioms = row
            .filter(|_| role == "target")
            .map(|r| names(&r["axioms"]).collect::<Vec<_>>());
        let nonstandard_axioms = axioms.as_ref().map(|items| {
            items
                .iter()
                .copied()
                .filter(|name| !matches!(*name, "propext" | "Classical.choice" | "Quot.sound"))
                .collect()
        });
        entries.push(Declaration {
            name,
            kind: decl.kind,
            role,
            ty,
            type_truncated,
            uses: uses.get(name).cloned(),
            used_by: (role == "helper" && recorded)
                .then(|| used_by.get(name).cloned().unwrap_or_default()),
            axioms,
            nonstandard_axioms,
        });
    }
    Ok(Outline {
        references: if recorded { "recorded" } else { "unrecorded" },
        declarations: entries,
        omitted,
    })
}

static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}_][\p{L}\p{N}_'!?]*$").unwrap());
static README: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../apps/web/verification-readme.json"
    ))
    .unwrap()
});
fn readme(id: &str, env: &Value) -> String {
    let revision = env["mathlibRevision"].as_str();
    let line = |key: &str| README[key].as_str().unwrap();
    line("template")
        .replace("{run}", id)
        .replace("{toolchain}", env["toolchain"].as_str().unwrap())
        .replace(
            "{dependency}",
            &revision.map_or_else(
                || "core library only".to_string(),
                |rev| format!("Mathlib {rev}"),
            ),
        )
        .replace(
            "{stepZh}",
            line(if revision.is_some() {
                "mathlibZh"
            } else {
                "coreZh"
            }),
        )
        .replace(
            "{stepEn}",
            line(if revision.is_some() {
                "mathlibEn"
            } else {
                "coreEn"
            }),
        )
}
// Preserve the host's two-space JSON and ECMAScript number spelling in the downloadable report.
fn pretty(value: &Value, depth: usize) -> String {
    let children: Vec<String> = match value {
        Value::Array(items) => items.iter().map(|v| pretty(v, depth + 1)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(k, v)| {
                format!(
                    "{}: {}",
                    serde_json::to_string(k).unwrap(),
                    pretty(v, depth + 1)
                )
            })
            .collect(),
        _ => return canonical_json(value),
    };
    let (open, close) = if value.is_array() {
        ('[', ']')
    } else {
        ('{', '}')
    };
    if children.is_empty() {
        return format!("{open}{close}");
    }
    let spaces = "  ".repeat(depth);
    format!(
        "{open}\n{spaces}  {}\n{spaces}{close}",
        children.join(&format!(",\n{spaces}  "))
    )
}
pub(super) fn target_outline(run: &Value, proof: &str) -> Result<Vec<(String, String)>, ErrBox> {
    let source = run["source"].as_str().unwrap_or_default();
    let decls = declarations::scan(proof, Mode::Named);
    let qualified = declarations::qualified_names(proof, &decls);
    let outline = outline(source, &run["result"]["report"], &decls, &qualified)?;
    Ok(outline
        .declarations
        .into_iter()
        .filter(|row| row.role == "target")
        .map(|row| {
            let text = serde_json::from_str(row.ty.get()).unwrap_or_else(|_| {
                // A browser preview can end in the first half of a UTF-16 surrogate pair.
                let raw = row.ty.get();
                serde_json::from_str(&format!("{}�\"", &raw[..raw.len() - 7])).unwrap_or_default()
            });
            (row.name.to_owned(), text)
        })
        .collect())
}

pub fn response(run: &Value, op: &str, accept: &str) -> Result<Resp, ErrBox> {
    let Some(proof) = run["result"]["proof"].as_str().filter(|s| !s.is_empty()) else {
        return Ok(error(409, "这次运行没有可检查的候选证明。"));
    };
    let source = run["source"].as_str().unwrap_or_default();
    let decls = declarations::scan(proof, Mode::Named);
    let qualified = declarations::qualified_names(proof, &decls);
    let outline = outline(source, &run["result"]["report"], &decls, &qualified)?;
    if op == "outline" {
        return json_text(
            format!("{{\"outline\":{}}}", serde_json::to_string(&outline)?),
            accept,
        );
    }
    let mut check = "import Submission\n\n".to_string();
    let targets: Vec<_> = outline
        .declarations
        .iter()
        .filter(|d| d.role == "target")
        .collect();
    if targets.is_empty() {
        return Ok(error(409, "候选证明中没有找到原题的目标定理。"));
    }
    for target in targets {
        let name = target
            .name
            .split('.')
            .map(|part| {
                if IDENTIFIER.is_match(part) {
                    part.to_owned()
                } else {
                    format!("«{part}»")
                }
            })
            .collect::<Vec<_>>()
            .join(".");
        check.push_str(&format!("#print axioms {name}\n"));
    }
    let env = current_environment(run["environment"].as_str().unwrap_or("standard"))
        .ok_or("lean_task_environment_unavailable")?;
    let id = run["id"].as_str().ok_or("web_run_id_missing")?;
    let directory = format!("theoremos-{}", &id[..8]);
    let mut files: Vec<_> = bytes_for(env)?
        .into_iter()
        .map(|(name, value)| (name, value.as_str().unwrap().to_owned()))
        .collect();
    files.extend([
        ("Submission.lean".into(), proof.into()),
        ("Original.lean".into(), source.into()),
        ("Check.lean".into(), check),
        ("README.txt".into(), readme(id, env)),
        (
            "report.json".into(),
            run["result"]
                .get("report")
                .map_or_else(|| "undefined".into(), |r| pretty(r, 0))
                + "\n",
        ),
    ]);
    let paths: Vec<_> = files
        .iter()
        .map(|(name, _)| format!("{directory}/{name}"))
        .collect();
    let entries: Vec<_> = paths
        .iter()
        .zip(&files)
        .map(|(path, (_, text))| (path.as_str(), text.as_bytes()))
        .collect();
    let now = Local::now();
    let day = ((now.year().saturating_sub(1980).max(0) as u16) << 9)
        | (now.month() as u16) << 5
        | now.day() as u16;
    let time = (now.hour() as u16) << 11 | (now.minute() as u16) << 5 | (now.second() as u16 / 2);
    let zip = stored_zip::write(&entries, day, time);
    Ok(Response::builder()
        .header("content-type", "application/zip")
        .header("content-length", zip.len())
        .header(
            "content-disposition",
            format!("attachment; filename=\"{directory}-verify.zip\""),
        )
        .header("cache-control", "no-store")
        .body(full(zip))?)
}
