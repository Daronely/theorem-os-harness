//! Replay the archived research publication's admission before including a finding in a shared catalog.
use super::*;
use crate::{knowledge::schema, terms::re, trim};

pub(super) fn group(task: &Value) -> &str {
    task["groupId"].as_str().unwrap_or("main")
}
pub(super) fn advisory(task: &Value) -> bool {
    matches!(task["kind"].as_str(), Some("research" | "sketch"))
}
fn visible(source: &Value, target: &Value) -> bool {
    group(source) == group(target) || target["sharing"] != "group"
}
fn notes(text: &str) -> Option<Value> {
    let text = trim(text);
    let blocks = re!(r"(?s)```([a-z-]+)\s*\n(.*?)\n```")
        .captures_iter(text)
        .collect::<Vec<_>>();
    let mut explicit = blocks.iter().filter(|b| &b[1] == "math-result");
    if let Some(block) = explicit.next() {
        return if explicit.next().is_none() {
            serde_json::from_str(&block[2]).ok()
        } else {
            None
        };
    }
    if re!(r"```math-[a-z-]+\s*\n").is_match(text) {
        return None;
    }
    if text.starts_with('{') {
        return serde_json::from_str(text).ok();
    }
    let keys = re!(
        r#""(?:summary|conclusion|taskId|taskDigest|mathematicalGap|lemmaRequests|remainingObligations|evidenceRefs|blockers|knowledgeUses|leanChecks)"\s*:"#
    );
    let mut legacy = blocks.iter().filter(|block| {
        matches!(&block[1], "json" | "math")
            && block[2].trim_start().starts_with('{')
            && match serde_json::from_str::<Value>(&block[2]) {
                Ok(value) => value
                    .as_object()
                    .is_some_and(|o| o.keys().any(|k| keys.is_match(&format!("{}:", json!(k))))),
                Err(_) => keys.is_match(&block[2]),
            }
    });
    if let Some(block) = legacy.next() {
        return if legacy.next().is_none() {
            serde_json::from_str(&block[2]).ok()
        } else {
            None
        };
    }
    (!text.is_empty()).then(|| json!({"summary":text}))
}
fn blocker_dependencies(task: &Value, nodes: &[&Value]) -> HashSet<String> {
    let index: HashMap<_, _> = nodes
        .iter()
        .filter_map(|n| Some((n["task"]["id"].as_str()?, *n)))
        .collect();
    let mut pending = arr(&task["dependsOn"]).to_vec();
    if let Some(node) = index.get(task["id"].as_str().unwrap_or(""))
        && let Some(route) = arr(&node["alternativeRoutes"])
            .iter()
            .find(|r| r["id"] == node["assignment"]["routeId"])
    {
        pending.extend_from_slice(arr(&route["prerequisiteTaskIds"]));
        pending.push(route["closingTaskId"].clone());
    }
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        let Some(id) = id.as_str() else { continue };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        if let Some(n) = index.get(id) {
            pending.extend_from_slice(arr(&n["task"]["dependsOn"]));
        }
    }
    seen
}
fn blockers(finding: &Value, task: &Value, records: &[&Value]) -> bool {
    let Some(rows) = finding.get("blockers") else {
        return true;
    };
    let Some(rows) = rows.as_array().filter(|r| r.len() <= 16) else {
        return false;
    };
    let cone = blocker_dependencies(task, records);
    rows.iter().all(|r| {
        [("mechanism", 500), ("scope", 2000)]
            .iter()
            .all(|(key, max)| {
                r[*key]
                    .as_str()
                    .is_some_and(|s| !trim(s).is_empty() && s.encode_utf16().count() <= *max)
            })
            && r.get("blockerId").is_none_or(|v| {
                v.as_str()
                    .is_some_and(|s| re!(r"^blocker_[a-f0-9]{24}$").is_match(s))
            })
            && r.get("evidenceRefs").is_none_or(|v| {
                v.as_array().is_some_and(|a| {
                    a.len() <= 32
                        && a.iter()
                            .all(|v| v.as_str().is_some_and(|s| s.encode_utf16().count() <= 2000))
                })
            })
            && r.get("reopenOn").is_none_or(|v| {
                v.as_array().is_some_and(|a| {
                    (1..=64).contains(&a.len())
                        && a.iter().all(|c| match c["kind"].as_str() {
                            Some("contract-changed" | "environment-changed") => true,
                            Some("dependency-checked") => {
                                c["taskId"].as_str().is_some_and(|id| cone.contains(id))
                            }
                            _ => false,
                        })
                })
            })
    })
}
fn references(finding: &Value, source: &Value, records: &[&Value]) -> bool {
    let Some(uses) = finding.get("sourceUses") else {
        return true;
    };
    let Some(uses) = schema::parse_root("sourceUses", uses) else {
        return false;
    };
    arr(&uses).iter().all(|item| {
        let consumer = &item["consumer"];
        records
            .iter()
            .map(|r| &r["task"])
            .find(|t| t["id"] == consumer["taskId"] && task_version(t) == consumer["taskDigest"])
            .is_some_and(|t| !advisory(t) && visible(source, t))
            && arr(&item["lemmaRequestIds"]).iter().all(|id| {
                arr(&finding["lemmaRequests"])
                    .iter()
                    .any(|r| r.get("id") == Some(id))
            })
    })
}
fn target_id<'a>(check: &'a Value, consumer: &'a Value, source: &'a Value) -> Option<&'a Value> {
    check.get("targetTaskId").or_else(|| {
        let execution = check.get("execution")?;
        Some(if execution["kind"] == "proof-search" {
            &execution["taskId"]
        } else if advisory(source) {
            &consumer["id"]
        } else {
            &source["id"]
        })
    })
}
fn gap_visible(delivery: &Value, records: &[&Value], viewer: &Value) -> bool {
    let scope = &delivery["mathematicalGapScope"];
    let gap = &delivery["mathematicalGap"];
    if !truthy(scope) || !truthy(gap) {
        return false;
    }
    let check = &gap["nextCheck"];
    if truthy(&check["execution"])
        && target_id(check, &scope["consumer"], &scope["source"]).is_none_or(|id| {
            records
                .iter()
                .find(|r| r["task"]["id"] == *id)
                .is_none_or(|r| !visible(viewer, &r["task"]))
        })
    {
        return false;
    }
    [&scope["source"], &scope["consumer"]].into_iter().all(|t| {
        visible(viewer, t)
            && records
                .iter()
                .map(|r| &r["task"])
                .filter(|r| r["id"] == t["id"])
                .all(|r| visible(viewer, r))
    })
}
fn gap_valid(gap: &Value, source: &Value, records: &[&Value], state: &Value) -> bool {
    let Some(consumer) = records.iter().map(|n| &n["task"]).find(|t| {
        t["kind"] == "goal"
            && t["id"] == gap["consumer"]["taskId"]
            && task_version(t) == gap["consumer"]["taskDigest"]
    }) else {
        return false;
    };
    if !visible(source, consumer) {
        return false;
    }
    let check = &gap["nextCheck"];
    let id = target_id(check, consumer, source);
    if let Some(id) = id {
        let Some(node) = records.iter().find(|n| n["task"]["id"] == *id) else {
            return false;
        };
        let target = &node["task"];
        if truthy(&node["nextCheckId"])
            || truthy(&node["capacityExploration"])
            || !visible(source, target)
        {
            return false;
        }
        if let Some(exec) = check.get("execution") {
            if !truthy(&target["proofPath"]) || !truthy(&target["theoremName"]) || advisory(target)
            {
                return false;
            }
            if exec["kind"] == "application" {
                if exec["context"]["file"] != target["proofPath"]
                    || exec["context"]["declaration"] != target["theoremName"]
                {
                    return false;
                }
            } else if exec["taskId"] != target["id"]
                || exec["taskDigest"] != task_version(target)
                || target["kind"] != "lemma"
                || target["declaration"] == "definition"
                || truthy(&target["conditional"])
                || target["type"].as_str().is_none_or(|t| trim(t).is_empty())
            {
                return false;
            }
        }
    }
    if let Some(previous) = gap.get("previousDeliveryId") {
        let prior = arr(&state["cooperation"]["deliveries"])
            .iter()
            .find(|d| d["id"] == *previous);
        if prior.is_none_or(|p| {
            p["mathematicalGapScope"]["consumer"]["id"] != consumer["id"]
                || p["mathematicalGapScope"]["problemReceiptDigest"]
                    != state["problem"]["receiptDigest"]
                || !gap_visible(p, records, source)
        }) {
            return false;
        }
    }
    super::routes::complete_dependencies(source, id, records)
}
fn admit(v: Value, source: &Value, records: &[&Value], state: &Value) -> Option<Value> {
    let object = v.as_object()?;
    let version = task_version(source);
    if object.get("taskId").is_some_and(|id| id != &source["id"])
        || object.get("taskDigest").is_some_and(|id| *id != version)
    {
        return None;
    }
    let mut finding =
        json!({"taskId":source["id"],"taskDigest":version,"conclusion":"inconclusive"});
    finding.as_object_mut()?.extend(object.clone());
    if finding["summary"]
        .as_str()
        .is_none_or(|s| trim(s).is_empty())
        || !matches!(
            finding["conclusion"].as_str(),
            Some("supporting" | "refuted" | "inconclusive")
        )
        || finding
            .get("statement")
            .is_some_and(|s| s.as_str().is_none_or(|s| trim(s).is_empty()))
        || ["premises", "remainingObligations"].iter().any(|key| {
            finding.get(*key).is_some_and(|v| {
                v.as_array()
                    .is_none_or(|a| a.iter().any(|v| !v.is_string()))
            })
        })
        || !blockers(&finding, source, records)
        || !references(&finding, source, records)
        || finding.get("checkOutcome").is_some()
    {
        return None;
    }
    if let Some(gap) = finding.get("mathematicalGap") {
        let gap = schema::parse_root("gap", gap)?;
        if !gap_valid(&gap, source, records, state) {
            return None;
        }
        finding["mathematicalGap"] = gap;
    }
    Some(finding)
}
pub(super) fn same(
    notes_text: &str,
    finding: &Value,
    source: &Value,
    records: &[&Value],
    state: &Value,
) -> bool {
    notes(notes_text)
        .and_then(|v| admit(v, source, records, state))
        .is_some_and(|recorded| admit(finding.clone(), source, records, state) == Some(recorded))
}
