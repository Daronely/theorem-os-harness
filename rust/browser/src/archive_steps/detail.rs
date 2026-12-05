use super::{Check, Delivery, Kind, Run, escape_html, icon, raw_details, short, text};
use crate::{
    archive_process_text,
    archive_roadmap::task_label,
    source_diff::{self, LineKind, Row, Status},
};
use serde::Deserialize;
use serde_json::Value;
use std::fmt::Write;
use wasm_bindgen::JsValue;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    at: String,
    kind: Kind,
    title: String,
    task_id: Option<String>,
    status: Option<String>,
    message: Option<String>,
    check: Option<Check>,
    delivery: Option<Delivery>,
}

#[derive(Deserialize)]
struct Source<'a> {
    path: &'a str,
    code: &'a str,
    sha256: &'a str,
}

pub(crate) fn tone(status: Option<&str>) -> &'static str {
    match status {
        Some(
            "kernel_verified" | "evaluated_passed" | "passed" | "accepted" | "verified"
            | "integrated" | "completed",
        ) => "passed",
        Some(
            "failed" | "error" | "blocked" | "changes_requested" | "limit_reached" | "rejected",
        ) => "attention",
        _ => "neutral",
    }
}

fn check_feedback(check: &Check, english: bool) -> String {
    let Some(diagnostics) = check
        .diagnostics
        .as_deref()
        .filter(|value| !value.is_empty())
    else {
        return String::new();
    };
    let pre = format!(r#"<pre tabindex="0">{}</pre>"#, escape_html(diagnostics));
    let failed = matches!(check.status.as_str(), "failed" | "error");
    let (tone, verdict, output) = if failed {
        (
            "attention",
            text(
                english,
                "Lean 拒绝了这份证明。下面的输出是它给出的原因，逐条对应需要修改的声明。",
                "Lean rejected this proof. The output below gives the reasons, clause by clause.",
            ),
            pre,
        )
    } else {
        (
            "passed",
            text(
                english,
                "Lean 接受了这份文件：原题目标已由这份证明推出，没有未解决的占位，没有额外的公理。下面保留当时检查的原始输出。",
                "Lean accepted this file: the proof establishes the target with no unsolved placeholders and no extra axioms. The original check output is kept below.",
            ),
            format!(
                r#"<details class="process-raw-output"><summary>{}</summary>{pre}</details>"#,
                text(english, "原始输出", "Original output")
            ),
        )
    };
    let axioms = diagnostics
        .match_indices("depends on axioms:")
        .find_map(|(start, prefix)| {
            diagnostics
                .get(start + prefix.len()..)?
                .trim_start()
                .strip_prefix('[')?
                .split_once(']')
                .map(|(axioms, _)| axioms)
        })
        .filter(|axioms| !axioms.is_empty());
    let axioms = axioms.map_or_else(String::new, |axioms| {
        format!(
            r#"<p class="process-axioms">{}<code>{}</code></p>"#,
            text(
                english,
                "内核记录的依赖公理：",
                "Axioms recorded by the kernel:"
            ),
            escape_html(axioms)
        )
    });
    format!(
        r#"<section class="process-diagnostics" data-tone="{tone}"><h4>{}</h4><p class="process-verdict">{verdict}</p>{output}{axioms}</section>"#,
        text(english, "检查反馈", "Check feedback")
    )
}

fn compare_sources(
    before: (&Check, &Source<'_>),
    after: (&Check, &Source<'_>),
    english: bool,
) -> Result<String, JsValue> {
    let (before_check, before_source) = before;
    let (after_check, after_source) = after;
    let comparison = source_diff::compare(before_source.code, after_source.code, true, true);
    match comparison.status {
        Status::Identical => {
            return Ok(format!(
                r#"<p class="process-empty">{}</p>"#,
                text(
                    english,
                    "与上次已存检查的源码相同。",
                    "The source matches the previous saved check."
                )
            ));
        }
        Status::Unavailable => {
            return Ok(format!(
                r#"<p class="process-empty">{}</p>"#,
                text(
                    english,
                    "这两份源码较大，可分别下载后比较。",
                    "These sources are large. Download them to compare the complete files."
                )
            ));
        }
        Status::Ready => {}
    }
    let source_diff::Comparison {
        added,
        removed,
        rows,
        omitted_lines,
        ..
    } = comparison;
    let check_label = |check: &Check| -> Result<String, JsValue> {
        if let Some(commit) = check.commit.as_deref().filter(|value| !value.is_empty()) {
            Ok(short(commit))
        } else {
            archive_process_text::time(Some(&check.at), english, false)
        }
    };
    let before_label = escape_html(&check_label(before_check)?);
    let after_label = escape_html(&check_label(after_check)?);
    let mut out = format!(
        r#"<p class="process-code-meta">+{added} / −{removed} · {before_label} → {after_label}</p>
          <pre class="process-code process-diff" tabindex="0">"#
    );
    for row in rows {
        let (kind, mark, line) = match row {
            Row::Line {
                kind: LineKind::Added,
                text,
                ..
            } => ("added", '+', text),
            Row::Line {
                kind: LineKind::Removed,
                text,
                ..
            } => ("removed", '−', text),
            Row::Line {
                kind: LineKind::Context,
                text,
                ..
            } => ("context", ' ', text),
            Row::Gap { count, .. } => {
                let label = if english {
                    format!("… {count} unchanged lines")
                } else {
                    format!("… {count} 行未改动")
                };
                write!(out, r#"<span class="process-diff-gap">{label}</span>"#).unwrap();
                continue;
            }
        };
        write!(
            out,
            r#"<span data-diff="{kind}">{mark} {}</span>"#,
            escape_html(&line)
        )
        .unwrap();
    }
    if omitted_lines > 0 {
        write!(
            out,
            "<span>{}</span>",
            text(
                english,
                "更多内容见完整源码。",
                "See the full source for the remaining lines."
            )
        )
        .unwrap();
    }
    out.push_str("</pre>");
    Ok(out)
}

fn check_source(
    check: &Check,
    run: &Run,
    sources: &Value,
    code: &str,
    english: bool,
) -> Result<String, JsValue> {
    let Some(digest) = check.source_digest.as_deref() else {
        return Ok(String::new());
    };
    let Some(value) = sources.get(digest) else {
        return Ok(String::new());
    };
    let open = code != "closed";
    let action = if open { "closed" } else { "source" };
    let chevron = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    let mut out = format!(
        r#"<section class="process-check-source"><button class="process-source-toggle" data-process-code="{action}" aria-expanded="{open}">{}{}{}</button>"#,
        icon("file-code-2"),
        text(english, "检查时的源码", "Source at this check"),
        icon(chevron)
    );
    if open {
        let source = Source::deserialize(value).map_err(|error| error.to_string())?;
        let mut previous: Option<(&Check, Source<'_>)> = None;
        for item in run.checks.as_deref().unwrap_or_default() {
            if item.at > check.at
                || item.id == check.id
                || item.scope != check.scope
                || item.task_id != check.task_id
            {
                continue;
            }
            let Some(before) = item
                .source_digest
                .as_ref()
                .and_then(|digest| sources.get(digest))
                .filter(|value| value["path"].as_str() == Some(source.path))
            else {
                continue;
            };
            if previous.as_ref().is_none_or(|(best, _)| best.at < item.at) {
                previous = Some((
                    item,
                    Source::deserialize(before).map_err(|error| error.to_string())?,
                ));
            }
        }
        let diff = code == "diff";
        let compare = if previous.is_some() {
            format!(
                r#"<button data-process-code="diff" aria-pressed="{diff}">{}</button>"#,
                text(
                    english,
                    "与上次已存检查比较",
                    "Compare with previous saved check"
                )
            )
        } else {
            String::new()
        };
        let content = match (diff, previous) {
            (true, Some((before, proof))) => {
                compare_sources((before, &proof), (check, &source), english)?
            }
            _ => format!(
                r#"<pre class="process-code" tabindex="0" aria-label="{}"><code>{}</code></pre>"#,
                text(english, "检查时的 Lean 源码", "Lean source at this check"),
                escape_html(source.code)
            ),
        };
        write!(out, r#"<div class="process-code-toolbar"><span>{path}</span><div><button data-process-code="source" aria-pressed="{pressed}">{source}</button>{compare}
      <button data-process-copy-source="{digest}">{copy}</button><button data-process-download-source="{digest}">{download}</button></div></div>{content}
      <p class="process-code-digest">SHA-256 {sha}</p>"#,
            path = escape_html(source.path), pressed = !diff, source = text(english, "源码", "Source"),
            digest = escape_html(digest), copy = text(english, "复制", "Copy"),
            download = text(english, "下载", "Download"), sha = escape_html(source.sha256),
        ).unwrap();
    }
    out.push_str("</section>");
    Ok(out)
}

fn task_button(out: &mut String, id: &str, task: &Value, english: bool) {
    write!(
        out,
        r#"<button data-process-task="{}">{}</button>"#,
        escape_html(id),
        escape_html(&task_label(task, english))
    )
    .unwrap();
}

pub(crate) fn render_step_detail(
    step: &Value,
    run: &Value,
    sources: &Value,
    code: &str,
    english: bool,
) -> Result<String, JsValue> {
    let step = Step::deserialize(step).map_err(|error| error.to_string())?;
    let run = Run::deserialize(run).map_err(|error| error.to_string())?;
    let check = step.check.as_ref();
    let delivery = step.delivery.as_ref();
    let glyph = match step.kind {
        Kind::Check => "file-check-2",
        Kind::Delivery => "message-circle",
        Kind::Plan => "git-branch",
        Kind::Start => "play",
        _ => "clock",
    };
    let task = |id: &str| {
        run.tasks
            .iter()
            .find(|task| task["id"].as_str() == Some(id))
    };
    let summary = match step.message.as_deref().filter(|value| !value.is_empty()) {
        Some(message) => archive_process_text::readable(message, 1400),
        None => String::new(),
    };
    let color = tone(step.status.as_deref());
    let mut out = format!(
        r#"<div class="process-detail-icon" data-tone="{color}">{icon}</div>
    <p class="process-eyebrow"><time datetime="{datetime}">{time} UTC</time></p><h3>{title}</h3>"#,
        icon = icon(glyph),
        datetime = escape_html(&step.at),
        time = escape_html(&archive_process_text::time(Some(&step.at), english, false)?),
        title = escape_html(&step.title),
    );
    if let Some(status) = step.status.as_deref().filter(|value| !value.is_empty()) {
        write!(
            out,
            r#"<p class="process-detail-status" data-tone="{color}">{}</p>"#,
            escape_html(archive_process_text::status(Some(status), english))
        )
        .unwrap();
    }
    if let Some(delivery) = delivery
        && let Some(worker) = delivery
            .worker_id
            .as_deref()
            .filter(|worker| !worker.is_empty())
    {
        let role = match delivery.role.as_deref() {
            Some("researcher") => text(english, "研究 Agent", "Researcher"),
            Some("engineer") => text(english, "证明 Agent", "Engineer"),
            Some(role) => role,
            None => "",
        };
        let separator = if role.is_empty() { "" } else { " · " };
        write!(
            out,
            r#"<p class="process-actor">{}{separator}{}</p>"#,
            escape_html(role),
            escape_html(worker)
        )
        .unwrap();
    }
    if let Some(id) = step.task_id.as_deref()
        && let Some(task) = task(id)
    {
        write!(
            out,
            r#"<p class="process-detail-task">{} "#,
            text(english, "关联任务", "Task")
        )
        .unwrap();
        task_button(&mut out, id, task, english);
        out.push_str("</p>");
    }
    if step.kind == Kind::Start {
        let (workers, turns) = (run.workers, run.turns);
        let setup = if english {
            format!("{workers} configured Agents · {turns} recorded turns")
        } else {
            format!("配置 {workers} 个 Agent · 记录 {turns} 轮")
        };
        write!(
            out,
            "<p>{}</p><p>{setup}</p>",
            text(
                english,
                "从保存的原题和任务计划开始本轮研究。",
                "This run starts from the saved original problem and task plan."
            )
        )
        .unwrap();
    }
    if step.kind == Kind::End && summary.is_empty() {
        write!(
            out,
            "<p>{}</p>",
            text(
                english,
                "本轮任务的状态保存在下方的运行记录中。",
                "Task outcomes are preserved in this run’s records."
            )
        )
        .unwrap();
    }
    if !summary.is_empty() {
        if step.kind == Kind::Plan {
            write!(
                out,
                r#"<div class="process-dependencies"><span>{}</span>"#,
                text(english, "调整的任务", "Updated tasks")
            )
            .unwrap();
            for id in summary.split(',').map(str::trim) {
                if let Some(task) = task(id) {
                    task_button(&mut out, id, task, english);
                } else {
                    write!(out, "<span>{}</span>", escape_html(id)).unwrap();
                }
            }
            out.push_str("</div>");
        } else {
            write!(
                out,
                r#"<div class="process-message">{}</div>"#,
                escape_html(&summary)
            )
            .unwrap();
        }
    }
    if let Some(check) = check {
        let scope = if check.scope == "original" {
            text(english, "完整原题检查", "Original problem check")
        } else {
            text(english, "局部任务检查", "Task proof check")
        };
        write!(out, r#"<p class="process-check-scope">{scope}</p>"#).unwrap();
        out.push_str(&check_feedback(check, english));
        out.push_str(&check_source(check, &run, sources, code, english)?);
    }
    let commit = check
        .and_then(|check| check.commit.as_deref())
        .or_else(|| delivery.and_then(|delivery| delivery.commit.as_deref()));
    let receipts = check.map(|check| check.receipt_ids.join("\n"));
    out.push_str(&raw_details(
        [
            (
                "Kind",
                Some(delivery.map_or(step.kind.as_str(), |item| &item.kind)),
            ),
            ("Status", step.status.as_deref()),
            ("Task ID", step.task_id.as_deref()),
            ("Commit", commit),
            ("Lean receipts", receipts.as_deref()),
            (
                "Worker",
                delivery.and_then(|item| item.worker_id.as_deref()),
            ),
            ("Role", delivery.and_then(|item| item.role.as_deref())),
        ],
        english,
    ));
    Ok(out)
}
