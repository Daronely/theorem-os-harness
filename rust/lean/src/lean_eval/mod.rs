//! Bind the public Lean-Eval declarations to the pinned challenge and submission template.
pub mod history;
use crate::declarations::{self, Mode, Region, whitespace};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

type Result<T> = std::result::Result<T, String>;

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .as_str()
        .map(|v| v.trim_matches(whitespace))
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{field} must be a non-empty string."))
}

fn strings<'a>(value: Option<&'a Value>, field: &str) -> Result<Vec<&'a str>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let list = value
        .as_array()
        .ok_or_else(|| format!("{field} must be an array of strings."))?;
    let values: Vec<_> = list
        .iter()
        .enumerate()
        .map(|(i, item)| text(item, &format!("{field}[{i}]")))
        .collect::<Result<_>>()?;
    if values.iter().collect::<HashSet<_>>().len() != values.len() {
        return Err(format!("{field} must not contain duplicates."));
    }
    Ok(values)
}

fn object(raw: &str, name: &str) -> Result<Value> {
    let value: Value =
        serde_json::from_str(raw).map_err(|_| format!("LeanEval {name} is not valid JSON."))?;
    if !value.is_object() {
        return Err(format!("LeanEval {name} must contain an object."));
    }
    Ok(value)
}

fn basename(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

fn header<'a>(regions: &'a [Region<'_>], name: &str) -> Option<&'a str> {
    regions
        .iter()
        .find(|r| r.name == name || basename(r.name) == basename(name))
        .map(|r| r.declaration_type.as_str())
}

fn check_submission(template: &str, holes: &[&str]) -> Result<()> {
    static BEGIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*namespace\s+Submission(?-u:\b)").unwrap());
    static END: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)^\s*end\s+Submission(?-u:\b)").unwrap());
    let cleaned = declarations::masked(template);
    if !BEGIN.is_match(&cleaned) || !END.is_match(&cleaned) {
        return Err("LeanEval submission namespace must be Submission".into());
    }
    let regions = declarations::scan(&cleaned, Mode::Named);
    let names = declarations::qualified_names(&cleaned, &regions);
    let outside: Vec<_> = names
        .iter()
        .filter(|name| !name.starts_with("Submission."))
        .map(|name| basename(name))
        .collect();
    if !outside.is_empty() {
        return Err(format!(
            "LeanEval submission contains declarations outside the allowed Submission namespace: {}",
            outside.join(", ")
        ));
    }
    let expected = |name: &str| {
        if name.starts_with("Submission.") {
            name.to_owned()
        } else {
            format!("Submission.{name}")
        }
    };
    let missing: Vec<_> = holes
        .iter()
        .copied()
        .filter(|hole| {
            let path = expected(hole);
            let flat = format!("Submission.{}", basename(hole));
            !names.iter().any(|name| name == &path || name == &flat)
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "LeanEval submission is missing configured holes: {}",
            missing.join(", ")
        ));
    }
    let duplicate: Vec<_> = holes
        .iter()
        .map(|hole| expected(hole))
        .filter(|path| names.iter().filter(|name| *name == path).count() > 1)
        .collect();
    if !duplicate.is_empty() {
        return Err(format!(
            "LeanEval submission declares configured holes more than once: {}",
            duplicate.join(", ")
        ));
    }
    Ok(())
}

