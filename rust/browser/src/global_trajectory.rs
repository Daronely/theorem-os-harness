use crate::archive_markup::{escape_html as html, icon, text};
use crate::archive_process_text;
use crate::archive_roadmap::{build_model, render_model, task_label};
use crate::archive_roadmap_controls::archive_roadmap_mode;
use js_sys::{Date, Function, JsString};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::OnceLock;
use wasm_bindgen::prelude::*;

struct Input {
    summary: String,
    final_run: Option<String>,
    source_paths: HashMap<String, String>,
    runs: Vec<Run>,
    options: Options,
}

struct Options {
    run: Option<String>,
    acceptance: Option<String>,
    evidence: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    started_at: Option<String>,
    phase: String,
    result_status: Option<String>,
    reason: Option<String>,
    #[serde(default)]
    tasks: Vec<Task>,
    #[serde(default)]
    events: Vec<Event>,
    checks: Option<Vec<Check>>,
    deliveries: Option<Vec<Delivery>>,
    review: Option<Review>,
}

#[derive(Deserialize)]
struct Task {
    id: String,
    #[serde(skip)]
    label: String,
    objective: String,
    status: String,
    dependencies: Vec<String>,
}

#[derive(Deserialize)]
struct Event {
    at: String,
    kind: String,
    message: Option<String>,
}

#[derive(Deserialize)]
struct Review {
    summary: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    at: String,
    scope: String,
    task_id: Option<String>,
    status: String,
    diagnostics: Option<String>,
    source_digest: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    id: String,
    at: String,
    kind: String,
    status: String,
    task_id: Option<String>,
    worker_id: Option<String>,
    role: Option<String>,
    summary: String,
}

struct Parts {
    roadmap: String,
    route: String,
    walkthrough: Option<Walkthrough>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Walkthrough {
    record_id: String,
    proof_sha256: String,
    title: Localized,
    strategy: Localized,
    stages: Vec<WalkthroughStage>,
    steps: Vec<WalkthroughStep>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WalkthroughStage {
    title: Localized,
    summary: Localized,
    step_ids: Vec<String>,
}

#[derive(Deserialize)]
struct WalkthroughStep {
    id: String,
    #[serde(rename = "derivation", deserialize_with = "count_lines")]
    lines: usize,
}

fn count_lines<'de, D: Deserializer<'de>>(deserializer: D) -> Result<usize, D::Error> {
    Ok(Vec::<serde::de::IgnoredAny>::deserialize(deserializer)?.len())
}

#[derive(Deserialize)]
struct Localized {
    zh: String,
    en: String,
}

impl Localized {
    fn escaped(&self, english: bool) -> String {
        html(if english { &self.en } else { &self.zh })
    }
}

impl Run {
    fn checks(&self) -> &[Check] {
        self.checks.as_deref().unwrap_or_default()
    }

    fn deliveries(&self) -> &[Delivery] {
        self.deliveries.as_deref().unwrap_or_default()
    }

    fn task(&self, id: Option<&str>) -> Option<&Task> {
        self.tasks.iter().find(|task| Some(task.id.as_str()) == id)
    }

    fn task_title<'a>(&'a self, id: Option<&'a str>) -> &'a str {
        self.task(id)
            .map_or(id.unwrap_or_default(), |task| &task.label)
    }

    fn status(&self) -> &str {
        self.result_status.as_deref().unwrap_or(&self.phase)
    }

    fn destination(&self, node: &str, step: &str) -> String {
        let links = format!(
            r#"data-global-run="{}" data-global-node="{}""#,
            html(&self.run_id),
            html(node)
        );
        if step.is_empty() {
            links
        } else {
            format!(r#"{links} data-global-step="{}""#, html(step))
        }
    }
}

impl Input {
    fn selected_run_index(&self) -> Option<usize> {
        let find = |id: Option<&str>| {
            self.runs
                .iter()
                .position(|run| Some(run.run_id.as_str()) == id)
        };
        find(self.options.run.as_deref())
            .or_else(|| find(self.final_run.as_deref()))
            .or_else(|| self.runs.len().checked_sub(1))
    }

    fn is_final(&self, run: &Run) -> bool {
        self.final_run.as_deref() == Some(run.run_id.as_str())
    }
}

fn read<T: DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))
}

