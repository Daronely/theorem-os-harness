//! Normalize cooperative plans before computing their advisory version.
mod decisions;
mod families;
mod goal_path;
mod graph;
mod patch;
mod routes;
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::sync::LazyLock;
use theoremos_lean::configuration::canonical_json;

type Result<T> = std::result::Result<T, Value>;
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn trim(v: &str) -> &str {
    v.trim_matches(theoremos_lean::declarations::whitespace)
}
fn nonempty(v: &Value) -> bool {
    !trim(s(v)).is_empty()
}
fn len(v: &str) -> usize {
    v.encode_utf16().count()
}
fn count(v: &Value) -> Option<u64> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=9007199254740991.0).contains(n))
        .map(|n| n as u64)
}
fn valid_id(v: &Value) -> bool {
    let id = s(v);
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn lean_name(v: &Value) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$")
            .unwrap()
    });
    NAME.is_match(s(v))
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(v) => !v.is_empty(),
        _ => true,
    }
}
fn has(v: &Value, k: &str) -> bool {
    v.get(k).is_some()
}
fn keys_only(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.keys().all(|k| keys.contains(&k.as_str())))
}
fn string_list(v: &Value) -> bool {
    v.as_array().is_some_and(|a| a.iter().all(Value::is_string))
}
fn omit_null(v: &Value) -> Value {
    if let Some(m) = v.as_object() {
        Value::Object(
            m.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        )
    } else {
        v.clone()
    }
}
fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&k| v.get(k).map(|x| (k.to_string(), x.clone())))
            .collect(),
    )
}
fn extend(v: &mut Value, other: Value) {
    if let Some(m) = other.as_object() {
        v.as_object_mut().unwrap().extend(m.clone());
    }
}
fn unique(v: &[Value]) -> Vec<Value> {
    let mut keys = HashSet::new();
    v.iter()
        .filter(|x| keys.insert(x.to_string()))
        .cloned()
        .collect()
}
pub fn failure(code: &str, path: impl AsRef<str>, message: impl AsRef<str>) -> Value {
    json!({"ok":false,"error":code,"issues":[{"path":path.as_ref(),"message":message.as_ref()}]})
}
pub fn exception(message: impl AsRef<str>) -> Value {
    let message = message.as_ref();
    let code = message
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .next()
        .filter(|p| p.starts_with("math_") && p.len() > 5)
        .unwrap_or("math_plan_tool_failed");
    failure(code, "$", message)
}
fn problem_error(code: &str, detail: Value, hint: &str) -> Value {
    let detail = omit_null(&detail);
    let prefix = detail["taskId"]
        .as_str()
        .map(|id| format!("tasks[{id}]"))
        .or_else(|| {
            detail["index"]
                .as_u64()
                .filter(|_| code.contains("group"))
                .map(|i| format!("groups[{i}]"))
        });
    let mut path = prefix.into_iter().collect::<Vec<_>>();
    if let Some(field) = detail["field"].as_str() {
        path.push(field.to_owned())
    }
    let path = if path.is_empty() {
        "$".into()
    } else {
        path.join(".")
    };
    let mut message = detail.to_string();
    if !hint.is_empty() {
        message.push_str(". ");
        message.push_str(hint)
    }
    failure(code, path, message)
}
fn same_target(task: &Value, target: &Value) -> bool {
    task["proofPath"] == target["proofPath"] && task["theoremName"] == target["theoremName"]
}
fn group(v: &Value) -> &str {
    v["groupId"].as_str().unwrap_or("main")
}
fn advisory(v: &Value) -> bool {
    matches!(s(&v["kind"]), "research" | "sketch")
}
fn leaf(v: &Value) -> &str {
    s(v).rsplit('.').next().unwrap_or("")
}

fn validate_inner(mut input: Value, context: &Value) -> Result<Value> {
    if !input.is_object() {
        return Err(failure(
            "math_plan_invalid",
            "$",
            "Supply one JSON object containing a complete plan or revision.",
        ));
    }
    patch::lift(&mut input)?;
    let retire = decisions::retire(&input)?;
    let progress = decisions::progress(&input)?;
    let checks = decisions::next_checks(&input)?;
    let research = input.get("researchDecisions").cloned();
    let goal = goal_path::apply(&mut input, &context["goalPath"], &context["base"])?;
    let patched = patch::is_patch(&input)?;
    if patched {
        input = patch::expand(&input, &context["base"])?;
    }
    let mut plan = graph::parse(&input, &context["problem"])?;
    graph::check_types(&plan, &context["base"])?;
    if patched {
        plan["fromPatch"] = true.into();
    }
    for (k, v) in [
        ("goalPathDecisions", goal),
        ("goalProgressDecision", progress),
        ("researchDecisions", research),
        ("nextCheckDecisions", checks),
        ("retireRoutes", retire),
    ] {
        if let Some(v) = v {
            plan[k] = v;
        }
    }
    let tasks = list(&plan["tasks"]).len();
    let groups = list(&plan["groups"]).len();
    let mut out = json!({"ok":true,"planVersion":format!("{:x}",Sha256::digest(canonical_json(&plan))),"summary":format!("Validated {tasks} tasks in {groups} groups."),"tasksCount":tasks,"groupsCount":groups,"retireRoutesCount":list(&plan["retireRoutes"]).len()});
    if let Some(v) = context["base"].get("version") {
        out["baseVersion"] = v.clone()
    }
    Ok(out)
}
pub fn validate(candidate: Value, context: &Value) -> Value {
    validate_inner(candidate, context).unwrap_or_else(|e| e)
}

/// Normalize the full task graph consumed by proposals outside a Lead revision.
pub fn parse_proposed_tasks(input: &Value, problem: &Value) -> Result<Value> {
    graph::parse(input, problem)
}
pub fn check_proposed_types(plan: &Value, base: &Value) -> Result<()> {
    graph::check_types(plan, base)
}

/// Check an individual archived alternative against the tasks present in the report.
pub fn recorded_route_valid(route: &Value, tasks: &[Value]) -> bool {
    let nodes: std::collections::HashMap<_, _> = tasks.iter().map(|t| (s(&t["id"]), t)).collect();
    let inputs = list(&route["prerequisiteTaskIds"])
        .iter()
        .chain([&route["closingTaskId"]]);
    if !inputs.into_iter().all(|id| {
        nodes.get(s(id)).is_some_and(|t| {
            t["kind"] == "lemma"
                && ["type", "theoremName", "proofPath"]
                    .iter()
                    .all(|k| nonempty(&t[k]))
                && trim(s(&t["type"])) != "FULL_CLOSED_LEAN_TYPE"
        })
    }) {
        return false;
    }
    let edges = tasks
        .iter()
        .map(|t| (s(&t["id"]), list(&t["dependsOn"]).iter().map(s).collect()))
        .collect();
    routes::parse(Some(&json!([route])), tasks, &nodes, edges).is_ok()
}