pub fn public_obligations(
    id: &str,
    config: &str,
    metadata: &str,
    challenge: &str,
    template: &str,
    lakefile: &str,
    toolchain: &str,
) -> Result<Value> {
    let config = object(config, "config.json")?;
    let challenge_module = text(&config["challenge_module"], "config.challenge_module")?;
    let solution_module = text(&config["solution_module"], "config.solution_module")?;
    if challenge_module != "Challenge" || solution_module != "Solution" {
        return Err(
            "LeanEval config must compare the trusted Challenge and Solution modules.".into(),
        );
    }
    let theorems = strings(config.get("theorem_names"), "config.theorem_names")?;
    let definitions = strings(config.get("definition_names"), "config.definition_names")?;
    let configured: Vec<_> = theorems.iter().chain(&definitions).copied().collect();
    if configured.is_empty() || configured.iter().collect::<HashSet<_>>().len() != configured.len()
    {
        return Err(
            "LeanEval config must name at least one unique theorem or definition hole.".into(),
        );
    }
    if configured
        .iter()
        .map(|name| basename(name))
        .collect::<HashSet<_>>()
        .len()
        != configured.len()
    {
        return Err("LeanEval config hole names must have unique local basenames.".into());
    }
    let mut axioms = strings(config.get("permitted_axioms"), "config.permitted_axioms")?;
    axioms.sort_unstable();
    if axioms != ["Classical.choice", "Quot.sound", "propext"] {
        return Err("LeanEval config permitted_axioms does not match the benchmark foundational-axiom policy.".into());
    }
    config["enable_nanoda"]
        .as_bool()
        .ok_or("config.enable_nanoda must be a boolean.")?;
    let metadata = object(metadata, "holes.json")?;
    if text(&metadata["id"], "holes.id")? != id {
        return Err("LeanEval holes.json id must match the problem id.".into());
    }
    text(&metadata["module"], "holes.module")?;
    let rows = metadata["holes"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("LeanEval holes.json must contain at least one hole.")?;
    let mut holes = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let field = format!("holes.holes[{i}]");
        if !row.is_object() {
            return Err(format!("{field} must be an object."));
        }
        let name = text(&row["name"], &format!("{field}.name"))?;
        let local = text(&row["basename"], &format!("{field}.basename"))?;
        let kind = text(&row["kind"], &format!("{field}.kind"))?;
        if !matches!(kind, "theorem" | "def") {
            return Err(format!("{field}.kind must be theorem or def."));
        }
        if basename(name) != local {
            return Err(format!("{field} name and basename do not match."));
        }
        holes.push((
            name,
            local,
            kind,
            text(&row["body"], &format!("{field}.body"))?,
        ));
    }
    if holes.iter().map(|row| row.0).collect::<HashSet<_>>().len() != holes.len() {
        return Err("LeanEval holes.json must not contain duplicate hole names.".into());
    }
    let by_identity: HashMap<_, _> = theorems
        .into_iter()
        .map(|n| (("theorem", basename(n)), n))
        .chain(definitions.into_iter().map(|n| (("def", basename(n)), n)))
        .collect();
    let identities: HashSet<_> = holes.iter().map(|row| (row.2, row.1)).collect();
    if by_identity.len() != holes.len()
        || identities.len() != holes.len()
        || !identities.iter().all(|i| by_identity.contains_key(i))
    {
        return Err("LeanEval config hole identities do not match holes.json.".into());
    }
    let challenge = declarations::scan(challenge, Mode::Named);
    let submission = declarations::scan(template, Mode::Named);
    let mut obligations = Vec::new();
    for (name, local, kind, body) in holes {
        let configured_name = by_identity[&(kind, local)];
        let body = declarations::scan(body, Mode::Named);
        let signature = header(&body, local).filter(|s| Some(*s) == header(&challenge, configured_name) && Some(*s) == header(&submission, configured_name))
            .ok_or_else(|| format!("LeanEval hole declaration does not match config, Challenge, and Submission: {configured_name}"))?;
        obligations.push(json!({"name":name, "kind":kind, "declarationHash":format!("{:x}",Sha256::digest(signature))}));
    }
    check_submission(template, &configured)?;
    let lake: Value =
        toml::from_str(lakefile).map_err(|_| "LeanEval lakefile.toml is not valid TOML.")?;
    if text(&lake["name"], "lakefile.name")? != id {
        return Err("LeanEval lakefile package name must match the problem id.".into());
    }
    if text(&lake["testDriver"], "lakefile.testDriver")? != "workspace_test" {
        return Err("LeanEval lakefile must use workspace_test as its test driver.".into());
    }
    let targets = strings(lake.get("defaultTargets"), "lakefile.defaultTargets")?;
    for required in ["Challenge", "Solution", "Submission"] {
        if !targets.contains(&required) {
            return Err(format!(
                "LeanEval lakefile defaultTargets must include {required}."
            ));
        }
    }
    if toolchain.trim_matches(whitespace).is_empty() {
        return Err("lean-toolchain must be a non-empty string.".into());
    }
    Ok(json!({"holeNames":configured, "publicObligations":obligations}))
}