impl Check {
    fn identity(&self) -> Option<(&str, &str)> {
        let task = self.task_id.as_deref().filter(|id| !id.is_empty())?;
        let digest = self
            .source_digest
            .as_deref()
            .filter(|digest| !digest.is_empty())?;
        Some((task, digest))
    }

    fn excerpt(&self) -> String {
        let lines: Vec<_> = self
            .diagnostics
            .as_deref()
            .unwrap_or_default()
            .split('\n')
            .collect();
        let first = lines
            .iter()
            .position(|line| {
                let line = line.to_lowercase();
                ["error:", "error(", "unsolved goals", "sorry", "admit"]
                    .iter()
                    .any(|needle| line.contains(needle))
            })
            .unwrap_or(0);
        String::from(
            JsString::from(
                lines[first..]
                    .iter()
                    .take(8)
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .slice(0, 550),
        )
    }
}

fn retained(before: &[Check], after: &[Check]) -> usize {
    let identities: HashSet<_> = before.iter().filter_map(Check::identity).collect();
    after
        .iter()
        .filter_map(Check::identity)
        .filter(|identity| identities.contains(identity))
        .collect::<HashSet<_>>()
        .len()
}

#[wasm_bindgen]
pub fn retained_task_sources(before: &str, after: &str) -> Result<usize, JsValue> {
    #[derive(Deserialize)]
    struct Checked {
        checks: Option<Vec<Check>>,
    }
    let before: Checked = read(before)?;
    let after: Checked = read(after)?;
    Ok(retained(
        before.checks.as_deref().unwrap_or_default(),
        after.checks.as_deref().unwrap_or_default(),
    ))
}

fn date(at: &str) -> String {
    if at.is_empty() {
        return String::new();
    }
    let date = Date::new(&JsValue::from_str(at));
    if !date.get_time().is_finite() {
        return String::new();
    }
    String::from(date.to_iso_string().slice(5, 19)).replace('T', " ")
}

fn tone(status: &str) -> &'static str {
    match status {
        "integrated" | "completed" | "verified" | "accepted" | "passed" | "kernel_verified"
        | "evaluated_passed" => "passed",
        "blocked" | "failed" | "changes_requested" | "limit_reached" | "evaluated_failed"
        | "runtime_error" => "attention",
        _ => "neutral",
    }
}

fn section_heading(number: &str, heading: &str, count: Option<usize>) -> String {
    let count = count
        .map(|count| format!("<small>{count}</small>"))
        .unwrap_or_default();
    format!(
        r#"<div class="workflow-section-heading"><span>{number}</span><h5 tabindex="-1">{heading}</h5>{count}</div>"#
    )
}

