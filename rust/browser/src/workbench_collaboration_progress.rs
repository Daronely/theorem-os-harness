use crate::{
    browser_translate::translated, markup_text::escape_html as escape,
    workbench_messages::localize_text, workbench_task_inspector::state_label,
};
use js_sys::Function;
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlElement};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    tasks: Vec<Task>,
    blockers: Vec<Blocker>,
    waiting: Option<String>,
    workers: usize,
    progress: Progress,
    scheduling: Scheduling,
}

#[derive(Deserialize)]
struct Task {
    id: String,
    version: String,
    kind: String,
    theorem: Option<String>,
    status: String,
    control: String,
    proof: Proof,
    finding: Option<String>,
    feedback: Option<String>,
}

#[derive(Deserialize)]
struct Proof {
    status: String,
}

impl Task {
    fn name(&self) -> &str {
        self.theorem
            .as_deref()
            .filter(|name| !name.is_empty())
            .and_then(|name| name.rsplit('.').next())
            .unwrap_or(&self.id)
    }

    fn is_proof(&self) -> bool {
        matches!(self.kind.as_str(), "goal" | "lemma")
    }

    fn state(&self) -> &str {
        if self.control == "active" {
            &self.status
        } else {
            &self.control
        }
    }

    fn is_stuck(&self) -> bool {
        matches!(self.state(), "blocked" | "paused" | "stopped")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Blocker {
    mechanism: String,
    task_id: String,
    task_digest: String,
    status: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    checked_proof_tasks: usize,
    conditional_proof_tasks: usize,
    completed_research_tasks: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Scheduling {
    working: usize,
    idle: usize,
    preparing: usize,
    stopping: usize,
    stopped: usize,
    observed_workers: usize,
}

impl Observation {
    fn proof_counts(&self) -> (usize, [(&'static str, &'static str, usize); 5]) {
        let (mut total, mut running, mut blocked, mut pending) = (0, 0, 0, 0);
        for task in self.tasks.iter().filter(|task| task.is_proof()) {
            total += 1;
            if matches!(task.proof.status.as_str(), "checked" | "conditional") {
                continue;
            }
            if matches!(task.state(), "running" | "delivered" | "integrated") {
                running += 1;
            } else if task.is_stuck() {
                blocked += 1;
            } else {
                pending += 1;
            }
        }
        (
            total,
            [
                ("checked", "已检查", self.progress.checked_proof_tasks),
                (
                    "conditional",
                    "有条件",
                    self.progress.conditional_proof_tasks,
                ),
                ("running", "进行中", running),
                ("blocked", "受阻或暂停", blocked),
                ("pending", "待调度", pending),
            ],
        )
    }

    fn agent_counts(&self) -> [(&'static str, &'static str, usize); 6] {
        let scheduling = &self.scheduling;
        [
            ("working", "工作中", scheduling.working),
            ("preparing", "准备中", scheduling.preparing),
            ("idle", "空闲", scheduling.idle),
            ("stopping", "停止中", scheduling.stopping),
            ("stopped", "已停止", scheduling.stopped),
            (
                "unscheduled",
                "未记录调度",
                self.workers.saturating_sub(scheduling.observed_workers),
            ),
        ]
    }
}

fn child(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| format!("Missing collaboration progress element: {selector}").into())
}

fn set_text(node: &Element, text: &str) {
    if node.text_content().as_deref() != Some(text) {
        node.set_text_content(Some(text));
    }
}

/// Retain each nonempty segment so changes in width animate in place.
fn meter(
    section: &Element,
    segments: &[(&str, &str, usize)],
    translate: &Function,
) -> Result<(), JsValue> {
    let document = section
        .owner_document()
        .ok_or("Missing workbench document")?;
    let bar = child(section, ".collab-meter")?;
    let legend = child(section, ".collab-meter-legend")?;
    let total: usize = segments.iter().map(|&(_, _, count)| count).sum();
    let mut bar_cursor = bar.first_element_child();
    let mut legend_cursor = legend.first_element_child();
    for &(key, label, count) in segments {
        let class = format!("collab-meter-{key}");
        let selector = format!(".{class}");
        let old_bar = bar.query_selector(&selector)?;
        let old_label = legend.query_selector(&selector)?;
        if count == 0 {
            for (old, cursor) in [(old_bar, &mut bar_cursor), (old_label, &mut legend_cursor)] {
                if let Some(old) = old {
                    if cursor.as_ref() == Some(&old) {
                        *cursor = old.next_element_sibling();
                    }
                    old.remove();
                }
            }
            continue;
        }
        let segment: HtmlElement = match old_bar {
            Some(node) => node.dyn_into()?,
            None => document.create_element("span")?.dyn_into()?,
        };
        segment.set_class_name(&class);
        segment.set_attribute("data-count", &count.to_string())?;
        segment.style().set_property(
            "width",
            &format!("{}%", count as f64 / total as f64 * 100.0),
        )?;
        let legend_item = match old_label {
            Some(node) => node,
            None => document.create_element("li")?,
        };
        legend_item.set_class_name(&class);
        let label = translated(translate, label, &[]);
        set_text(&legend_item, &format!("{label} {count}"));
        let segment: &Element = segment.as_ref();
        for (parent, node, cursor) in [
            (&bar, segment, &mut bar_cursor),
            (&legend, &legend_item, &mut legend_cursor),
        ] {
            if cursor.as_ref() != Some(node) {
                parent.insert_before(node, cursor.as_deref())?;
            }
            *cursor = node.next_element_sibling();
        }
    }
    Ok(())
}

#[wasm_bindgen]
pub struct WorkbenchCollaborationProgress {
    summary: Element,
    focus: HtmlElement,
    translate: Function,
    english: bool,
    observation: Option<Observation>,
    focus_markup: String,
}

#[wasm_bindgen]
impl WorkbenchCollaborationProgress {
    #[wasm_bindgen(constructor)]
    pub fn new(root: &Element, translate: Function, english: bool) -> Result<Self, JsValue> {
        Ok(Self {
            summary: child(root, "[data-collab-summary]")?,
            focus: child(root, "[data-collab-focus]")?.dyn_into()?,
            translate,
            english,
            observation: None,
            focus_markup: String::new(),
        })
    }

    pub fn set_observation(&mut self, json: &str) -> Result<(), JsValue> {
        self.observation =
            serde_json::from_str(json).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        Ok(())
    }

    pub fn update(&mut self, status: &str, result: Option<String>) -> Result<(), JsValue> {
        let accepted = status == "completed" && result.as_deref() == Some("evaluated_passed");
        let rejected = matches!(
            result.as_deref(),
            Some("evaluated_failed" | "evaluated_rejected")
        );
        let ended = !matches!(status, "queued" | "running");
        let t = |key| translated(&self.translate, key, &[]);
        let Some(observation) = &self.observation else {
            let message = t(match status {
                "queued" => "任务排队中。开始运行后，这里显示 Agent 的任务计划和进展。",
                "running" => "正在等待运行时任务计划。已有运行产物仍可从 Lean 源码和报告查看。",
                _ if accepted => {
                    "这次运行没有留下协作观察记录。完整原题已通过独立 Lean 验收，证明和验收记录见 Lean 源码与报告。"
                }
                _ => {
                    "这次运行没有留下协作观察记录。已有的源码、报告和活动可在 Lean 源码、报告与活动中查看。"
                }
            });
            if let Some(node) = self.summary.query_selector("[data-collab-empty]")? {
                set_text(&node, &message);
            } else {
                self.summary
                    .set_inner_html(r#"<div class="collab-empty" data-collab-empty></div>"#);
                set_text(&child(&self.summary, "[data-collab-empty]")?, &message);
            }
            return self.set_focus_markup(String::new());
        };
        self.render_summary(observation, accepted, rejected, ended)?;
        let markup = self.focus_markup(observation, accepted, ended);
        self.set_focus_markup(markup)
    }
}

impl WorkbenchCollaborationProgress {
    fn render_summary(
        &self,
        observation: &Observation,
        accepted: bool,
        rejected: bool,
        ended: bool,
    ) -> Result<(), JsValue> {
        let t = |key| translated(&self.translate, key, &[]);
        if self.summary.query_selector(".collab-metrics")?.is_none() {
            let html = |key| escape(&t(key));
            self.summary.set_inner_html(&format!(
                r#"<div class="collab-metrics">
                    <div data-summary-proof><span>{}</span><strong></strong><small></small>
                        <div class="collab-meter" data-meter="proof" aria-hidden="true"></div><ul class="collab-meter-legend"></ul>
                    </div>
                    <div data-summary-agents><span>{}</span><strong></strong><small></small>
                        <div class="collab-meter" data-meter="agents" aria-hidden="true"></div><ul class="collab-meter-legend"></ul>
                    </div>
                    <div><span>{}<span class="collab-expert-term"> S3</span></span>
                        <strong data-summary-verdict></strong><small>{}</small><small data-summary-research hidden></small>
                    </div>
                </div>"#,
                html("证明任务"), html("Agent 数量"), html("最终验收"), html("以完整报告独立判断"),
            ));
        }
        let proof = child(&self.summary, "[data-summary-proof]")?;
        let (total, proof_counts) = observation.proof_counts();
        let checked = observation.progress.checked_proof_tasks;
        let (proof_total, proof_detail) = if total == 0 {
            (t("未拆分"), t("直接证明完整原题"))
        } else {
            (format!("{checked} / {total}"), t("已记录检查"))
        };
        set_text(&child(&proof, "strong")?, &proof_total);
        set_text(&child(&proof, "small")?, &proof_detail);
        meter(&proof, &proof_counts, &self.translate)?;
        for selector in [".collab-meter", ".collab-meter-legend"] {
            child(&proof, selector)?.toggle_attribute_with_force("hidden", total == 0)?;
        }

        let agents = child(&self.summary, "[data-summary-agents]")?;
        let workers = observation.workers;
        let (agent_total, agent_detail) = if ended {
            (workers.to_string(), t("参与了这次研究"))
        } else {
            (
                format!("{} / {workers}", observation.scheduling.working),
                t("实际工作中"),
            )
        };
        set_text(&child(&agents, "strong")?, &agent_total);
        set_text(&child(&agents, "small")?, &agent_detail);
        if !ended {
            meter(&agents, &observation.agent_counts(), &self.translate)?;
        }
        for selector in [".collab-meter", ".collab-meter-legend"] {
            child(&agents, selector)?.toggle_attribute_with_force("hidden", ended)?;
        }

        let verdict = child(&self.summary, "[data-summary-verdict]")?;
        let (class, caption) = if accepted {
            ("collab-accepted", "验收通过")
        } else if rejected {
            ("collab-rejected", "验收未通过")
        } else if ended {
            ("", "没有验收结果")
        } else {
            ("", "尚未验收通过")
        };
        verdict.set_class_name(class);
        set_text(&verdict, &t(caption));
        let completed = observation.progress.completed_research_tasks;
        let research = child(&self.summary, "[data-summary-research]")?;
        research.toggle_attribute_with_force("hidden", completed == 0)?;
        if completed > 0 {
            set_text(
                &research,
                &translated(
                    &self.translate,
                    "研究任务已完成 {0} 项",
                    &[&completed.to_string()],
                ),
            );
        }
        Ok(())
    }

    fn focus_markup(&self, observation: &Observation, accepted: bool, ended: bool) -> String {
        let waiting = observation
            .waiting
            .as_deref()
            .map(|text| localize_text(self.english, text));
        let waiting = waiting
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        let blocker = observation
            .blockers
            .iter()
            .find(|blocker| !matches!(blocker.status.as_str(), "parked" | "superseded"));
        let mut stuck = observation
            .tasks
            .iter()
            .filter(|task| task.is_proof() && task.is_stuck())
            .take(4)
            .peekable();
        let t = |key| escape(&translated(&self.translate, key, &[]));
        let mut markup = String::new();
        if waiting.is_some() || blocker.is_some() || stuck.peek().is_some() {
            let title = t("卡在哪里");
            write!(markup, r#"<div class="collab-focus-stuck" role="group" aria-label="{title}"><strong>{title}</strong>"#).unwrap();
            if let Some(waiting) = waiting {
                write!(markup, "<p>{}</p>", escape(waiting)).unwrap();
            } else if let Some(blocker) = blocker {
                write!(markup, "<p><code>{}</code>", escape(&blocker.mechanism)).unwrap();
                if let Some(task) = observation
                    .tasks
                    .iter()
                    .find(|task| task.id == blocker.task_id)
                {
                    markup.push_str(" · ");
                    task_button(&mut markup, task, &blocker.task_digest);
                }
                markup.push_str("</p>");
            } else {
                markup.push_str(r#"<ul class="collab-focus-blocked">"#);
                for task in stuck {
                    markup.push_str("<li>");
                    task_button(&mut markup, task, &task.version);
                    let detail = task
                        .finding
                        .as_deref()
                        .filter(|text| !text.is_empty())
                        .or_else(|| task.feedback.as_deref().filter(|text| !text.is_empty()));
                    let detail = match detail {
                        Some(text) => localize_text(self.english, text).into_owned(),
                        None => state_label(&self.translate, task.state()),
                    };
                    write!(markup, "<span>{}</span></li>", escape(&detail)).unwrap();
                }
                markup.push_str("</ul>");
            }
            markup.push_str("</div>");
        }
        if ended {
            let next = t(if accepted {
                "原题已通过；可以归档这次的知识，或在此基础上继续新的题目。"
            } else {
                "这次运行结束时还没有通过验收的完整证明；证据保留在报告与源码中，可以在下方指导、提高预算后重跑，或从已有结果继续。"
            });
            write!(markup, r#"<p class="collab-focus-next">{next}</p>"#).unwrap();
        }
        markup
    }

    fn set_focus_markup(&mut self, markup: String) -> Result<(), JsValue> {
        self.focus.set_hidden(markup.is_empty());
        if self.focus_markup == markup {
            return Ok(());
        }
        let focused = self
            .focus
            .owner_document()
            .and_then(|document| document.active_element())
            .filter(|node| self.focus.contains(Some(node)));
        self.focus.set_inner_html(&markup);
        self.focus_markup = markup;
        if let Some(focused) = focused
            && let Some(id) = focused.get_attribute("data-collab-task")
            && let Some(version) = focused.get_attribute("data-task-version")
        {
            let selector = format!(
                r#"[data-collab-task="{}"][data-task-version="{}"]"#,
                web_sys::css::escape(&id),
                web_sys::css::escape(&version)
            );
            if let Some(button) = self
                .focus
                .query_selector(&selector)?
                .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                button.focus_with_options(&options)?;
            }
        }
        Ok(())
    }
}

fn task_button(markup: &mut String, task: &Task, version: &str) {
    write!(markup, r#"<button type="button" class="text-button" data-collab-task="{}" data-task-version="{}">{}</button>"#,
        escape(&task.id), escape(version), escape(task.name())).unwrap();
}
