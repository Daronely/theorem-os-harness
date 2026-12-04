//! One proof outline is explained in dependency order. A batch needs each auditor's approval.
use serde_json::{Value, json};

pub fn batches(units: &[(String, usize)], max_units: usize, max_bytes: usize) -> Value {
    let mut groups = Vec::new();
    let mut group = Vec::new();
    let mut bytes = 0;
    for (name, len) in units {
        if !group.is_empty() && (group.len() >= max_units || bytes + len > max_bytes) {
            groups.push(std::mem::take(&mut group));
            bytes = 0;
        }
        group.push(name);
        bytes += len;
    }
    groups.push(group);
    let count = groups.len();
    Value::Array(groups.into_iter().enumerate().map(|(index,declarations)|json!({"index":index,"count":count,"final":index+1==count,"declarations":declarations})).collect())
}

/// Role output has already passed its request-specific schema and quotation checks.
pub fn approved(audit: &Value) -> bool {
    audit["overview"]["verdict"] != "inconsistent"
        && audit["route"]["verdict"] != "inconsistent"
        && audit["sections"].as_array().is_some_and(|sections| {
            sections.iter().all(|section| {
                section["statement"]["verdict"] == "faithful"
                    && section["summary"]["verdict"] != "mismatch"
                    && section["omissions"].as_array().is_some_and(Vec::is_empty)
                    && section["steps"].as_array().is_some_and(|steps| {
                        steps.iter().all(|step| {
                            step["verdict"] == "justified" && step["goals"] != "inconsistent"
                        })
                    })
            })
        })
}

