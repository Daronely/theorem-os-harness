//! Compare declarations spelled in the proof-erased source with the frozen library names.
use super::*;
use regex::Regex;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::LazyLock,
};

const COMPONENT: &str = r"[\p{L}_][\p{L}\p{N}_'!?⁰-ₜᵢ-ᵪ]*";
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!(r"^{COMPONENT}$")).unwrap());
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"{COMPONENT}(?:\.{COMPONENT})*")).unwrap());
static STRIPPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"/-(?s:.*?)-/|--[^\n]*|"(?:[^"\\]|\\.)*""#).unwrap());
static SCOPES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*(open|namespace)\b([^\n]*)").unwrap());
static OPEN_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\([^)]*\)").unwrap());
static SCOPE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}_]").unwrap());

pub(super) fn instruction(request: &Value, instructions: &mut String) {
    if let Some(config) = request.get("compatibility") {
        instructions.push_str(&format!(
            "\nThe candidate also needs to compile in the older pinned library ({}). The host checks the declarations you write against that library. Prefer names that exist in both releases.",
            config["provenance"].as_str().unwrap()
        ));
    }
}

fn plain_name(mut name: &Value) -> Option<String> {
    let mut parts = Vec::new();
    while !name.is_null() {
        let part = name[2].as_str()?;
        if name[0] != "str" || part.starts_with('_') || !NAME.is_match(part) {
            return None;
        }
        parts.push(part);
        name = &name[1];
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some(parts.join("."))
}

fn constants(expr: &Value, out: &mut BTreeSet<String>) {
    let mut stack = vec![expr];
    while let Some(expr) = stack.pop() {
        match expr[0].as_str() {
            Some("const") => {
                if let Some(name) = plain_name(&expr[1]) {
                    out.insert(name);
                }
            }
            Some("app") => stack.extend([&expr[1], &expr[2]]),
            Some("lam" | "forall") => stack.extend([&expr[2], &expr[3]]),
            Some("let") => stack.extend([&expr[2], &expr[3], &expr[4]]),
            Some("projection") => stack.push(&expr[3]),
            _ => {}
        }
    }
}

fn suffixes(name: &str) -> impl Iterator<Item = &str> {
    std::iter::once(name).chain(name.match_indices('.').map(|(i, _)| &name[i + 1..]))
}

fn missing(source: &str, targets: &[Value], available: &HashSet<&str>) -> Result<Vec<String>> {
    let mut referenced = BTreeSet::new();
    let mut local = HashSet::new();
    for target in targets {
        local.extend(target["name"].as_str());
        let semantic = target["context"]
            .get("semantic")
            .ok_or("formalization_compatibility_requires_semantic_context")?;
        constants(&semantic["kernelType"], &mut referenced);
        for entry in semantic["localMeaningClosure"].as_array().unwrap() {
            local.extend(entry["name"].as_str());
            constants(&entry["type"], &mut referenced);
            if let Some(value) = entry.get("value") {
                constants(value, &mut referenced);
            }
        }
    }

    let stripped = STRIPPED.replace_all(source, " ");
    let mut written = HashMap::<&str, HashSet<&str>>::new();
    for token in TOKEN.find_iter(&stripped).map(|item| item.as_str()) {
        for suffix in suffixes(token) {
            written.entry(suffix).or_default().insert(token);
        }
    }
    let mut namespaces = HashSet::new();
    for scope in SCOPES.captures_iter(source) {
        for word in OPEN_LIST.replace_all(&scope[2], " ").split_whitespace() {
            if matches!(word, "hiding" | "renaming" | "in" | "from") {
                break;
            }
            if word == "scoped" || !SCOPE_WORD.is_match(word) {
                continue;
            }
            if &scope[1] == "namespace" {
                namespaces.extend(word.match_indices('.').map(|(i, _)| word[..i].to_owned()));
            }
            namespaces.insert(word.to_owned());
        }
    }
    let resolves = |token: &&str| {
        available.contains(token)
            || namespaces
                .iter()
                .any(|namespace| available.contains(format!("{namespace}.{token}").as_str()))
    };
    Ok(referenced
        .into_iter()
        .filter(|name| {
            if local.contains(name.as_str()) || available.contains(name.as_str()) {
                return false;
            }
            let mut tokens = suffixes(name)
                .filter_map(|part| written.get(part))
                .flatten()
                .peekable();
            tokens.peek().is_some() && !tokens.any(resolves)
        })
        .collect())
}

pub(super) fn check(directory: &Path, config: &Value, snapshot: &Value) -> Result<()> {
    let raw = io::text(&directory.join("compatibility-names.txt"), 64 << 20)?;
    let names = raw
        .split('\n')
        .filter(|line| !line.is_empty())
        .collect::<HashSet<_>>();
    if config["namesSha256"] != hash(&raw)
        || config["namesCount"].as_f64() != Some(names.len() as f64)
    {
        return Err("formalization_compatibility_names_changed".into());
    }
    let missing = missing(
        snapshot["source"].as_str().unwrap(),
        snapshot["targets"].as_array().unwrap(),
        &names,
    )?;
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "formalization_compatibility_names_unavailable: {}\nThese declarations do not exist in the pinned evaluation library ({}). Keep the same mathematics. You can use an older name, use a short name under an open namespace that resolves in both releases, or use a definition that unfolds to the same predicate.",
        missing.join(", "),
        config["provenance"].as_str().unwrap()
    ))
}