fn records(rows: &[String]) -> String {
    format!(r#"<ol class="workflow-records">{}</ol>"#, rows.join(""))
}

fn empty(message: &str) -> String {
    format!(r#"<p class="workflow-empty">{message}</p>"#)
}

struct Renderer<'a> {
    input: &'a Input,
    index: usize,
    run: &'a Run,
    english: bool,
    earlier_deliveries: HashSet<&'a str>,
    status_label: Option<&'a Function>,
}

impl Renderer<'_> {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn status(&self, value: &str) -> Result<String, JsValue> {
        match self.status_label {
            Some(label) => Ok(html(
                &label
                    .call1(&JsValue::UNDEFINED, &value.into())?
                    .as_string()
                    .unwrap_or_default(),
            )),
            None => Ok(html(archive_process_text::status(
                Some(value),
                self.english,
            ))),
        }
    }

    fn prose(&self, value: &str, note: Option<&str>) -> Result<String, JsValue> {
        let full = archive_process_text::message(value, self.english);
        if full.is_empty() && note.is_none_or(str::is_empty) {
            return Ok(String::new());
        }
        let long = full.encode_utf16().count() > 720;
        let preview = match note {
            Some(note) => note.to_owned(),
            None if long => {
                let slice = String::from(JsString::from(full.as_str()).slice(0, 720));
                format!("{}…", slice.trim_end())
            }
            None => full.clone(),
        };
        let preview = html(&preview);
        let details = if long || note.is_some_and(|note| !note.is_empty()) {
            format!(
                r#"<details class="workflow-full-text"><summary>{}</summary><p class="workflow-prose">{}</p></details>"#,
                self.text("展开原始记录", "Read the full record"),
                html(&full)
            )
        } else {
            String::new()
        };
        Ok(format!(
            r#"<p class="workflow-prose">{preview}</p>{details}"#
        ))
    }

    fn stamp(&self, at: &str, id: Option<&str>) -> String {
        let retained = id.is_some_and(|id| !id.is_empty() && self.earlier_deliveries.contains(id))
            || self
                .run
                .started_at
                .as_deref()
                .is_some_and(|start| !start.is_empty() && at < start);
        let marker = if retained {
            format!(
                r#"<span class="workflow-retained">{}</span>"#,
                self.text("较早保存的记录", "Earlier saved record")
            )
        } else {
            String::new()
        };
        format!(
            r#"<time datetime="{}">{} UTC</time>{marker}"#,
            html(at),
            date(at)
        )
    }

    fn entry_title(&self, task_id: Option<&str>) -> String {
        let name = self.run.task_title(task_id);
        html(if name.is_empty() {
            self.text("完整原题", "Original problem")
        } else {
            name
        })
    }

    fn delivery(&self, delivery: &Delivery) -> Result<String, JsValue> {
        let node = match self.run.task(delivery.task_id.as_deref()) {
            Some(task) => format!("task:{}", task.id),
            None if delivery.kind == "review" => "review".to_owned(),
            None => "problem".to_owned(),
        };
        let kind = match delivery.kind.as_str() {
            "research" => self.text("研究发现", "Research finding"),
            "progress" => self.text("保存研究进展", "Research progress"),
            "proof" => self.text("证明候选", "Proof candidate"),
            "failure" => self.text("尝试受阻", "Attempt blocked"),
            "review" => self.text("审阅意见", "Review"),
            kind => kind,
        };
        let status = self.status(&delivery.status)?;
        let worker = delivery
            .worker_id
            .as_deref()
            .or(delivery.role.as_deref())
            .unwrap_or_default();
        let note = delivery_note(&delivery.id, self.english);
        let body = self.prose(&delivery.summary, note)?;
        let destination = self
            .run
            .destination(&node, &format!("delivery:{}", delivery.id));
        Ok(format!(
            r#"<li class="workflow-record" data-workflow-entry="delivery:{}" data-workflow-kind="{}" data-tone="{}">
      <div class="workflow-record-meta">{}<span>{}</span></div>
      <div class="workflow-record-heading"><span class="workflow-record-kind">{}</span><h6>{}</h6><span class="workflow-record-status">{status}</span></div>
      {body}
      <button class="workflow-record-link" {destination}>{}{}</button>
    </li>"#,
            html(&delivery.id),
            html(&delivery.kind),
            tone(&delivery.status),
            self.stamp(&delivery.at, Some(&delivery.id)),
            html(worker),
            html(kind),
            self.entry_title(delivery.task_id.as_deref()),
            self.text("查看这份交付", "Inspect this delivery"),
            icon("arrow-up-right")
        ))
    }

    fn check(&self, check: &Check) -> Result<String, JsValue> {
        let original = check.scope == "original";
        let node = if original {
            "original".to_owned()
        } else if let Some(task) = self.run.task(check.task_id.as_deref()) {
            format!("task:{}", task.id)
        } else {
            "problem".to_owned()
        };
        let digest = check
            .source_digest
            .as_deref()
            .filter(|digest| !digest.is_empty());
        let path = digest.and_then(|digest| self.input.source_paths.get(digest));
        let previous = self
            .run
            .checks()
            .iter()
            .filter(|item| {
                item.id != check.id
                    && item.at < check.at
                    && item.task_id == check.task_id
                    && item.scope == check.scope
            })
            .filter(|item| {
                digest.is_some()
                    && item
                        .source_digest
                        .as_deref()
                        .filter(|digest| !digest.is_empty())
                        .is_some_and(|digest| self.input.source_paths.get(digest) == path)
            })
            .min_by(|first, second| {
                // Keep the first saved candidate for equal timestamps, as in the stable descending sort.
                second.at.cmp(&first.at)
            });
        let changed = previous.is_some_and(|item| item.source_digest != check.source_digest);
        let (changed_badge, action) = if changed {
            (
                format!(
                    "<span>{}</span>",
                    self.text("后续源码版本", "Later source version")
                ),
                self.text("查看反馈与源码变化", "Inspect feedback and source changes"),
            )
        } else {
            (
                String::new(),
                self.text(
                    "查看反馈、源码与回执",
                    "Inspect feedback, source and receipt",
                ),
            )
        };
        let excerpt = if check.status == "failed" {
            check.excerpt()
        } else {
            String::new()
        };
        let body = if !excerpt.is_empty() {
            format!(
                r#"<pre class="workflow-check-excerpt" tabindex="0">{}</pre>"#,
                html(&excerpt)
            )
        } else if digest.is_some() {
            format!(
                r#"<p class="workflow-check-result">{}</p>"#,
                self.text(
                    "这次检查对应的源码与回执已保存。",
                    "The checked source and receipt are saved for this check."
                )
            )
        } else {
            String::new()
        };
        let status = self.status(&check.status)?;
        let destination = self.run.destination(&node, &format!("check:{}", check.id));
        let kind = if original {
            self.text("整题检查", "Whole-problem check")
        } else {
            self.text("Lean 检查", "Lean check")
        };
        Ok(format!(
            r#"<li class="workflow-record" data-workflow-entry="check:{}" data-workflow-kind="check" data-tone="{}">
      <div class="workflow-record-meta">{}{changed_badge}</div>
      <div class="workflow-record-heading"><span class="workflow-record-kind">{kind}</span><h6>{}</h6><span class="workflow-record-status">{status}</span></div>
      {body}
      <button class="workflow-record-link" {destination}>{action}{}</button>
    </li>"#,
            html(&check.id),
            tone(&check.status),
            self.stamp(&check.at, None),
            self.entry_title(check.task_id.as_deref()),
            icon("arrow-up-right")
        ))
    }

    fn walkthrough(&self, walkthrough: &Walkthrough) -> String {
        let title = walkthrough.title.escaped(self.english);
        let strategy = walkthrough.strategy.escaped(self.english);
        let summary = if self.english {
            format!(
                "{} steps · {} lines",
                walkthrough.steps.len(),
                walkthrough
                    .steps
                    .iter()
                    .map(|step| step.lines)
                    .sum::<usize>()
            )
        } else {
            format!(
                "{} 步 · {} 行推导",
                walkthrough.steps.len(),
                walkthrough
                    .steps
                    .iter()
                    .map(|step| step.lines)
                    .sum::<usize>()
            )
        };
        let read = self.text("阅读完整逐步证明", "Read full step-by-step proof");
        let outline = self.text("证明主线", "Proof outline");
        let sha = html(&walkthrough.proof_sha256);
        let mut stages = String::new();
        let positions: HashMap<_, _> = walkthrough
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| (step.id.as_str(), i + 1))
            .collect();
        for (index, stage) in walkthrough.stages.iter().enumerate() {
            let Some(first) = stage.step_ids.first() else {
                continue;
            };
            let Some(last) = stage.step_ids.last() else {
                continue;
            };
            let (Some(start), Some(end)) =
                (positions.get(first.as_str()), positions.get(last.as_str()))
            else {
                continue;
            };
            let range = if start == end {
                format!("{start:02}")
            } else {
                format!("{start:02}–{end:02}")
            };
            write!(stages, r#"<li><button type="button" data-proof-overview-stage="{index}" data-proof-overview-steps="{}" data-open-reading-step="proof-derivation-{}" data-open-reading-sha="{sha}"><span class="proof-overview-range">{range}</span><span class="proof-overview-copy"><strong>{}</strong><span>{}</span></span><span class="proof-overview-link" aria-hidden="true">↗</span></button></li>"#,
                html(&stage.step_ids.join(" ")), html(first), stage.title.escaped(self.english), stage.summary.escaped(self.english)).unwrap();
        }
        format!(
            r#"<div class="proof-walkthrough-digest" data-proof-walkthrough-digest="{}" data-proof-sha="{sha}">
    <div class="proof-walkthrough-digest-header">
      <h6>{title}</h6>
      <span class="proof-walkthrough-digest-meta">{summary}</span>
      <button type="button" class="button button-primary" data-tab="reading">{read} →</button>
    </div>
    <p class="proof-walkthrough-strategy">{strategy}</p>
    <ol class="proof-overview" aria-label="{outline}">{stages}</ol>
  </div>"#,
            html(&walkthrough.record_id)
        )
    }

    fn tasks(&self) -> Result<String, JsValue> {
        if self.run.tasks.is_empty() {
            return Ok(empty(self.text(
                "本轮没有保存任务拆分。",
                "No task decomposition was saved for this run.",
            )));
        }
        let note = self.text("阅读全部任务目标", "Read every task objective");
        let mut output = format!(
            r#"<details class="workflow-task-objectives"><summary>{note} ({})</summary><dl>"#,
            self.run.tasks.len()
        );
        for task in &self.run.tasks {
            let target = self.run.destination(&format!("task:{}", task.id), "");
            let objective = html(&archive_process_text::readable(&task.objective, u32::MAX));
            let mut dependencies = String::new();
            if !task.dependencies.is_empty() {
                write!(
                    dependencies,
                    r#"<div class="workflow-task-dependencies">{}"#,
                    self.text("依赖：", "Depends on: ")
                )
                .unwrap();
                for id in &task.dependencies {
                    write!(
                        dependencies,
                        "<button {}>{}</button>",
                        self.run.destination(&format!("task:{id}"), ""),
                        html(self.run.task_title(Some(id)))
                    )
                    .unwrap();
                }
                dependencies.push_str("</div>");
            }
            write!(output, r#"<div data-workflow-task="{}"><dt><button {target}>{}</button><span data-tone="{}">{}</span></dt><dd>{objective}{dependencies}</dd></div>"#,
                html(&task.id), html(&task.label), tone(&task.status), self.status(&task.status)?).unwrap();
        }
        output.push_str("</dl></details>");
        Ok(output)
    }

    fn plan(&self, parts: &Parts) -> Result<String, JsValue> {
        let mut rows = Vec::new();
        for (index, event) in self.run.events.iter().enumerate() {
            let Some(message) = event
                .message
                .as_deref()
                .filter(|message| !message.trim().is_empty())
            else {
                continue;
            };
            if event.kind != "plan-edit" {
                continue;
            }
            let step = format!("event:{index}");
            rows.push(format!(r#"<li class="workflow-record" data-workflow-entry="{step}"><div class="workflow-record-meta">{}</div><h6>{}</h6>{}<button class="workflow-record-link" {}>{}{}</button></li>"#,
                self.stamp(&event.at, None), self.text("调整任务计划", "Revise the task plan"), self.prose(message, None)?,
                self.run.destination("plan", &step), self.text("查看这次计划调整", "Inspect this plan revision"), icon("arrow-up-right")));
        }
        let edits = if rows.is_empty() {
            String::new()
        } else {
            records(&rows)
        };
        let heading = section_heading(
            if parts.walkthrough.is_some() {
                "02"
            } else {
                "01"
            },
            self.text("任务路线", "Task roadmap"),
            Some(self.run.tasks.len()),
        );
        let tip = self.text(
            "本轮保存的任务拆分与依赖",
            "The saved task decomposition and dependencies for this run",
        );
        let open = self.text("展开节点详情", "Open node details");
        let roadmap = &parts.roadmap;
        let tasks = self.tasks()?;
        Ok(format!(
            r#"<section class="workflow-section" id="global-plan" data-workflow-stage="plan">{heading}
    <div class="workflow-section-actions"><p>{tip}</p><button class="global-research" {}>{open}{}</button></div>
    {roadmap}
    {tasks}
    {edits}
  </section>"#,
            self.run.destination("problem", ""),
            icon("arrow-up-right")
        ))
    }

    fn findings(&self, walkthrough: Option<&Walkthrough>) -> Result<String, JsValue> {
        let mut research = Vec::new();
        let mut other = Vec::new();
        for delivery in self.run.deliveries() {
            match delivery.kind.as_str() {
                "research" | "progress" => research.push(delivery),
                "proof" | "failure" | "review" => {}
                _ => other.push(self.delivery(delivery)?),
            }
        }
        research.sort_by(|a, b| a.at.cmp(&b.at));
        let count = research.len();
        let heading = section_heading(
            if walkthrough.is_some() { "01" } else { "02" },
            self.text("研究发现与进展", "Research findings and progress"),
            Some(count),
        );
        let walkthrough = walkthrough
            .map(|walkthrough| {
                format!(
                    r#"{}<h6 class="workflow-journal-heading">{}<span>{count}</span></h6>"#,
                    self.walkthrough(walkthrough),
                    self.text("研究记录", "Research journal")
                )
            })
            .unwrap_or_default();
        let research = research
            .into_iter()
            .map(|delivery| self.delivery(delivery))
            .collect::<Result<Vec<_>, _>>()?;
        let research = if research.is_empty() {
            empty(self.text(
                "本轮没有保存研究发现正文。",
                "No research finding text was saved for this run.",
            ))
        } else {
            records(&research)
        };
        let other = if other.is_empty() {
            String::new()
        } else {
            records(&other)
        };
        let evidence = self.input.options.evidence.as_deref().unwrap_or_default();
        Ok(format!(
            r#"<section class="workflow-section" id="global-findings" data-workflow-stage="research">{heading}
    {walkthrough}
    {research}{other}{evidence}
  </section>"#
        ))
    }

    fn implementation(&self) -> Result<String, JsValue> {
        let mut rows = Vec::new();
        for delivery in self
            .run
            .deliveries()
            .iter()
            .filter(|item| matches!(item.kind.as_str(), "proof" | "failure"))
        {
            rows.push((delivery.at.as_str(), self.delivery(delivery)?));
        }
        for check in self.run.checks() {
            rows.push((check.at.as_str(), self.check(check)?));
        }
        rows.sort_by_key(|(at, _)| *at);
        let heading = section_heading(
            "03",
            self.text(
                "证明候选、检查与后续版本",
                "Proof candidates, checks and later versions",
            ),
            Some(rows.len()),
        );
        let rows = if rows.is_empty() {
            empty(self.text(
                "本轮没有保存证明候选或检查记录。",
                "No proof candidates or checks were saved for this run.",
            ))
        } else {
            records(&rows.into_iter().map(|(_, row)| row).collect::<Vec<_>>())
        };
        Ok(format!(
            r#"<section class="workflow-section" id="global-implementation" data-workflow-stage="implementation">{heading}
    {rows}
  </section>"#
        ))
    }

    fn review(&self, status: &str) -> Result<String, JsValue> {
        let mut reviews: Vec<_> = self
            .run
            .deliveries()
            .iter()
            .filter(|item| item.kind == "review")
            .collect();
        reviews.sort_by(|a, b| a.at.cmp(&b.at));
        let body = if !reviews.is_empty() {
            records(
                &reviews
                    .into_iter()
                    .map(|delivery| self.delivery(delivery))
                    .collect::<Result<Vec<_>, _>>()?,
            )
        } else if let Some(summary) = self
            .run
            .review
            .as_ref()
            .and_then(|review| review.summary.as_deref())
            .filter(|summary| !summary.is_empty())
        {
            self.prose(summary, None)?
        } else {
            empty(self.text(
                "本轮没有保存独立审阅正文。",
                "No independent review text was saved for this run.",
            ))
        };
        let outcome = if self.input.is_final(self.run) {
            let acceptance = self.input.options.acceptance.clone().unwrap_or_else(|| {
                format!(
                    "<button {}>{}</button>",
                    self.run.destination("acceptance", ""),
                    self.text(
                        "完整原题通过 · 查看证明与验收",
                        "Original problem accepted · inspect proof and acceptance"
                    )
                )
            });
            format!(r#"<div class="global-final-badge">{acceptance}</div>"#)
        } else {
            format!(
                r#"<div class="workflow-run-outcome"><strong>{status}</strong>{}<button class="global-outcome" {}>{}{}</button></div>"#,
                self.prose(self.run.reason.as_deref().unwrap_or_default(), None)?,
                self.run.destination("end", ""),
                self.text("查看本轮结束记录", "Inspect the run outcome"),
                icon("arrow-up-right")
            )
        };
        let heading = section_heading(
            "04",
            self.text("审阅与原题验收", "Review and original-problem acceptance"),
            None,
        );
        Ok(format!(
            r#"<section class="workflow-section" id="global-review" data-workflow-stage="review">{heading}
    {body}
    {outcome}
  </section>"#
        ))
    }

    fn run_name(&self, index: usize) -> String {
        let number = index + 1;
        if self.english {
            format!("Run {number}")
        } else {
            format!("第 {number} 轮")
        }
    }

    fn history(&self) -> Result<String, JsValue> {
        let mut date_label = self.run.started_at.as_deref().map(date).unwrap_or_default();
        if self
            .run
            .started_at
            .as_deref()
            .is_some_and(|at| !at.is_empty())
        {
            date_label.push_str(" UTC");
        }
        if self.index != 0 {
            let common = retained(self.input.runs[self.index - 1].checks(), self.run.checks());
            if common != 0 {
                if self.english {
                    write!(
                        date_label,
                        " · {common} checked sources match the previous run"
                    )
                    .unwrap();
                } else {
                    write!(date_label, " · {common} 份检查源码与前轮相同").unwrap();
                }
            }
        }
        let mut lanes = String::new();
        for (index, run) in self.input.runs.iter().enumerate() {
            let final_run = self.input.is_final(run);
            let status = match (final_run, run.result_status.as_deref(), run.phase.as_str()) {
                (true, _, _) => self.text("最终通过", "Accepted").to_owned(),
                (_, Some("evaluated_passed"), _) => self.text("本轮通过", "Run passed").to_owned(),
                (_, Some("limit_reached"), _) => self.text("未完成", "Incomplete").to_owned(),
                (_, _, "prepared") => self.text("准备", "Prepared").to_owned(),
                _ => self.status(run.status())?,
            };
            let id = html(&run.run_id);
            let selected = index == self.index;
            write!(lanes, r#"<li class="global-run-lane" data-global-run-id="{id}" data-final="{final_run}"><button data-global-select="{id}" aria-pressed="{selected}"><span>{}</span><strong>{status}</strong>{}</button></li>"#,
                self.run_name(index), icon("arrow-right")).unwrap();
        }
        let title = self.text("历次运行", "Recorded runs");
        Ok(format!(
            r#"<details class="global-history-panel"><summary>{title}<span>{}</span></summary><div class="global-history-content"><p>{date_label}</p><nav class="global-history" aria-label="{title}"><ol class="global-run-lanes">{lanes}</ol></nav></div></details>"#,
            self.input.runs.len()
        ))
    }

    fn render(&self, parts: Parts) -> Result<String, JsValue> {
        let has_walkthrough = parts.walkthrough.is_some();
        let origin = if has_walkthrough {
            String::new()
        } else {
            format!(
                r#"<div class="global-trajectory-origin">{}<p>{}</p></div>"#,
                icon("book-open"),
                html(&self.input.summary)
            )
        };
        let (status_tone, status) = if self.input.is_final(self.run) {
            (
                "passed",
                self.text("本地验收通过", "Locally accepted").to_owned(),
            )
        } else {
            (tone(self.run.status()), self.status(self.run.status())?)
        };
        let heading = self.run_name(self.index);
        let history = self.history()?;
        let route = &parts.route;
        let plan = ("global-plan", self.text("任务路线", "Task roadmap"));
        let (first, second) = if has_walkthrough {
            (
                ("global-findings", self.text("逐步推导", "Proof derivation")),
                plan,
            )
        } else {
            (
                plan,
                (
                    "global-findings",
                    self.text("研究发现", "Research findings"),
                ),
            )
        };
        let mut stages = String::new();
        for (index, (id, label)) in [
            first,
            second,
            (
                "global-implementation",
                self.text("证明与检查", "Proofs and checks"),
            ),
            (
                "global-review",
                self.text("审阅与验收", "Review and acceptance"),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            write!(
                stages,
                r#"<button data-global-scroll="{id}"><span>0{}</span>{label}{}</button>"#,
                index + 1,
                icon("chevron-right")
            )
            .unwrap();
        }
        let plan = self.plan(&parts)?;
        let findings = self.findings(parts.walkthrough.as_ref())?;
        let sections = if has_walkthrough {
            findings + &plan
        } else {
            plan + &findings
        };
        let implementation = self.implementation()?;
        let review = self.review(&status)?;
        Ok(format!(
            r#"<section class="process-global-trajectory" aria-label="{}">
    {origin}
    <article class="global-workflow" data-global-selected-run="{}"><header class="global-workflow-heading"><div><h5>{heading}</h5><span data-tone="{status_tone}">{status}</span></div>
      {history}
    </header>
      {route}
      <nav class="global-workflow-stages" aria-label="{}">{stages}</nav>
      {sections}
      {implementation}
      {review}
    </article>
  </section>"#,
            self.text("整题全局轨迹", "Whole-problem trajectory"),
            html(&self.run.run_id),
            self.text("研究流程阶段", "Workflow stages")
        ))
    }
}

fn delivery_note(delivery: &str, english: bool) -> Option<&'static str> {
    static NOTES: OnceLock<HashMap<String, String>> = OnceLock::new();
    if english {
        return None;
    }
    NOTES
        .get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../docs/web/archive-workflow-notes.json"
            ))
            .expect("archive delivery notes are valid JSON")
        })
        .get(delivery)
        .map(String::as_str)
}

