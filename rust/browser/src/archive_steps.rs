mod detail;

use crate::archive_markup::{escape_html, icon, text};
pub(crate) use detail::{render_step_detail, tone};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    updated_at: Option<String>,
    campaign: Option<Campaign>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Campaign {
    run_id: String,
    proof_commit: String,
    proof_sha256: String,
    targets: Vec<String>,
    kernel_receipt_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    started_at: Option<String>,
    finished_at: Option<String>,
    phase: String,
    reason: Option<String>,
    result_status: Option<String>,
    workers: u32,
    turns: u32,
    tasks: Vec<Value>,
    checks: Option<Vec<Check>>,
    deliveries: Option<Vec<Delivery>>,
    events: Vec<Event>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    at: String,
    scope: String,
    status: String,
    receipt_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_digest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostics: Option<String>,
    #[serde(flatten)]
    extra: HashMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    id: String,
    at: String,
    kind: String,
    status: String,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(flatten)]
    extra: HashMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    at: String,
    kind: String,
    task_id: Option<String>,
    status: Option<String>,
    message: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Start,
    Plan,
    Check,
    Delivery,
    Progress,
    End,
    Acceptance,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Plan => "plan",
            Self::Check => "check",
            Self::Delivery => "delivery",
            Self::Progress => "progress",
            Self::End => "end",
            Self::Acceptance => "acceptance",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Step<'a> {
    id: String,
    at: &'a str,
    kind: Kind,
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<&'a Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    delivery: Option<&'a Delivery>,
}

impl<'a> Step<'a> {
    fn new(id: impl Into<String>, at: &'a str, kind: Kind, title: &'a str) -> Self {
        Self {
            id: id.into(),
            at,
            kind,
            title,
            task_id: None,
            status: None,
            message: None,
            check: None,
            delivery: None,
        }
    }
}

fn plan<'a>(run: &'a Run, record: &'a Record, english: bool) -> Vec<Step<'a>> {
    let mut steps = Vec::new();
    if let Some(at) = &run.started_at {
        steps.push(Step::new(
            "start",
            at,
            Kind::Start,
            text(english, "开始本轮研究", "Research started"),
        ));
    }
    let checks = run.checks.as_deref().unwrap_or_default();
    for check in checks {
        let title = if check.scope == "original" {
            text(english, "检查完整原题", "Check the original problem")
        } else {
            text(english, "检查任务证明", "Check a task proof")
        };
        let mut step = Step::new(format!("check:{}", check.id), &check.at, Kind::Check, title);
        step.task_id = check.task_id.as_deref();
        step.status = Some(&check.status);
        step.check = Some(check);
        steps.push(step);
    }
    for delivery in run.deliveries.as_deref().unwrap_or_default() {
        let title = match delivery.kind.as_str() {
            "review" => text(english, "审阅证明", "Review the proof"),
            "proof" => text(english, "提交证明候选", "Submit a proof candidate"),
            "failure" => text(english, "记录受阻尝试", "Record a blocked attempt"),
            "progress" => text(english, "提交研究进展", "Submit research progress"),
            _ => text(english, "提交研究发现", "Submit research findings"),
        };
        let mut step = Step::new(
            format!("delivery:{}", delivery.id),
            &delivery.at,
            Kind::Delivery,
            title,
        );
        step.task_id = delivery.task_id.as_deref();
        step.status = Some(&delivery.status);
        step.message = Some(&delivery.summary);
        step.delivery = Some(delivery);
        steps.push(step);
    }
    for (index, event) in run.events.iter().enumerate() {
        let (kind, title, task_id) = match event.kind.as_str() {
            "lean-check" if checks.is_empty() => (
                Kind::Check,
                text(english, "检查任务证明", "Check a task proof"),
                event.task_id.as_deref(),
            ),
            "lean-check" => continue,
            "plan-edit" => (
                Kind::Plan,
                text(english, "调整任务计划", "Revise the task plan"),
                None,
            ),
            _ if event
                .message
                .as_ref()
                .is_some_and(|message| !message.trim().is_empty()) =>
            {
                (
                    Kind::Progress,
                    text(english, "记录研究进展", "Record research progress"),
                    None,
                )
            }
            _ => continue,
        };
        let mut step = Step::new(format!("event:{index}"), &event.at, kind, title);
        step.task_id = task_id;
        step.status = event.status.as_deref();
        step.message = event.message.as_deref();
        steps.push(step);
    }
    if let Some(at) = &run.finished_at {
        let mut step = Step::new(
            "end",
            at,
            Kind::End,
            text(english, "本轮运行结束", "Run finished"),
        );
        step.status = Some(run.result_status.as_deref().unwrap_or(&run.phase));
        step.message = run.reason.as_deref();
        steps.push(step);
    }
    if let Some(at) = &record.updated_at
        && record
            .campaign
            .as_ref()
            .is_some_and(|campaign| campaign.run_id == run.run_id)
    {
        let mut step = Step::new(
            "acceptance",
            at,
            Kind::Acceptance,
            text(
                english,
                "完整原题通过本地独立验收",
                "Original problem passed independent local acceptance",
            ),
        );
        step.status = Some("evaluated_passed");
        steps.push(step);
    }
    steps.sort_by(|left, right| left.at.cmp(right.at));
    steps
}

