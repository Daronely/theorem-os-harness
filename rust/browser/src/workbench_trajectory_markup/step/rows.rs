use super::{
    Common, Content, Continuation, StepContext, View, escape, name, outcome_tone, svg, text,
};
use crate::browser_translate::translated;
use js_sys::Function;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::prelude::*;
use web_sys::Document;

pub(super) fn step_tone(step: &Value) -> &'static str {
    match text(&step["kind"]) {
        "attempt" | "proof" | "evaluation" => outcome_tone(text(&step["outcome"])),
        "recheck" => {
            if step["results"]
                .as_array()
                .is_some_and(|results| results.iter().any(|result| result["passed"] != true))
            {
                "failed"
            } else {
                "passed"
            }
        }
        "edit" if step["edit"]["status"] == "rejected" => "warning",
        "edit" | "guidance" => "human",
        "approval" if step["event"]["type"] == "plan_approved" => "human",
        "approval" => "warning",
        "delivery" => match text(&step["delivery"]["status"]) {
            "accepted" | "verified" => "passed",
            "changes_requested" => "warning",
            "failed" => "failed",
            _ => "plain",
        },
        "notice" => "muted",
        "stop" if step["event"]["type"] == "cancelled" => "muted",
        "stop" => "failed",
        "end" => match text(&step["status"]) {
            "error" => "failed",
            "cancelled" => "muted",
            _ => "warning",
        },
        "live" => "running",
        _ => "plain",
    }
}

#[derive(Deserialize)]
struct Timestamp {
    iso: String,
    clock: String,
    elapsed: String,
}

#[derive(Deserialize)]
struct Step {
    step: Value,
    context: StepContext,
    index: usize,
    time: Option<Timestamp>,
}

#[derive(Deserialize)]
struct Input {
    common: Common,
    groups: Vec<Vec<Step>>,
    working: Vec<String>,
    folds: HashMap<String, bool>,
}

#[derive(Serialize)]
struct Row {
    key: String,
    kind: String,
    tone: &'static str,
    open: Option<bool>,
    retries: Option<usize>,
    html: String,
}

