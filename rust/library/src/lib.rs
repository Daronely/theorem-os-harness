//! Worker-side access to one host-pinned library release.
pub mod author;
pub mod auto;
mod catalog;
pub mod continuation;
pub mod display;
pub mod first_proof;
pub mod formal_eval;
pub mod formalization;
mod goal;
pub mod host_release;
pub mod hub;
pub mod imo;
pub mod informalization;
pub mod inspection;
pub mod io;
pub mod knowledge;
pub mod lean_eval;
pub mod lean_task;
pub mod module_plan;
pub mod packing;
pub mod problem;
pub mod recovery;
mod search;
pub mod stored_zip;
pub mod team_profiles;
pub mod team_research;
mod terms;
pub mod tutorial;
mod vocabulary;

use catalog::{Catalog, canonical, hash};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

fn trim(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}
pub fn number(value: &str) -> f64 {
    let value = trim(value);
    if value.is_empty() {
        return 0.;
    }
    if let Some((_, radix)) = [("0x", 16), ("0o", 8), ("0b", 2)]
        .into_iter()
        .find(|(prefix, _)| {
            value
                .get(..2)
                .is_some_and(|v| v.eq_ignore_ascii_case(prefix))
        })
    {
        let digits = &value[2..];
        if digits.starts_with('+') {
            return f64::NAN;
        }
        return u64::from_str_radix(digits, radix).map_or(f64::NAN, |v| v as f64);
    }
    value.parse().unwrap_or(f64::NAN)
}
fn get(catalog: &Catalog, name: &str, offset: f64, max_bytes: f64) -> Result<Value, String> {
    let (module, declaration) = catalog.find(name)?;
    let source = catalog.source(module)?;
    let units: Vec<_> = source.encode_utf16().collect();
    let invalid = |index: usize| index < units.len() && (0xdc00..=0xdfff).contains(&units[index]);
    if !(0.0..=units.len() as f64).contains(&offset)
        || offset.fract() != 0.
        || invalid(offset as usize)
    {
        return Err("library_source_offset".into());
    }
    if !(1024.0..=32000.0).contains(&max_bytes) || max_bytes.fract() != 0. {
        return Err("library_source_budget".into());
    }
    let offset = offset as usize;
    let max_bytes = max_bytes as usize;
    let packet = |end: usize| {
        json!({
            "schema": "theorem-os.library-source.v1",
            "library": catalog.identity,
            "declaration": declaration,
            "installation": catalog.installed(module),
            "source": {
            "text":String::from_utf16(&units[offset..end]).unwrap(),"offset":offset,"nextOffset":(end<units.len()).then_some(end),"complete":end==units.len(),"note":"Source headers may use section variables. Read every page for the full module context; applicability requires a fresh Lean check."
        }})
    };
    let fits = |v: &Value| v.to_string().len() < max_bytes;
    if units.len() - offset <= max_bytes {
        let whole = packet(units.len());
        if fits(&whole) {
            return Ok(whole);
        }
    }
    let mut best = offset;
    let mut lo = offset + 1;
    let mut hi = units.len().saturating_sub(1).min(offset + max_bytes);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let end = mid - usize::from(invalid(mid));
        if fits(&packet(end)) {
            best = end;
            lo = mid + 1
        } else {
            hi = mid - 1
        }
    }
    if best == offset {
        return Err("library_source_budget".into());
    }
    Ok(packet(best))
}

