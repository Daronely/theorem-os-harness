#[cfg(target_arch = "wasm32")]
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
struct Input {
    id: String,
    title: String,
    locale: String,
    goal: Value,
    tasks: Vec<Value>,
    records: Vec<Value>,
    outcome: Option<Value>,
    partial: Option<bool>,
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn build_solution_route(input: &str) -> Result<String, JsValue> {
    let input: Input =
        serde_json::from_str(input).map_err(|error| JsValue::from_str(&error.to_string()))?;
    Ok(build_recorded_route(
        input.id,
        &input.title,
        &input.locale,
        input.goal,
        input.tasks,
        input.records,
        input.outcome,
        input.partial.unwrap_or_default(),
    )
    .to_string())
}

/// Keep task dependencies separate from chronological records in each evidence lane.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_recorded_route(
    id: String,
    title: &str,
    locale: &str,
    goal: Value,
    tasks: Vec<Value>,
    records: Vec<Value>,
    outcome: Option<Value>,
    partial: bool,
) -> Value {
    let node_id = |node: &Value| node["id"].as_str().unwrap_or_default().to_owned();
    let initial = node_id(&goal);
    let known: HashSet<_> = std::iter::once(&goal)
        .chain(&tasks)
        .chain(&records)
        .chain(outcome.iter())
        .map(node_id)
        .collect();
    let mut edges = Vec::new();
    let mut seen = HashSet::new();
    let mut connect = |from: &str, to: &str, kind: &str| {
        if from != to
            && known.contains(from)
            && known.contains(to)
            && seen.insert((from.to_owned(), to.to_owned(), kind.to_owned()))
        {
            edges.push(json!({ "from": from, "to": to, "kind": kind }));
        }
    };
    let mut consumed = HashSet::new();
    for task in &tasks {
        let task_id = node_id(task);
        let dependencies: Vec<_> = task["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        consumed.extend(dependencies.iter().copied());
        if !dependencies.iter().any(|&dep| known.contains(dep)) {
            connect(&initial, &task_id, "sequence");
        }
        for dep in dependencies {
            connect(dep, &task_id, "dependency");
        }
    }
    let mut lanes: Vec<(&str, Vec<&Value>)> = Vec::new();
    for record in &records {
        let owner = record["parentId"]
            .as_str()
            .filter(|owner| known.contains(*owner))
            .unwrap_or(&initial);
        if let Some((_, lane)) = lanes.iter_mut().find(|(id, _)| *id == owner) {
            lane.push(record);
        } else {
            lanes.push((owner, vec![record]));
        }
        connect(
            owner,
            &node_id(record),
            if record["kind"] == "decision" {
                "decision"
            } else {
                "evidence"
            },
        );
    }
    for (_, lane) in &mut lanes {
        lane.sort_by(|a, b| {
            a["at"]
                .as_str()
                .unwrap_or_default()
                .cmp(b["at"].as_str().unwrap_or_default())
        });
        for pair in lane.windows(2) {
            connect(&node_id(pair[0]), &node_id(pair[1]), "sequence");
        }
    }
    if let Some(outcome) = &outcome {
        let outcome_id = node_id(outcome);
        let mut has_leaf = false;
        for task in &tasks {
            let task_id = node_id(task);
            if !consumed.contains(task_id.as_str()) {
                connect(&task_id, &outcome_id, "integration");
                has_leaf = true;
            }
        }
        if !has_leaf {
            connect(&initial, &outcome_id, "sequence");
        }
        for record in &records {
            if !record["parentId"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
                && matches!(
                    record["kind"].as_str(),
                    Some("proof" | "review" | "acceptance")
                )
            {
                connect(&node_id(record), &outcome_id, "evidence");
            }
        }
    }
    let tasks = tasks.into_iter().map(|mut node| {
        if let Some(fields) = node.as_object_mut() {
            fields.remove("dependencies");
        }
        node
    });
    let nodes: Vec<_> = std::iter::once(goal)
        .chain(tasks)
        .chain(records)
        .chain(outcome)
        .collect();
    let mut route = json!({
        "schema": "theoremos.solution-route.v1", "id": id, "title": title, "locale": locale,
        "basis": "recorded", "nodes": nodes, "edges": edges, "initial": initial,
    });
    if partial {
        route["partial"] = true.into();
    }
    route
}