impl Row {
    fn append(&self, parent: &mut String) {
        write!(parent, r#"<li class="trajectory-step" tabindex="-1" data-step="{key}" data-focus-key="{key}-row" data-kind="{}" data-tone="{}""#, escape(&self.kind), self.tone, key = escape(&self.key)).unwrap();
        if let Some(open) = self.open {
            write!(parent, r#" data-open="{open}""#).unwrap();
        }
        write!(parent, ">{}</li>", self.html).unwrap();
    }

    fn shell(
        &self,
        document: &Document,
        translator: &Function,
        content: &Content,
        time: Option<&Timestamp>,
        body_id: &str,
        body: &str,
    ) -> String {
        let mark = match (self.tone, self.kind.as_str()) {
            ("running", _) => r#"<span class="pulse-dot"></span>"#.to_owned(),
            ("passed", _) => svg(document, "check"),
            ("warning", _) => svg(document, "triangle-alert"),
            ("human", _) => svg(document, "user-round"),
            (_, "problem") => svg(document, "book-open"),
            (_, "plan") => svg(document, "list-ordered"),
            _ => String::new(),
        };
        let mut html = format!(
            r#"<span class="trajectory-marker" aria-hidden="true">{mark}</span><div class="trajectory-main"><div class="trajectory-line"><h4>"#
        );
        if let Some(open) = self.open {
            let controls = if open {
                format!(r#" aria-controls="{body_id}""#)
            } else {
                String::new()
            };
            write!(html, r#"<button type="button" class="trajectory-fold" data-trajectory-fold aria-expanded="{open}"{controls} data-focus-key="{}-fold">"#, escape(&self.key)).unwrap();
        }
        let title = escape(&content.title);
        if content.code {
            write!(html, r#"<code class="trajectory-task">{title}</code>"#).unwrap();
        } else {
            html.push_str(&title);
        }
        for meta in content.meta.iter().filter(|item| !item.is_empty()) {
            write!(
                html,
                r#"<span class="trajectory-meta">{}</span>"#,
                escape(meta)
            )
            .unwrap();
        }
        if let Some((badge, tone)) = &content.badge {
            let class = match tone.as_str() {
                "running" | "passed" | "failed" | "warning" => tone,
                _ => "",
            };
            write!(
                html,
                r#"<span class="badge {class}">{}</span>"#,
                escape(badge)
            )
            .unwrap();
        }
        if self.open == Some(false) {
            let status = match self.tone {
                "passed" => Some("通过"),
                "failed" => Some("未通过"),
                "running" => Some("进行中"),
                _ => None,
            };
            if let Some(status) = status {
                write!(
                    html,
                    r#"<span class="sr-only">{}</span>"#,
                    escape(&translated(translator, status, &[]))
                )
                .unwrap();
            }
        }
        if self.open.is_some() {
            write!(html, "{}</button>", svg(document, "chevron-right")).unwrap();
        }
        html.push_str("</h4>");
        if let Some(time) = time.filter(|_| self.kind != "live") {
            write!(
                html,
                r#"<time datetime="{}" title="{}">{}</time>"#,
                escape(&time.iso),
                escape(&time.clock),
                escape(&time.elapsed)
            )
            .unwrap();
        }
        write!(html, "</div>{body}</div>").unwrap();
        html
    }
}

#[derive(Default, Serialize)]
struct Output {
    rows: Vec<Row>,
    continuations: HashMap<String, Continuation>,
}

struct List<'a> {
    input: &'a Input,
    document: Document,
    translator: &'a Function,
    localize: &'a Function,
    event_label: &'a Function,
    phase_label: &'a Function,
}

impl List<'_> {
    fn step(&self, item: &Step, retry: Option<bool>, output: &mut Output) -> Result<Row, JsValue> {
        let view = View {
            context: &item.context,
            common: &self.input.common,
            retry: retry.is_some(),
            document: &self.document,
            translator: self.translator,
            localize: self.localize,
            event_label: self.event_label,
            phase_label: self.phase_label,
        };
        let mut content = view.render(&item.step)?;
        let key = &item.context.key;
        let tone = step_tone(&item.step);
        let open = (!content.body.is_empty()).then(|| {
            self.input
                .folds
                .get(key)
                .copied()
                .unwrap_or(tone != "passed" && retry.unwrap_or(true))
        });
        let mut row = Row {
            key: key.clone(),
            tone,
            kind: text(&item.step["kind"]).into(),
            open,
            retries: None,
            html: String::new(),
        };
        let id = format!("trajectory-body-{}", item.index);
        let body = if open == Some(true) {
            if let Some(continuation) = content.continuation.take() {
                output.continuations.insert(key.clone(), continuation);
            }
            format!(
                r#"<div class="trajectory-body" id="{id}"><div class="trajectory-step-detail">{}</div></div>"#,
                content.body
            )
        } else {
            String::new()
        };
        row.html = row.shell(
            &self.document,
            self.translator,
            &content,
            item.time.as_ref(),
            &id,
            &body,
        );
        Ok(row)
    }

    fn retries(
        &self,
        group: &[Step],
        first: &Step,
        last: &Step,
        output: &mut Output,
    ) -> Result<Row, JsValue> {
        let t = |key, args: &[&str]| translated(self.translator, key, args);
        let key = format!("retry-{}", first.context.key);
        let body_id = format!("trajectory-body-retry-{}", first.index);
        let task = text(&last.step["taskId"]);
        let tone = step_tone(&last.step);
        let open = self.input.folds.get(&key).copied().unwrap_or_else(|| {
            tone != "passed"
                || (self.input.common.live && self.input.working.iter().any(|id| id == task))
        });
        let worker_id = text(&last.step["workerId"]);
        let worker = if !self.input.common.simple
            && group
                .iter()
                .all(|item| text(&item.step["workerId"]) == worker_id)
        {
            name(&self.input.common.names, worker_id)
        } else {
            ""
        };
        let start = first.step["number"].to_string();
        let end = last.step["number"].to_string();
        let span = if first.step["number"] == 1 {
            t("试了 {0} 次", &[&group.len().to_string()])
        } else {
            t("第 {0}–{1} 次", &[&start, &end])
        };
        let outcome = match text(&last.step["outcome"]) {
            "passed" => t("第 {0} 次通过", &[&end]),
            "conditional" => t("第 {0} 次有条件通过", &[&end]),
            "running" => t("第 {0} 次检查中", &[&end]),
            _ if group.iter().all(|item| item.step["outcome"] == "failed") => t("都没通过", &[]),
            _ => t("第 {0} 次没通过", &[&end]),
        };
        let badge = if last.step["integrated"] == true {
            Some((t("已集成", &[]), "passed".into()))
        } else if last.step["reused"] == true {
            Some((t("沿用上次检查", &[]), "muted".into()))
        } else {
            None
        };
        let content = Content {
            title: name(&self.input.common.tasks, task).into(),
            code: true,
            meta: vec![worker.into(), span, outcome],
            badge,
            ..Content::default()
        };
        let mut body = String::new();
        if open {
            write!(
                body,
                r#"<ol class="trajectory-steps trajectory-retries" id="{body_id}">"#
            )
            .unwrap();
            for (index, item) in group.iter().enumerate() {
                self.step(item, Some(index + 1 == group.len()), output)?
                    .append(&mut body);
            }
            body.push_str("</ol>");
        }
        let mut row = Row {
            key,
            kind: "retries".into(),
            tone,
            open: Some(open),
            retries: Some(group.len()),
            html: String::new(),
        };
        row.html = row.shell(
            &self.document,
            self.translator,
            &content,
            last.time.as_ref(),
            &body_id,
            &body,
        );
        Ok(row)
    }
}

#[wasm_bindgen]
pub fn workbench_trajectory_step_rows(
    input: &str,
    translator: &Function,
    localize: &Function,
    event_label: &Function,
    phase_label: &Function,
) -> Result<String, JsValue> {
    let input: Input = serde_json::from_str(input).map_err(super::super::serde_error)?;
    let list = List {
        input: &input,
        document: web_sys::window()
            .and_then(|window| window.document())
            .ok_or("Missing trajectory document")?,
        translator,
        localize,
        event_label,
        phase_label,
    };
    let mut output = Output::default();
    for group in &input.groups {
        let row = match group.as_slice() {
            [] => continue,
            [item] => list.step(item, None, &mut output)?,
            [first, .., last] => list.retries(group, first, last, &mut output)?,
        };
        output.rows.push(row);
    }
    serde_json::to_string(&output).map_err(super::super::serde_error)
}
