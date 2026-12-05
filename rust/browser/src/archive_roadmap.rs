mod labels;
mod layout;
mod markup;

use crate::archive_markup::text;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    phase: String,
    result_status: Option<String>,
    finished_at: Option<String>,
    tasks: Vec<Task>,
    events: Vec<Event>,
    #[serde(default)]
    checks: Vec<Check>,
    #[serde(default)]
    deliveries: Vec<Delivery>,
    review: Option<Review>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    status: String,
    dependencies: Vec<String>,
    theorem: Option<String>,
    #[serde(default)]
    objective: String,
}

#[derive(Deserialize)]
struct Event {
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    at: String,
    status: String,
    task_id: Option<String>,
    scope: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    id: String,
    at: String,
    status: String,
    task_id: Option<String>,
    kind: String,
}

#[derive(Deserialize)]
struct Review {
    status: Option<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(crate) enum NodeKind {
    Problem,
    Plan,
    Task,
    Check,
    Review,
    Acceptance,
    End,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Node {
    pub(crate) id: String,
    pub(crate) kind: NodeKind,
    pub(crate) title: String,
    pub(crate) status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) step_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<String>,
    pub(crate) check_ids: Vec<String>,
    pub(crate) delivery_ids: Vec<String>,
}

impl Node {
    fn new(id: &str, kind: NodeKind, title: &str) -> Self {
        Self {
            id: id.into(),
            kind,
            title: title.into(),
            status: String::new(),
            task_id: None,
            step_id: None,
            at: None,
            check_ids: Vec::new(),
            delivery_ids: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum EdgeKind {
    Dependency,
    Flow,
}

#[derive(Serialize, Deserialize)]
struct Edge {
    from: String,
    to: String,
    kind: EdgeKind,
}

impl Edge {
    fn flow(from: &str, to: &str) -> Self {
        Self {
            from: from.into(),
            to: to.into(),
            kind: EdgeKind::Flow,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Model {
    pub(crate) nodes: Vec<Node>,
    edges: Vec<Edge>,
}

fn build(run: &Run, accepted: bool, english: bool) -> Model {
    let known: HashSet<_> = run.tasks.iter().map(|task| task.id.as_str()).collect();
    let mut problem = Node::new(
        "problem",
        NodeKind::Problem,
        text(english, "原题", "Original problem"),
    );
    // Records outlive plan revisions. Keep their original identities on the problem.
    problem.check_ids = run
        .checks
        .iter()
        .filter(|check| {
            check.scope == "task" && !known.contains(check.task_id.as_deref().unwrap_or_default())
        })
        .map(|check| check.id.clone())
        .collect();
    problem.delivery_ids = run
        .deliveries
        .iter()
        .filter(|delivery| {
            delivery.kind != "review"
                && !known.contains(delivery.task_id.as_deref().unwrap_or_default())
        })
        .map(|delivery| delivery.id.clone())
        .collect();
    let mut nodes = vec![problem];
    let mut edges = Vec::new();

    let start = if let Some(index) = run
        .events
        .iter()
        .rposition(|event| event.kind == "plan-edit")
    {
        let mut plan = Node::new(
            "plan",
            NodeKind::Plan,
            text(english, "拆分与调整", "Plan and revisions"),
        );
        plan.step_id = Some(format!("event:{index}"));
        nodes.push(plan);
        edges.push(Edge::flow("problem", "plan"));
        "plan"
    } else {
        "problem"
    };

    for task in &run.tasks {
        let id = format!("task:{}", task.id);
        let title = labels::label(&task.id, task.theorem.as_deref(), &task.objective, english);
        let mut node = Node::new(&id, NodeKind::Task, &title);
        node.task_id = Some(task.id.clone());
        node.status = task.status.clone();
        let mut evidence = Vec::new();
        for check in run
            .checks
            .iter()
            .filter(|check| check.scope == "task" && check.task_id.as_deref() == Some(&task.id))
        {
            node.check_ids.push(check.id.clone());
            evidence.push((&check.at, "check", &check.id));
        }
        for delivery in run
            .deliveries
            .iter()
            .filter(|delivery| delivery.task_id.as_deref() == Some(&task.id))
        {
            node.delivery_ids.push(delivery.id.clone());
            evidence.push((&delivery.at, "delivery", &delivery.id));
        }
        node.step_id = evidence
            .into_iter()
            .max_by(|a, b| a.0.cmp(b.0))
            .map(|(_, kind, id)| format!("{kind}:{id}"));
        nodes.push(node);
        let before = edges.len();
        for dependency in task
            .dependencies
            .iter()
            .filter(|dependency| known.contains(dependency.as_str()))
        {
            edges.push(Edge {
                from: format!("task:{dependency}"),
                to: id.clone(),
                kind: EdgeKind::Dependency,
            });
        }
        if edges.len() == before {
            edges.push(Edge::flow(start, &id));
        }
    }

    let mut milestones = Vec::new();
    let mut checks: Vec<_> = run
        .checks
        .iter()
        .filter(|check| check.scope == "original")
        .collect();
    checks.sort_by(|a, b| a.at.cmp(&b.at));
    if let Some(last) = checks.last() {
        let mut node = Node::new(
            "original",
            NodeKind::Check,
            text(english, "完整原题检查", "Check the original problem"),
        );
        node.at = Some(last.at.clone());
        node.status = last.status.clone();
        node.step_id = Some(format!("check:{}", last.id));
        node.check_ids = checks.into_iter().map(|check| check.id.clone()).collect();
        milestones.push(node);
    }
    let mut reviews: Vec<_> = run
        .deliveries
        .iter()
        .filter(|delivery| delivery.kind == "review")
        .collect();
    reviews.sort_by(|a, b| a.at.cmp(&b.at));
    if !reviews.is_empty() || run.review.is_some() {
        let mut node = Node::new(
            "review",
            NodeKind::Review,
            text(english, "审阅与修订", "Review and revisions"),
        );
        let last = reviews.last();
        node.at = Some(
            last.map(|review| &review.at)
                .or(run.finished_at.as_ref())
                .cloned()
                .unwrap_or_default(),
        );
        node.status = run
            .review
            .as_ref()
            .and_then(|review| review.status.as_ref())
            .or(last.map(|review| &review.status))
            .cloned()
            .unwrap_or_default();
        node.step_id = last.map(|review| format!("delivery:{}", review.id));
        node.delivery_ids = reviews
            .into_iter()
            .map(|review| review.id.clone())
            .collect();
        milestones.push(node);
    }
    milestones.sort_by(|a, b| a.at.cmp(&b.at));

    let ending = if accepted {
        let mut node = Node::new(
            "acceptance",
            NodeKind::Acceptance,
            text(english, "完整原题通过", "Original problem accepted"),
        );
        node.status = "evaluated_passed".into();
        node.step_id = Some("acceptance".into());
        node
    } else {
        let mut node = Node::new(
            "end",
            NodeKind::End,
            text(english, "本轮结果", "Run outcome"),
        );
        node.status = run.result_status.as_ref().unwrap_or(&run.phase).clone();
        node.step_id = run
            .finished_at
            .as_ref()
            .filter(|at| !at.is_empty())
            .map(|_| "end".into());
        node
    };
    milestones.push(ending);
    let first_milestone = &milestones[0].id;
    // Only integrated tips feed the whole-problem stages. Other branches stay visible.
    let integrated: Vec<_> = run
        .tasks
        .iter()
        .filter(|task| task.status == "integrated")
        .collect();
    for task in &integrated {
        if !integrated
            .iter()
            .any(|other| other.dependencies.contains(&task.id))
        {
            edges.push(Edge::flow(&format!("task:{}", task.id), first_milestone));
        }
    }
    if run.tasks.is_empty() {
        edges.push(Edge::flow(start, first_milestone));
    }
    for pair in milestones.windows(2) {
        edges.push(Edge::flow(&pair[0].id, &pair[1].id));
    }
    nodes.extend(milestones);
    Model { nodes, edges }
}

fn decode<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))
}

pub(crate) fn task_label(task: &Value, english: bool) -> String {
    labels::label(
        task["id"].as_str().unwrap_or_default(),
        task["theorem"].as_str(),
        task["objective"].as_str().unwrap_or_default(),
        english,
    )
}

pub(crate) fn build_model(
    run: &Value,
    accepted_run: Option<&str>,
    english: bool,
) -> Result<Model, JsValue> {
    let run = Run::deserialize(run).map_err(|error| JsValue::from_str(&error.to_string()))?;
    Ok(build(
        &run,
        accepted_run == Some(run.run_id.as_str()),
        english,
    ))
}

#[wasm_bindgen]
pub fn build_archive_roadmap(
    run_json: &str,
    accepted_run: Option<String>,
    english: bool,
) -> Result<String, JsValue> {
    let model = build_model(&decode(run_json)?, accepted_run.as_deref(), english)?;
    serde_json::to_string(&model).map_err(|error| JsValue::from_str(&error.to_string()))
}

pub(crate) fn render_model(
    model: &Model,
    run: &Value,
    selected: &str,
    english: bool,
    inspector_id: Option<&str>,
    mode: &str,
) -> Result<String, JsValue> {
    let run = Run::deserialize(run).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let layout = layout::arrange(model)?;
    Ok(markup::render(
        model,
        &run,
        &layout,
        selected,
        english,
        inspector_id,
        mode,
    ))
}

#[wasm_bindgen]
pub fn render_archive_roadmap(
    model_json: &str,
    run_json: &str,
    selected: &str,
    english: bool,
    inspector_id: Option<String>,
    mode: &str,
) -> Result<String, JsValue> {
    render_model(
        &decode(model_json)?,
        &decode(run_json)?,
        selected,
        english,
        inspector_id.as_deref(),
        mode,
    )
}