fn json<T: DeserializeOwned>(input: &str) -> Result<T, JsValue> {
    serde_json::from_str(input).map_err(|error| JsValue::from_str(&error.to_string()))
}

pub(crate) fn archive_steps(
    run: &Value,
    record: &Value,
    english: bool,
) -> Result<Vec<Value>, JsValue> {
    let run = Run::deserialize(run).map_err(|error| error.to_string())?;
    let record = Record::deserialize(record).map_err(|error| error.to_string())?;
    plan(&run, &record, english)
        .into_iter()
        .map(|step| serde_json::to_value(step).map_err(|error| error.to_string().into()))
        .collect()
}

fn raw_details<'a>(
    values: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    english: bool,
) -> String {
    let summary = text(english, "记录详情", "Record details");
    let mut out =
        format!(r#"<details class="process-record-details"><summary>{summary}</summary><dl>"#);
    for (label, value) in values {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            write!(
                out,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                escape_html(label),
                escape_html(value)
            )
            .unwrap();
        }
    }
    out.push_str("</dl></details>");
    out
}

#[wasm_bindgen]
pub fn render_archive_record_details(values: &str, english: bool) -> Result<String, JsValue> {
    let values: Vec<(String, Option<String>)> = json(values)?;
    Ok(raw_details(
        values
            .iter()
            .map(|(label, value)| (label.as_str(), value.as_deref())),
        english,
    ))
}

pub(crate) fn render_archive_acceptance(record: &Value, english: bool) -> Result<String, JsValue> {
    let record = Record::deserialize(record).map_err(|error| error.to_string())?;
    let Some(campaign) = record.campaign else {
        return Ok(String::new());
    };
    let receipt = campaign
        .kernel_receipt_ids
        .first()
        .filter(|id| !id.is_empty())
        .map_or_else(
            || "<span></span>".to_owned(),
            |id| format!("<span>receipt {}</span>", escape_html(&short(id))),
        );
    let targets: String = campaign
        .targets
        .iter()
        .map(|target| format!("<code>{}</code>", escape_html(target)))
        .collect();
    let receipts = campaign.kernel_receipt_ids.join("\n");
    let details = raw_details(
        [
            ("Run ID", Some(campaign.run_id.as_str())),
            ("Proof commit", Some(campaign.proof_commit.as_str())),
            ("SHA-256", Some(campaign.proof_sha256.as_str())),
            ("Lean receipts", Some(receipts.as_str())),
        ],
        english,
    );
    Ok(format!(
        r#"<div class="process-acceptance" data-process-acceptance>
    <div class="process-acceptance-top">
      <div class="process-detail-icon" data-tone="passed">{shield}</div>
      <p class="process-eyebrow">{eyebrow}</p>
      <span class="process-acceptance-kernel">LEAN 4</span>
    </div>
    <h3>{passed}</h3>
    <p>{comparator}</p>
    <div class="process-targets" data-proved-label="{proved}">{targets}</div>
    <div class="process-acceptance-foot">{receipt}<span>sorry: 0 · axioms: standard</span></div>
    <div class="process-detail-actions"><button class="button button-primary" data-process-open-tab="source">{source_icon}{source}</button>
      <button class="button" data-process-open-tab="evidence">{shield}{evidence}</button></div>
    {details}
  </div>"#,
        shield = icon("shield-check"),
        eyebrow = text(english, "本地独立验收", "Independent local acceptance"),
        passed = text(english, "完整原题已通过", "The original problem passed"),
        comparator = text(
            english,
            "Lean 内核检查通过，原题比较器退出码为 0。",
            "The Lean kernel check passed and the original comparator exited with code 0."
        ),
        proved = text(english, "✓ 已通过", "✓ proved"),
        source_icon = icon("file-code-2"),
        source = text(english, "阅读最终证明", "Read the final proof"),
        evidence = text(english, "查看验收证据", "View acceptance evidence"),
    ))
}

fn short(value: &str) -> String {
    value.chars().take(12).collect()
}
