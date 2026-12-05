use crate::archive_markup::{escape_html as html, icon, text};
use crate::archive_navigation::Selection;
use crate::archive_process_text;
use crate::archive_research_evidence::{items, research_evidence, string};
use crate::archive_roadmap::task_label;
use crate::archive_steps::{
    archive_steps, render_archive_acceptance, render_archive_record_details, render_step_detail,
    tone,
};
use js_sys::Date;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fmt::Write;
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
pub(crate) struct Pane {
    pub(crate) html: String,
    pub(crate) node: String,
}

fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T, JsValue> {
    serde_json::from_str(value).map_err(|error| JsValue::from_str(&error.to_string()))
}

struct Browser {
    english: bool,
}

impl Browser {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn status<'a>(&self, status: &'a Value) -> &'a str {
        archive_process_text::status(status.as_str(), self.english)
    }

    fn task_name(&self, task: &Value) -> String {
        task_label(task, self.english)
    }

    fn time(&self, date: &Value, compact: bool) -> Result<String, JsValue> {
        archive_process_text::time(date.as_str(), self.english, compact)
    }

    fn readable(&self, value: &str, limit: u32) -> String {
        html(&archive_process_text::readable(value, limit))
    }

    fn status_badge(&self, status: &Value, class: &str) -> Result<String, JsValue> {
        if status.as_str().is_none_or(str::is_empty) {
            return Ok(String::new());
        }
        Ok(format!(
            r#"<span {class} data-tone="{}">{}</span>"#,
            tone(status.as_str()),
            html(self.status(status))
        ))
    }
}

pub(crate) fn select_run<'a>(
    record: &Value,
    runs: &'a [Value],
    selected: &str,
) -> Option<(usize, &'a Value)> {
    let pick = |id| {
        runs.iter()
            .enumerate()
            .find(|(_, run)| run["runId"].as_str() == Some(id))
    };
    pick(selected)
        .or_else(|| record["campaign"]["runId"].as_str().and_then(pick))
        .or_else(|| runs.iter().enumerate().next_back())
}

fn detail(
    record: &Value,
    process: &Value,
    run: &Value,
    step: &Value,
    selection: &Selection,
    english: bool,
) -> Result<String, JsValue> {
    if string(step, "kind") == "acceptance" {
        render_archive_acceptance(record, english)
    } else {
        render_step_detail(step, run, &process["sources"], &selection.code, english)
    }
}

fn toolbar(browser: &Browser, view: &str) -> String {
    let t = |zh, en| browser.text(zh, en);
    let title = if view == "global" {
        format!(
            r#"<h4 class="sr-only">{}</h4>"#,
            t("全局解题轨迹", "Whole-problem trajectory")
        )
    } else {
        format!("<h4>{}</h4>", t("解题路线", "Proof roadmap"))
    };
    let buttons = [
        ("global", t("全局轨迹", "Global trajectory").to_owned()),
        (
            "roadmap",
            format!("{}{}", icon("git-branch"), t("本轮路线图", "Run roadmap")),
        ),
        ("steps", t("逐步记录", "Step records").to_owned()),
    ]
    .into_iter()
    .map(|(name, label)| {
        format!(
            r#"<button data-process-view="{name}" aria-pressed="{}">{label}</button>"#,
            view == name
        )
    })
    .collect::<String>();
    format!(
        r#"<div class="process-view-toolbar">{title}<div class="process-step-filters" role="group" aria-label="{}">{buttons}</div></div>"#,
        t("轨迹视图", "Process view")
    )
}

fn run_duration(run: &Value, browser: &Browser) -> String {
    let start = Date::parse(string(run, "startedAt"));
    let end = Date::parse(string(run, "finishedAt"));
    let milliseconds = end - start;
    if !milliseconds.is_finite() || milliseconds < 0.0 {
        return String::new();
    }
    let minutes = (milliseconds / 60_000.0) as u64;
    let seconds = (milliseconds / 1000.0) as u64 % 60;
    match (browser.english, minutes >= 60) {
        (false, true) => format!("{} 小时 {} 分", minutes / 60, minutes % 60),
        (true, true) => format!("{}h {}m", minutes / 60, minutes % 60),
        (false, false) => format!("{minutes} 分 {seconds} 秒"),
        (true, false) => format!("{minutes}m {seconds}s"),
    }
}

fn raw(browser: &Browser, values: &[(&str, &Value)]) -> Result<String, JsValue> {
    render_archive_record_details(&json!(values).to_string(), browser.english)
}