fn solution_route(record: &Value, run: Option<&Run>) -> String {
    let id = html(record["id"].as_str().unwrap_or_default());
    let run_id = html(run.map(|run| run.run_id.as_str()).unwrap_or_default());
    let mode = if run.is_some() { "recorded" } else { "source" };
    format!(
        r#"<div data-solution-route data-solution-route-record="{id}" data-solution-route-run="{run_id}" data-solution-route-mode="{mode}"></div>"#
    )
}

fn walkthrough(record: &Value, process: &Value, run: &Run) -> Result<Option<Walkthrough>, JsValue> {
    let walkthrough = &process["walkthrough"];
    let campaign = &record["campaign"];
    let Some(digest) = walkthrough["proofSha256"].as_str() else {
        return Ok(None);
    };
    if walkthrough["recordId"] == record["id"]
        && walkthrough["runId"].as_str() == Some(run.run_id.as_str())
        && walkthrough["runId"] == campaign["runId"]
        && campaign["proofSha256"].as_str() == Some(digest)
        && process["sources"][digest].is_object()
    {
        return Walkthrough::deserialize(walkthrough)
            .map(Some)
            .map_err(|error| JsValue::from_str(&error.to_string()));
    }
    Ok(None)
}

fn render_with_options(
    record: &Value,
    process: &Value,
    english: bool,
    options: Options,
    status_label: Option<&Function>,
) -> Result<String, JsValue> {
    let archived_runs = process["runs"].as_array().ok_or("Missing archive runs")?;
    let mut runs = Vec::<Run>::deserialize(&process["runs"])
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    for (run, archived) in runs.iter_mut().zip(archived_runs) {
        if let Some(tasks) = archived["tasks"].as_array() {
            for (task, archived) in run.tasks.iter_mut().zip(tasks) {
                task.label = task_label(archived, english);
            }
        }
    }
    let source_paths = process["sources"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(digest, source)| Some((digest.clone(), source["path"].as_str()?.to_owned())))
        .collect();
    let input = Input {
        summary: record["summary"].as_str().unwrap_or_default().to_owned(),
        final_run: record["campaign"]["runId"].as_str().map(str::to_owned),
        source_paths,
        runs,
        options,
    };
    let index = input.selected_run_index();
    let Some(index) = index else {
        return Ok(solution_route(record, None));
    };
    let run = &input.runs[index];
    let archived = &archived_runs[index];
    let model = build_model(archived, input.final_run.as_deref(), english)?;
    let parts = Parts {
        roadmap: render_model(&model, archived, "", english, None, &archive_roadmap_mode())?,
        route: solution_route(record, Some(run)),
        walkthrough: walkthrough(record, process, run)?,
    };
    Renderer {
        run,
        input: &input,
        index,
        english,
        earlier_deliveries: input.runs[..index]
            .iter()
            .flat_map(Run::deliveries)
            .map(|delivery| delivery.id.as_str())
            .collect(),
        status_label,
    }
    .render(parts)
}

pub(crate) fn render(
    record: &Value,
    process: &Value,
    english: bool,
    run: Option<&str>,
    acceptance: &str,
    evidence: &str,
) -> Result<String, JsValue> {
    render_with_options(
        record,
        process,
        english,
        Options {
            run: run.map(str::to_owned),
            acceptance: Some(acceptance.to_owned()),
            evidence: Some(evidence.to_owned()),
        },
        None,
    )
}

#[wasm_bindgen]
pub fn render_global_trajectory(
    record: &str,
    process: &str,
    english: bool,
    run: Option<String>,
    acceptance: Option<String>,
    evidence: Option<String>,
    status_label: Option<Function>,
) -> Result<String, JsValue> {
    render_with_options(
        &read(record)?,
        &read(process)?,
        english,
        Options {
            run,
            acceptance,
            evidence,
        },
        status_label.as_ref(),
    )
}
