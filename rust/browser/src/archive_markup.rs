pub(crate) use crate::markup_text::{escape_html, text};
use js_sys::{Date, Number};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::fmt::Write;

pub(crate) fn icon(name: &str) -> String {
    format!(r#"<i data-lucide="{name}"></i>"#)
}

pub(crate) fn external(url: &str, label: &str, class: &str, root: &str) -> String {
    let prefix = if url.starts_with("data/") { root } else { "" };
    format!(
        r#"<a class="{class}" href="{}" target="_blank" rel="noreferrer">{}{}</a>"#,
        escape_html(&format!("{prefix}{url}")),
        escape_html(label),
        icon("arrow-up-right"),
    )
}

pub(crate) fn icon_button(action: &str, label: &str, name: &str, value: Option<&str>) -> String {
    let value = value
        .filter(|value| !value.is_empty())
        .map(|value| format!(r#" data-value="{}""#, escape_html(value)))
        .unwrap_or_default();
    let label = escape_html(label);
    format!(
        r#"<button type="button" class="icon-button" data-action="{action}"{value} aria-label="{label}" title="{label}">{}</button>"#,
        icon(name),
    )
}

pub(crate) fn timestamp(value: &str) -> String {
    let date = String::from(Date::new(&value.into()).to_iso_string());
    format!("{} UTC", date[..16].replace('T', " "))
}

pub(crate) fn number(count: u32) -> String {
    String::from(Number::from(count).to_locale_string("en"))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub(crate) run_id: String,
    pub(crate) phase: String,
    pub(crate) turns: u32,
    pub(crate) workers: u32,
    task_statuses: Map<String, Value>,
}

pub(crate) fn task_chart(snapshot: Option<&Snapshot>, english: bool) -> String {
    let Some(snapshot) = snapshot else {
        return String::new();
    };
    let mut summary = Vec::new();
    let mut bars = String::new();
    let mut legend = String::new();
    for (key, value) in &snapshot.task_statuses {
        let Some(count) = value.as_u64().filter(|&count| count > 0) else {
            continue;
        };
        let (label, color) = match key.as_str() {
            "completed" => (text(english, "完成", "Completed"), "#72a38d"),
            "integrated" => (text(english, "集成", "Integrated"), "#438564"),
            "pending" => (text(english, "待处理", "Pending"), "#d6dfda"),
            "blocked" => (text(english, "受阻", "Blocked"), "#c6a36a"),
            "running" => (text(english, "进行中", "Running"), "#8898bd"),
            _ => (key.as_str(), "#d6dfda"),
        };
        summary.push(format!("{label} {count}"));
        write!(
            bars,
            r#"<span style="flex:{count};background:{color}"></span>"#
        )
        .unwrap();
        write!(
            legend,
            r#"<span><i style="background:{color}"></i>{} {count}</span>"#,
            escape_html(label),
        )
        .unwrap();
    }
    let title = text(english, "任务状态（快照）", "Task status (snapshot)");
    let note = text(english, "非整题验收进度", "Not whole-statement progress");
    let summary = escape_html(&summary.join(text(english, "，", ", ")));
    format!(
        r#"<div class="detail-section"><div class="section-title"><h3>{title}</h3><span>{note}</span></div>
        <div class="task-chart" role="img" aria-label="{summary}">{bars}</div><div class="task-legend">{legend}</div></div>"#,
    )
}