fn run_header(
    browser: &Browser,
    record: &Value,
    run: &Value,
    index: usize,
    duration: &str,
) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let number = index + 1;
    let title = if browser.english {
        format!("Run {number}")
    } else {
        format!("第 {number} 次运行")
    };
    let start = html(&browser.time(&run["startedAt"], false)?);
    let finish = if run["finishedAt"]
        .as_str()
        .is_some_and(|value| !value.is_empty())
    {
        format!(" — {}", html(&browser.time(&run["finishedAt"], false)?))
    } else {
        String::new()
    };
    let duration = if duration.is_empty() {
        String::new()
    } else {
        format!(" · {duration}")
    };
    let archive = html(&format!(
        "{}{}",
        if browser.english { "../" } else { "" },
        string(record, "archiveUrl")
    ));
    let reason = string(run, "reason");
    let reason = if reason.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="process-run-reason">{}</p>"#,
            browser.readable(reason, 650)
        )
    };
    Ok(format!(
        r#"<header class="process-run-header"><div><h3>{title}</h3><p>{start}{finish} UTC{duration}</p></div>
      <a class="inline-link" href="{archive}" target="_blank" rel="noreferrer">{}{}</a></header>{reason}"#,
        t("原始记录", "Original records"),
        icon("arrow-up-right")
    ))
}

fn run_summary(
    browser: &Browser,
    record: &Value,
    runs: &[Value],
    run: &Value,
    index: usize,
    steps: usize,
    duration: &str,
) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let task_count = runs
        .iter()
        .flat_map(|run| items(run, "tasks"))
        .map(|task| string(task, "id"))
        .collect::<HashSet<_>>()
        .len();
    let proved = items(run, "tasks")
        .iter()
        .filter(|task| matches!(string(task, "status"), "integrated" | "completed"))
        .count();
    let blocked = items(run, "tasks")
        .iter()
        .filter(|task| string(task, "status") == "blocked")
        .count();
    let task_sub = if proved == 0 && blocked == 0 {
        String::new()
    } else {
        let blocked_text = if blocked == 0 {
            String::new()
        } else {
            format!(" · {blocked} {}", t("受阻", "blocked"))
        };
        format!(
            r#"<span class="process-overview-sub">{proved} {}{blocked_text}</span>"#,
            t("已集成", "proved")
        )
    };
    let checks: usize = runs
        .iter()
        .map(|run| {
            run["checks"].as_array().map(Vec::len).unwrap_or_else(|| {
                items(run, "events")
                    .iter()
                    .filter(|event| string(event, "kind") == "lean-check")
                    .count()
            })
        })
        .sum();
    let updated = Date::new(&string(record, "updatedAt").into());
    let day = if updated.get_time().is_finite() {
        String::from(updated.to_iso_string().slice(0, 10))
    } else {
        String::new()
    };
    let final_acceptance = t("最终验收", "Final acceptance");
    let mut nav = String::new();
    for (position, run) in runs.iter().enumerate() {
        let accepted = !record["campaign"].is_null() && run["runId"] == record["campaign"]["runId"];
        let status = if run["resultStatus"].is_null() {
            &run["phase"]
        } else {
            &run["resultStatus"]
        };
        let tone = tone(status.as_str());
        let number = position + 1;
        let title = if browser.english {
            format!("Run {number:02}")
        } else {
            format!("第 {number} 次运行")
        };
        let badge = if accepted {
            format!("<b>{final_acceptance}</b>")
        } else {
            String::new()
        };
        write!(nav, r#"<button class="process-run" data-process-run="{}" data-run-accepted="{accepted}" data-tone="{tone}" aria-pressed="{}">
      <span class="process-run-number">{title}{badge}</span><strong data-tone="{tone}">{}</strong><time>{}</time></button>"#,
            html(string(run, "runId")), position == index, html(browser.status(status)), html(&browser.time(&run["startedAt"], false)?)).unwrap();
    }
    let mark = if record["campaign"].is_null() {
        String::new()
    } else {
        format!(
            r#"<div class="process-final-mark">{}<span>{}</span><strong>{}</strong></div>"#,
            icon("shield-check"),
            t("完整原题", "Original problem"),
            t("本地验收通过", "Locally accepted")
        )
    };
    let count = if browser.english {
        format!("{steps} research steps")
    } else {
        format!("{steps} 个研究步骤")
    };
    Ok(format!(
        r#"<div class="process-introduction"><p>{}</p>{mark}</div>
    <dl class="process-overview">
      <div><dt>{}</dt><dd>{}</dd><span class="process-overview-sub">{}</span></div>
      <div><dt>{}</dt><dd>{task_count}</dd>{task_sub}</div>
      <div data-overview-accent="passed"><dt>{}</dt><dd>{checks}</dd><span class="process-overview-sub">{}</span></div>
      <div><dt>{final_acceptance}</dt><dd class="process-overview-date">{day}</dd><span class="process-overview-sub">{count}</span></div>
    </dl>
    <nav class="process-run-nav {}" aria-label="{}">{nav}</nav>"#,
        html(string(record, "summary")),
        t("记录运行", "Recorded runs"),
        runs.len(),
        if duration.is_empty() {
            t("完整存档", "Full history")
        } else {
            duration
        },
        t("归档任务", "Archived tasks"),
        t("已存检查", "Saved checks"),
        t("Lean 内核核验", "kernel verified"),
        if runs.len() == 1 {
            "process-single-run"
        } else {
            ""
        },
        t("选择运行记录", "Choose a recorded run")
    ))
}

