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