fn s(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn normalize(value: &Value) -> String {
    s(value)
        .split(theoremos_lean::declarations::whitespace)
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn blank(value: &Value) -> bool {
    s(value)
        .trim_matches(theoremos_lean::declarations::whitespace)
        .is_empty()
}

/// Check the auditor addressed this exact writer output and the goals Lean actually recorded.
pub fn audit_rejections(input: &Value, output: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    if output["inputDigest"] != input["inputDigest"] {
        problems.push("inputDigest must equal INPUT.inputDigest".into())
    }
    let explained = list(&input["explanation"]["sections"]);
    let sections = list(&output["sections"]);
    if !sections
        .iter()
        .map(|s| &s["declaration"])
        .eq(explained.iter().map(|s| &s["declaration"]))
    {
        problems.push("sections must review exactly the explained declarations, in order".into());
        return problems;
    }
    for (i, section) in sections.iter().enumerate() {
        let name = s(&section["declaration"]);
        let count = list(&explained[i]["proof"]).len();
        let steps = list(&section["steps"]);
        if steps.len() != count {
            problems.push(format!(
                "{name}: steps must have one verdict per explained step ({count})"
            ));
        }
        let statement = &section["statement"];
        if statement["verdict"] != "faithful" && blank(&statement["explanation"]) {
            problems.push(format!(
                "{name}: a {} statement verdict needs an explanation",
                s(&statement["verdict"])
            ))
        }
        if section["summary"]["verdict"] == "mismatch" && blank(&section["summary"]["explanation"])
        {
            problems.push(format!(
                "{name}: a mismatch summary verdict needs an explanation"
            ))
        }
        for (index, step) in steps.iter().enumerate() {
            let place = format!("{name} step {}", index + 1);
            if step["verdict"] != "justified" && blank(&step["explanation"]) {
                problems.push(format!(
                    "{place}: a {} verdict needs an explanation",
                    s(&step["verdict"])
                ))
            }
            if !input["stepGoals"].is_null() && step.get("goals").is_some() {
                let missing = input["stepGoals"][i]["steps"][index].is_null();
                if (step["goals"] == "unrecorded") != missing {
                    problems.push(format!(
                        "{place}: goals must be {}",
                        if missing {
                            "unrecorded"
                        } else {
                            "consistent or inconsistent"
                        }
                    ));
                }
                if step["goals"] == "inconsistent" && blank(&step["explanation"]) {
                    problems.push(format!("{place}: inconsistent goals need an explanation"))
                }
            }
        }
        let source = normalize(&input["units"][i]["source"]);
        for omitted in list(&section["omissions"]) {
            let quote = normalize(&omitted["lean"]);
            if quote.is_empty() || !source.contains(&quote) {
                let excerpt: Vec<u16> = s(&omitted["lean"]).encode_utf16().take(200).collect();
                problems.push(format!(
                    "{name}: omission lean is not verbatim text of this declaration: {}",
                    String::from_utf16_lossy(&excerpt)
                ));
            }
        }
    }
    for key in ["overview", "route"] {
        let Some(verdict) = output.get(key) else {
            continue;
        };
        let absent = input["explanation"][key].is_null();
        if (verdict["verdict"] == "absent") != absent {
            problems.push(format!(
                "{key} verdict must be {}",
                if absent {
                    "absent"
                } else {
                    "consistent or inconsistent"
                }
            ));
        }
        if verdict["verdict"] == "inconsistent" && blank(&verdict["explanation"]) {
            problems.push(format!(
                "an inconsistent {key} verdict needs an explanation"
            ));
        }
    }
    problems
}

fn formulas(mut prose: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !prose.is_empty() {
        if let Some(rest) = prose.strip_prefix(r"\$") {
            prose = rest;
            continue;
        }
        if prose.starts_with('`') {
            let n = prose.bytes().take_while(|&b| b == b'`').count();
            let (fence, rest) = prose.split_at(n);
            prose = rest.find(fence).map_or(rest, |close| &rest[(close + n)..]);
            continue;
        }
        if let Some(rest) = prose.strip_prefix("**")
            && let Some(close) = rest.find("**").filter(|&close| close > 0)
        {
            out.extend(formulas(&rest[..close]));
            prose = &rest[close + 2..];
            continue;
        }
        if let Some((body, end)) = [("$$", "$$"), (r"\[", r"\]"), (r"\(", r"\)"), ("$", "$")]
            .into_iter()
            .find_map(|(start, end)| Some((prose.strip_prefix(start)?, end)))
        {
            let mut escaped = false;
            if let Some((close, _)) = body
                .char_indices()
                .find(|&(at, ch)| {
                    if std::mem::take(&mut escaped) {
                        return false;
                    }
                    escaped = ch == '\\';
                    body[at..].starts_with(end)
                })
                .filter(|(close, _)| *close > 0)
            {
                out.push(&body[..close]);
                prose = &body[close + end.len()..];
                continue;
            }
        }
        prose = &prose[prose.chars().next().unwrap().len_utf8()..];
    }
    out
}
pub(super) fn formula_rejections(input: &Value, output: &Value) -> Vec<String> {
    use std::collections::HashSet;
    fn names(name: &str) -> impl Iterator<Item = &str> {
        [name, name.rsplit('.').next().unwrap_or(name)]
            .into_iter()
            .filter(|name| name.contains(['.', '_']))
    }
    let units = list(&input["units"]);
    let known: Vec<HashSet<_>> = units
        .iter()
        .map(|unit| {
            std::iter::once(&unit["declaration"])
                .chain(
                    [
                        "statementDependencies",
                        "proofDependencies",
                        "citableLibrary",
                    ]
                    .into_iter()
                    .flat_map(|key| list(&unit[key])),
                )
                .flat_map(|v| names(s(v)))
                .collect()
        })
        .collect();
    let all = known.iter().flatten().copied().collect::<HashSet<_>>();
    let mut problems = Vec::new();
    let mut check = |where_: &str, text: &Value, known: &HashSet<_>| {
        let pattern = crate::terms::re!(r"[\p{L}_][\p{L}\p{N}_'.]*");
        for formula in formulas(s(text)) {
            let mut seen = HashSet::new();
            let found = pattern
                .find_iter(formula)
                .map(|m| m.as_str().trim_end_matches('.'))
                .filter(|name| known.contains(name) && seen.insert(*name))
                .collect::<Vec<_>>();
            if !found.is_empty() {
                problems.push(format!(
                    "{where_}: write the Lean name {} as `code`, outside the formula: {}",
                    found.join(", "),
                    formula.chars().take(200).collect::<String>()
                ));
            }
        }
    };
    for (index, section) in list(&output["sections"]).iter().enumerate() {
        let declaration = s(&section["declaration"]);
        for key in ["title", "statement", "summary"] {
            check(
                &format!("{declaration} {key}"),
                &section[key],
                &known[index],
            );
        }
        for (step, item) in list(&section["proof"]).iter().enumerate() {
            let names = known[index]
                .iter()
                .copied()
                .chain(list(&item["uses"]).iter().flat_map(|n| names(s(n))))
                .collect();
            check(
                &format!("{declaration} step {}", step + 1),
                &item["text"],
                &names,
            );
        }
    }
    check("overview", &output["overview"], &all);
    for (index, step) in list(&output["route"]).iter().enumerate() {
        let names = all
            .iter()
            .copied()
            .chain(list(&step["declarations"]).iter().flat_map(|n| names(s(n))))
            .collect();
        check(&format!("route step {}", index + 1), &step["claim"], &names);
    }
    problems
}

pub fn audit_feedback(audits: &[Value]) -> Vec<String> {
    let mut lines = Vec::new();
    for audit in audits {
        let id = s(&audit["auditorId"]);
        let output = &audit["output"];
        let mut append = |label: &str, verdict: &str, explanation: &Value| {
            lines.push(format!("{id}, {label} {verdict}: {}", s(explanation)));
        };
        for section in list(&output["sections"]) {
            let declaration = s(&section["declaration"]);
            if section["statement"]["verdict"] != "faithful" {
                append(
                    &format!("{declaration}, statement"),
                    s(&section["statement"]["verdict"]),
                    &section["statement"]["explanation"],
                );
            }
            if section["summary"]["verdict"] == "mismatch" {
                append(
                    &format!("{declaration}, summary"),
                    "mismatch",
                    &section["summary"]["explanation"],
                );
            }
            for (index, step) in list(&section["steps"]).iter().enumerate() {
                let verdict = s(&step["verdict"]);
                if verdict != "justified" || step["goals"] == "inconsistent" {
                    let finding = match (verdict, step["goals"] == "inconsistent") {
                        ("justified", true) => "goals inconsistent".into(),
                        (v, true) => format!("{v}, goals inconsistent"),
                        (v, false) => v.to_owned(),
                    };
                    append(
                        &format!("{declaration}, step {}", index + 1),
                        &finding,
                        &step["explanation"],
                    );
                }
            }
            for omission in list(&section["omissions"]) {
                let lean = s(&omission["lean"]).chars().take(400).collect::<String>();
                append(
                    &format!("{declaration}, unexplained Lean"),
                    &json!(lean).to_string(),
                    &omission["explanation"],
                );
            }
        }
        for key in ["overview", "route"] {
            if output[key]["verdict"] == "inconsistent" {
                append(key, "inconsistent", &output[key]["explanation"]);
            }
        }
    }
    lines
}