fn supporting(browser: &Browser, run: &Value, evidence: &str) -> Result<String, JsValue> {
    let t = |zh, en| browser.text(zh, en);
    let review = &run["review"];
    let review = if review.is_null() {
        String::new()
    } else {
        format!(
            r#"<details class="process-review"><summary>{}{}<span>{}</span></summary><p class="process-message">{}</p></details>"#,
            icon("badge-check"),
            t("本轮审阅记录", "Review record"),
            html(browser.status(&review["status"])),
            browser.readable(string(review, "summary"), 12_000)
        )
    };
    let mut events = String::new();
    let mut count = 0;
    for event in items(run, "events").iter().filter(|event| {
        let kind = string(event, "kind");
        kind == "baseline" || (kind == "transition" && string(event, "message").trim().is_empty())
    }) {
        count += 1;
        write!(
            events,
            "<li><time>{} UTC</time><span>{} · {}</span></li>",
            html(&browser.time(&event["at"], false)?),
            html(string(event, "kind")),
            html(string(event, "status"))
        )
        .unwrap();
    }
    let details = if count == 0 {
        String::new()
    } else {
        format!(
            r#"<details class="process-raw-events"><summary>{}<span>{count}</span></summary><ol>{events}</ol></details>"#,
            t("进度快照", "Progress snapshots")
        )
    };
    let raw = raw(
        browser,
        &[
            ("Run ID", &run["runId"]),
            ("Result status", &run["resultStatus"]),
            ("Phase", &run["phase"]),
        ],
    )?;
    Ok(format!(
        r#"<div class="process-supporting-records">{review}{evidence}{details}{raw}</div>"#
    ))
}

mod roadmap;
mod timeline;

#[wasm_bindgen]
pub fn render_archive_process(
    record_json: &str,
    process_json: &str,
    selection_json: &str,
    english: bool,
) -> Result<String, JsValue> {
    let record: Value = decode(record_json)?;
    let process: Value = decode(process_json)?;
    let selection: Selection = decode(selection_json)?;
    let pane = render(&record, &process, &selection, english)?;
    serde_json::to_string(&pane).map_err(|error| error.to_string().into())
}

pub(crate) fn render(
    record: &Value,
    process: &Value,
    selection: &Selection,
    english: bool,
) -> Result<Pane, JsValue> {
    let browser = Browser { english };
    let t = |zh, en| browser.text(zh, en);
    let runs = items(process, "runs");
    let Some((index, run)) = select_run(record, runs, &selection.run) else {
        let trajectory = crate::global_trajectory::render(record, process, english, None, "", "")?;
        let title = t("证明源码路线", "Proof source route");
        return Ok(Pane {
            node: selection.node.clone(),
            html: format!(
                r#"<div class="archive-process" data-process-layout="global"><div class="process-view-toolbar"><h4>{title}</h4></div>{trajectory}</div>"#
            ),
        });
    };
    let run_id = string(run, "runId");
    let evidence = research_evidence(run, english);
    let toolbar = toolbar(&browser, &selection.view);
    let view = html(&selection.view);
    let content = if selection.view == "global" {
        let acceptance = render_archive_acceptance(record, english)?;
        let trajectory = crate::global_trajectory::render(
            record,
            process,
            english,
            Some(run_id),
            &acceptance,
            &evidence,
        )?;
        Pane {
            node: selection.node.clone(),
            html: format!("{toolbar}{trajectory}"),
        }
    } else {
        let steps = archive_steps(run, record, english)?;
        let duration = run_duration(run, &browser);
        let summary = run_summary(&browser, record, runs, run, index, steps.len(), &duration)?;
        let header = run_header(&browser, record, run, index, &duration)?;
        let support = supporting(&browser, run, &evidence)?;
        let Pane { node, html: inner } = if selection.view == "roadmap" {
            roadmap::render(&browser, record, process, run, &steps, selection)?
        } else {
            Pane {
                node: selection.node.clone(),
                html: timeline::render(&browser, record, process, run, &steps, selection)?,
            }
        };
        Pane {
            node,
            html: format!(
                r#"{toolbar}{summary}<section class="process-current-run">{header}{inner}{support}</section>"#
            ),
        }
    };
    Ok(Pane {
        node: content.node,
        html: format!(
            r#"<div class="archive-process" data-process-run-id="{}" data-process-layout="{view}">{}</div>"#,
            html(run_id),
            content.html
        ),
    })
}