fn request(
    catalog: &Catalog,
    worktree: &Path,
    names: Vec<&str>,
    reason: &str,
) -> Result<Value, String> {
    let context = catalog
        .context
        .as_ref()
        .ok_or("math_library_access_invalid")?;
    if context.request_installation == Some(false) {
        return Err("math_library_request_lead_required: send Lead the declaration name and intended application".into());
    }
    let mut seen = HashSet::new();
    let names: Vec<_> = names
        .into_iter()
        .map(|s| s.strip_prefix("_root_.").unwrap_or(s))
        .filter(|s| seen.insert(*s))
        .map(trim)
        .collect();
    let reason = trim(reason);
    let seed = &context.seed_commit;
    let mut issues = Vec::new();
    if !(40..=64).contains(&seed.len()) || !catalog::hex(seed) {
        issues.push(json!({"validation":"regex","code":"invalid_string","message":"Invalid","path":["seedCommit"]}));
    }
    let mut length = |path: Value, measured: usize, maximum: usize, kind: &str| {
        let noun = if kind == "array" { "Array" } else { "String" };
        let unit = if kind == "array" {
            "element(s)"
        } else {
            "character(s)"
        };
        if measured == 0 {
            issues.push(
                json!({"code":"too_small","minimum":1,"type":kind,"inclusive":true,"exact":false,
                "message":format!("{noun} must contain at least 1 {unit}"),"path":path}),
            );
        } else if measured > maximum {
            issues.push(json!({"code":"too_big","maximum":maximum,"type":kind,"inclusive":true,"exact":false,
                "message":format!("{noun} must contain at most {maximum} {unit}"),"path":path}));
        }
    };
    length(json!(["names"]), names.len(), 8, "array");
    for (i, name) in names.iter().enumerate() {
        length(
            json!(["names", i]),
            name.encode_utf16().count(),
            512,
            "string",
        );
    }
    length(
        json!(["reason"]),
        reason.encode_utf16().count(),
        2000,
        "string",
    );
    if !issues.is_empty() {
        return Err(serde_json::to_string_pretty(&issues).unwrap());
    }
    let mut declarations = Vec::new();
    let mut missing = false;
    for name in &names {
        let (module, declaration) = catalog.find(name)?;
        let installed = catalog.installed(module);
        missing |= installed == "not-installed";
        declarations.push(json!({
            "name": declaration["name"],
            "file": module.file,
            "import": declaration["import"],
            "sourceDigest": module.sha256,
            "installation": installed}));
    }
    let mut result = json!({"schema":"theorem-os.library-request-result.v1","library":catalog.identity,"declarations":declarations});
    if missing {
        let payload = canonical(json!({
                "schema": "theorem-os.library-request.v1",
                "catalogDigest": catalog.identity["catalogDigest"],
                "problemReceiptDigest": context.problem_receipt_digest,
                "seedCommit": seed,
                "names": names,
                "reason": reason}));
        io::publish_request(worktree, &payload)?;
        result["status"] = json!("queued");
        result["requestDigest"] = json!(hash(&payload));
        result["nextStep"] = json!(
            "Save current proof work and RESEARCH.md, then return. The host validates the dependency closure and starts a new frozen continuation. Queued is not installation or proof acceptance."
        );
    } else {
        result["status"] = json!("already-installed")
    }
    Ok(result)
}
pub fn run(args: &[String]) -> Result<(), String> {
    let command = args.first().map_or("", String::as_str);
    if matches!(command, "" | "help" | "--help" | "-h")
        || args.iter().skip(1).any(|s| s == "--help")
    {
        println!(
            "{}",
            json!({
                "usage": "theorem-os library search|get|request --worktree DIR [options]",
                "search": "--query WORDS --goal LEAN_TYPE --limit 10",
                "get": "--name QUALIFIED_NAME [--offset 0 --max-bytes 16000]",
                "request": "--name QUALIFIED_NAME [--name NAME...] --reason TEXT",
                "authority": "Read-only pinned release search. Requests require host installation and independent Lean checks."})
        );
        return Ok(());
    }
    let (mut worktree, mut query, mut goal, mut reason) = ("", "", "", "");
    let (mut limit, mut offset, mut max) = (10., 0., 16000.);
    let mut names = Vec::new();
    let mut args = args.iter().skip(1).map(String::as_str);
    while let Some(flag) = args.next() {
        if flag == "--" && args.len() == 0 {
            break;
        }
        let (key, inline) = flag
            .split_once('=')
            .map_or((flag, None), |(k, v)| (k, Some(v)));
        if !matches!(
            key,
            "--worktree"
                | "--query"
                | "--goal"
                | "--reason"
                | "--limit"
                | "--offset"
                | "--max-bytes"
                | "--name"
        ) {
            return Err(format!("Unknown option '{key}'"));
        }
        let value = if let Some(v) = inline {
            v
        } else {
            let v = args
                .next()
                .ok_or_else(|| format!("Option '{key} <value>' argument missing"))?;
            if v.starts_with('-') && v != "-" {
                return Err(format!(
                    "Option '{key}' argument is ambiguous.\nDid you forget to specify the option argument for '{key}'?\nTo specify an option argument starting with a dash use '{key}=-XYZ'."
                ));
            }
            v
        };
        match key {
            "--worktree" => worktree = value,
            "--query" => query = value,
            "--goal" => goal = value,
            "--reason" => reason = value,
            "--limit" => limit = number(value),
            "--offset" => offset = number(value),
            "--max-bytes" => max = number(value),
            "--name" => names.push(value),
            _ => unreachable!(),
        }
    }
    if worktree.is_empty() {
        return Err("--worktree is required".into());
    }
    let worktree = io::resolve(Path::new(worktree))?;
    let catalog = Catalog::load(&worktree)?;
    let packet = match command {
        "get" if names.len() == 1 => get(&catalog, names[0], offset, max)?.to_string(),
        "request" if !names.is_empty() && !reason.is_empty() => {
            request(&catalog, &worktree, names, reason)?.to_string()
        }
        "search" => search::run(&catalog, query, goal, limit)?,
        _ => {
            return Err(
                "Use search, get --name NAME, or request --name NAME --reason TEXT.".into(),
            );
        }
    };
    println!("{packet}");
    Ok(())
}
