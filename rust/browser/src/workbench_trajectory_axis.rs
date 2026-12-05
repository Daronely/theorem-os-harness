mod view;

use crate::browser_translate::translated;
use js_sys::{Date, Function};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    items: Vec<Item>,
    events: Vec<Event>,
    run: Run,
    order: Vec<String>,
    names: Vec<(String, String)>,
    tasks: Vec<(String, String)>,
    now: f64,
    lane_limit: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    status: String,
    created_at: String,
    finished_at: Option<String>,
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    at: String,
    details: Option<Assignment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assignment {
    worker_id: Option<String>,
}

#[derive(Deserialize)]
struct Item {
    key: String,
    step: Step,
}

#[derive(Deserialize)]
struct Step {
    at: Option<f64>,
    #[serde(flatten)]
    kind: StepKind,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum StepKind {
    Attempt {
        worker_id: Option<String>,
        task_id: String,
        #[serde(default)]
        reused: bool,
        outcome: String,
    },
    Proof {
        worker_id: Option<String>,
        assembled: bool,
        outcome: String,
    },
    Plan {
        worker_id: Option<String>,
        first: bool,
    },
    Live {
        workers: Vec<Worker>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Worker {
    id: String,
    phase: String,
    task: Option<String>,
}

#[derive(Serialize)]
struct Block<'a> {
    start: f64,
    end: f64,
    tone: &'static str,
    key: &'a str,
    label: String,
}

#[derive(Serialize)]
struct Lane<'a> {
    id: &'a str,
    name: &'a str,
    blocks: Vec<Block<'a>>,
}

#[derive(Serialize)]
struct Timeline<'a> {
    start: f64,
    end: f64,
    lanes: Vec<Lane<'a>>,
}

fn outcome_tone(outcome: &str) -> &'static str {
    match outcome {
        "passed" => "passed",
        "failed" => "failed",
        "conditional" => "warning",
        _ => "running",
    }
}

fn nonempty(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn assignment_times(events: &[Event]) -> HashMap<&str, Vec<f64>> {
    let mut assigned: HashMap<_, Vec<_>> = HashMap::new();
    for event in events {
        if event.kind == "task_assigned"
            && let Some(worker) = event
                .details
                .as_ref()
                .and_then(|assignment| nonempty(&assignment.worker_id))
        {
            assigned
                .entry(worker)
                .or_default()
                .push(Date::parse(&event.at));
        }
    }
    assigned
}

fn span(input: &Input) -> Option<(f64, f64)> {
    let created_at = Date::parse(&input.run.created_at);
    if !created_at.is_finite() {
        return None;
    }
    let start = input
        .items
        .iter()
        .filter_map(|item| item.step.at)
        .fold(created_at, f64::min);
    let last_step = input
        .items
        .iter()
        .map(|item| item.step.at.unwrap_or_default())
        .fold(f64::NEG_INFINITY, f64::max);
    let end = if matches!(input.run.status.as_str(), "queued" | "running") {
        input.now.max(last_step)
    } else {
        nonempty(&input.run.finished_at)
            .map(Date::parse)
            .filter(|end| !end.is_nan() && *end != 0.0)
            .unwrap_or(last_step)
    };
    (end.is_finite() && end > start).then_some((start, end))
}

#[wasm_bindgen]
pub fn workbench_trajectory_axis(
    input: &str,
    translate: &Function,
    worker_phase_label: &Function,
) -> Result<String, JsValue> {
    let error = |cause: serde_json::Error| JsValue::from_str(&cause.to_string());
    let input: Input = serde_json::from_str(input).map_err(error)?;
    serde_json::to_string(&build_axis(&input, translate, worker_phase_label)).map_err(error)
}

fn build_axis<'a>(
    input: &'a Input,
    translate: &Function,
    worker_phase_label: &Function,
) -> Option<Timeline<'a>> {
    let (start, end) = span(input)?;

    let assigned = assignment_times(&input.events);
    let names: HashMap<_, _> = input
        .names
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let tasks: HashMap<_, _> = input
        .tasks
        .iter()
        .map(|(id, name)| (id.as_str(), name.as_str()))
        .collect();
    let task_label = |task: &str| tasks.get(task).copied().unwrap_or(task).to_owned();
    let phase_label = |phase: &str| {
        worker_phase_label
            .call1(&JsValue::UNDEFINED, &phase.into())
            .ok()
            .and_then(|label| label.as_string())
            .unwrap_or_else(|| phase.to_owned())
    };
    let t = |key: &str| translated(translate, key, &[]);
    let mut lanes: HashMap<&str, Vec<Block<'_>>> = HashMap::new();
    let mut first_seen = Vec::new();
    let mut prior = start;

    for item in &input.items {
        let mut add = |worker, at, tone, label| {
            let blocks = lanes.entry(worker).or_insert_with(|| {
                first_seen.push(worker);
                Vec::new()
            });
            // Without a new assignment, begin at the preceding step or the Agent's latest block.
            let previous = blocks.last().map_or(start, |block| block.end);
            let taken = assigned.get(worker).and_then(|assignments| {
                assignments
                    .iter()
                    .rfind(|&&value| value <= at && value >= previous)
                    .copied()
            });
            blocks.push(Block {
                start: taken.unwrap_or_else(|| f64::min(at, f64::max(previous, prior))),
                end: at,
                tone,
                key: &item.key,
                label,
            });
        };
        match &item.step.kind {
            StepKind::Attempt {
                worker_id,
                task_id,
                reused: false,
                outcome,
            } => {
                if let (Some(worker), Some(at)) = (nonempty(worker_id), item.step.at) {
                    add(worker, at, outcome_tone(outcome), task_label(task_id));
                }
            }
            StepKind::Proof {
                worker_id,
                assembled,
                outcome,
            } => {
                if let (Some(worker), Some(at)) = (nonempty(worker_id), item.step.at) {
                    let label = if *assembled {
                        t("组装完整证明")
                    } else {
                        t("完整证明")
                    };
                    add(worker, at, outcome_tone(outcome), label);
                }
            }
            StepKind::Plan { worker_id, first } => {
                if let (Some(worker), Some(at)) = (nonempty(worker_id), item.step.at) {
                    let label = if *first {
                        t("拟定计划")
                    } else {
                        t("调整计划")
                    };
                    add(worker, at, "plain", label);
                }
            }
            StepKind::Live { workers } => {
                for worker in workers {
                    let label = nonempty(&worker.task)
                        .map_or_else(|| phase_label(&worker.phase), task_label);
                    add(&worker.id, end, "running", label);
                }
            }
            _ => {}
        }
        if let Some(at) = item.step.at {
            prior = prior.max(at);
        }
    }

    let ordered = input
        .order
        .iter()
        .map(String::as_str)
        .filter(|id| lanes.contains_key(id))
        .chain(
            first_seen
                .into_iter()
                .filter(|id| !input.order.iter().any(|ordered| ordered == id)),
        );
    let ordered: Vec<_> = ordered.collect();
    let lanes = ordered
        .into_iter()
        .map(|id| {
            let mut blocks = lanes.remove(id).expect("ordered lanes were recorded");
            if input.lane_limit > 0 && blocks.len() > input.lane_limit {
                blocks.drain(..blocks.len() - input.lane_limit);
            }
            Lane {
                id,
                name: names.get(id).copied().unwrap_or(id),
                blocks,
            }
        })
        .collect();
    Some(Timeline { start, end, lanes })
}
