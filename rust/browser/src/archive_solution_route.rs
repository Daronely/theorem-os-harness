mod explanation;
mod recorded;
mod source;

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    title: String,
    summary: String,
    en: Option<English>,
    updated_at: String,
    campaign: Option<Campaign>,
}

#[derive(Deserialize)]
struct English {
    summary: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Campaign {
    run_id: String,
    proof_sha256: String,
    kernel_receipt_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Process {
    runs: Vec<Run>,
    #[serde(default)]
    sources: HashMap<String, CheckedSource>,
    source_route: Option<source::ArchiveFiles>,
    walkthrough: Option<explanation::Walkthrough>,
}

#[derive(Deserialize)]
struct CheckedSource {
    path: String,
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    phase: String,
    result_status: Option<String>,
    reason: Option<String>,
    finished_at: Option<String>,
    tasks: Vec<recorded::Task>,
    events: Vec<recorded::Event>,
    checks: Option<Vec<Check>>,
    deliveries: Option<Vec<recorded::Delivery>>,
    review: Option<recorded::Review>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    at: String,
    scope: String,
    task_id: Option<String>,
    commit: Option<String>,
    status: String,
    diagnostics: Option<String>,
    receipt_ids: Vec<String>,
    source_digest: Option<String>,
}

impl Check {
    fn node(&self) -> String {
        if self.scope == "original" {
            "original".to_owned()
        } else if let Some(task) = self.task_id.as_deref().filter(|task| !task.is_empty()) {
            format!("task:{task}")
        } else {
            "problem".to_owned()
        }
    }
}

#[derive(Clone, Copy)]
struct Language(bool);

impl Language {
    fn text<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.0 { en } else { zh }
    }

    fn code(self) -> &'static str {
        self.text("zh", "en")
    }

    fn section(self, zh: &str, en: &str, value: &str) -> Value {
        json!({ "title": self.text(zh, en), "text": value })
    }

    fn code_section(self, zh: &str, en: &str, value: &str) -> Value {
        json!({ "title": self.text(zh, en), "text": value, "code": true })
    }
}

fn goal(record: &Record, lang: Language) -> Value {
    let summary = if lang.0 {
        record
            .en
            .as_ref()
            .map_or(record.summary.as_str(), |en| &en.summary)
    } else {
        &record.summary
    };
    json!({ "id": "problem", "kind": "problem", "title": record.title, "status": "recorded",
        "summary": summary, "sections": [lang.section("题目", "Problem", summary)] })
}

fn edge(from: &str, to: &str, kind: &str) -> Value {
    json!({ "from": from, "to": to, "kind": kind })
}

fn action(label: &str, target: Value) -> Value {
    json!({ "label": label, "target": target.to_string() })
}

fn optional(node: &mut Value, key: &str, value: Option<&str>) {
    if let Some(value) = value {
        node[key] = value.into();
    }
}

fn excerpt(lines: &[&str], line: usize, end_line: usize) -> String {
    let start = line.saturating_sub(1).min(lines.len());
    lines
        .get(start..end_line.min(lines.len()))
        .unwrap_or_default()
        .join("\n")
}

#[wasm_bindgen]
pub fn build_archive_solution_routes(
    record_json: &str,
    process_json: &str,
    selected_run_json: &str,
    english: bool,
) -> Result<String, JsValue> {
    let error = |error: serde_json::Error| JsValue::from_str(&error.to_string());
    let record: Record = serde_json::from_str(record_json).map_err(error)?;
    let process: Process = serde_json::from_str(process_json).map_err(error)?;
    let selection: Option<Run> = serde_json::from_str(selected_run_json).map_err(error)?;
    Ok(Value::Array(build_routes(
        &record,
        &process,
        selection.as_ref(),
        Language(english),
    ))
    .to_string())
}

pub(crate) fn build_routes_for_run(
    record: &Value,
    process: &Value,
    run_id: &str,
    english: bool,
) -> Result<Vec<Value>, JsValue> {
    let error = |error: serde_json::Error| JsValue::from_str(&error.to_string());
    let record = Record::deserialize(record).map_err(error)?;
    let process = Process::deserialize(process).map_err(error)?;
    let selected = process.runs.iter().find(|run| run.run_id == run_id);
    Ok(build_routes(&record, &process, selected, Language(english)))
}

fn build_routes(
    record: &Record,
    process: &Process,
    selection: Option<&Run>,
    lang: Language,
) -> Vec<Value> {
    let selected = selection
        .or_else(|| {
            let campaign = record.campaign.as_ref()?;
            process
                .runs
                .iter()
                .find(|run| run.run_id == campaign.run_id)
        })
        .or_else(|| process.runs.last());
    let mut routes = Vec::new();
    if let Some(run) = selected {
        routes.push(recorded::build(record, process, run, lang));
    }
    routes.push(source::build(record, process, selected, lang));
    if let Some(run) = selected
        && let Some(route) = explanation::build(record, process, run, lang)
    {
        routes.push(route);
    }
    routes
}
