use super::{array_field, field, has_plan_summary_content, summarize_plan_decision, task_id};
use crate::{browser::Listener, browser_prose::Prose, markup_text::escape_html as escape};
use js_sys::Function;
use std::{collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, EventTarget, FocusOptions, HtmlDetailsElement, HtmlElement};

fn text(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn first_text(value: &JsValue, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| text(value, key))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

fn strings(value: &JsValue, key: &str) -> Vec<String> {
    array_field(value, key)
        .iter()
        .filter_map(|item| item.as_string())
        .collect()
}

fn yes(value: &JsValue, key: &str) -> bool {
    field(value, key).is_truthy()
}

#[derive(Default, PartialEq, Eq)]
struct Content {
    html: String,
    rich: Vec<(String, bool)>,
}

impl Content {
    fn prose(&mut self, text: String, block: bool) -> String {
        let index = self.rich.len();
        self.rich.push((text, block));
        let tag = if block { "div" } else { "span" };
        format!(r#"<{tag} data-plan-summary-prose="{index}"></{tag}>"#)
    }

    fn paragraph(&mut self, class: &str, data: &str, text: &str) {
        let _ = write!(
            self.html,
            r#"<p class="{class}" {data}>{}</p>"#,
            escape(text)
        );
    }
}

struct PlanSummary {
    english: bool,
    can_open: bool,
    tasks: HashMap<String, JsValue>,
}

impl PlanSummary {
    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn task(&self, id: &str, fallback: Option<&JsValue>) -> String {
        let current = self.tasks.get(id);
        let name = current
            .or(fallback)
            .map(|task| text(task, "theoremName"))
            .filter(|name| !name.is_empty());
        let name = escape(name.as_deref().unwrap_or(id));
        if self.can_open && current.is_some() {
            format!(
                r#"<button class="text-button" type="button" data-plan-summary-task="{}">{name}</button>"#,
                escape(id)
            )
        } else {
            format!("<code>{name}</code>")
        }
    }

    fn task_list(&self, ids: &[String], delimiter: &str) -> String {
        ids.iter()
            .map(|id| self.task(id, None))
            .collect::<Vec<_>>()
            .join(delimiter)
    }

    fn field_name<'a>(&self, key: &'a str) -> &'a str {
        match key {
            "kind" => self.t("类型", "type"),
            "objective" => self.t("目标", "objective"),
            "dependsOn" => self.t("前置依赖", "dependencies"),
            "proofPath" => self.t("证明文件", "proof file"),
            "theoremName" => self.t("声明名称", "declaration"),
            "type" => self.t("Lean 类型", "Lean type"),
            "groupId" => self.t("分组", "group"),
            "sharing" => self.t("共享范围", "sharing"),
            "status" => self.t("调度状态", "scheduling"),
            "ownerId" => self.t("负责人", "owner"),
            "premises" => self.t("前提", "premises"),
            "conditional" => self.t("条件检查", "conditional checks"),
            "statementReview" => self.t("陈述审核", "statement review"),
            "informalStatement" => self.t("数学陈述", "mathematical statement"),
            "informalProof" => self.t("证明思路", "proof outline"),
            "citations" => self.t("引用", "citations"),
            "consumerGoalIds" => self.t("关联目标", "linked goals"),
            "reviewScope" => self.t("审核范围", "review scope"),
            "declaration" => self.t("声明种类", "declaration kind"),
            _ => key,
        }
    }

    fn change_label<'a>(&self, kind: &str) -> &'a str {
        match kind {
            "added" => self.t("新增", "Added"),
            "removed" => self.t("移除", "Removed"),
            _ => self.t("调整", "Changed"),
        }
    }

    fn counts(&self, changes: &[JsValue], comparison: &JsValue) -> String {
        let routes = yes(comparison, "routesChanged");
        let groups = yes(comparison, "groupsChanged");
        if changes.is_empty() && !routes && !groups {
            return self
                .t(
                    "与对照版本的任务和路线一致。",
                    "Tasks and routes match the comparison version.",
                )
                .into();
        }
        let count = |kind| {
            changes
                .iter()
                .filter(|change| text(change, "kind") == kind)
                .count()
        };
        let added = count("added");
        let changed = count("changed");
        let removed = count("removed");
        let mut label = if self.english {
            format!("{added} added · {changed} changed · {removed} removed")
        } else {
            format!("新增 {added} · 调整 {changed} · 移除 {removed}")
        };
        if routes {
            label.push_str(self.t(" · 路线有变化", " · routes changed"));
        }
        if groups {
            label.push_str(self.t(" · 分工有变化", " · assignments changed"));
        }
        label
    }

    fn draw_heading(&self, out: &mut Content, summary: &JsValue, mode: &str) {
        let goals = array_field(summary, "goals");
        let support = array_field(summary, "supportTasks").length();
        let goal_count = goals.length();
        let title = if mode == "edit" {
            self.t("这次调整", "This change")
        } else {
            self.t("计划要点", "Plan at a glance")
        };
        let counts = if self.english {
            format!("{goal_count} goals · {support} subtasks")
        } else {
            format!("{goal_count} 个目标 · {support} 个子任务")
        };
        let _ = write!(
            out.html,
            r#"<div class="decision-summary-heading"><strong>{title}</strong><span>{counts}</span></div>"#
        );
        for goal in goals.iter().take(2) {
            let prose = out.prose(
                first_text(&goal, &["informalStatement", "objective", "type", "id"]),
                false,
            );
            let _ = write!(
                out.html,
                r#"<div class="decision-summary-goal" translate="no">{prose}</div>"#
            );
        }
        let entries = array_field(summary, "entryTasks");
        if entries.length() != 0 && support > 0 {
            let label = self.t("从这里展开：", "Start from: ");
            let _ = write!(out.html, r#"<p class="decision-summary-entry">{label}"#);
            for (index, entry) in entries.iter().take(2).enumerate() {
                if index != 0 {
                    out.html.push_str(" · ");
                }
                let prose = out.prose(
                    first_text(&entry, &["informalStatement", "objective", "id"]),
                    false,
                );
                out.html.push_str(&prose);
            }
            if entries.length() > 2 {
                let more = if self.english {
                    format!(" and {} more starting points", entries.length() - 2)
                } else {
                    format!("等 {} 个起点", entries.length())
                };
                out.html.push_str(&more);
            }
            out.html.push_str("</p>");
        }
    }

    fn draw_tasks(&self, out: &mut Content, plan: &JsValue) {
        out.html.push_str(r#"<ol class="decision-summary-tasks">"#);
        for task in array_field(plan, "tasks").iter() {
            let name = self.task(&task_id(&task), None);
            let kind = match text(&task, "kind").as_str() {
                "goal" => self.t("原始目标", "Original goal"),
                "lemma" => self.t("引理", "Lemma"),
                "research" => self.t("研究", "Research"),
                _ => self.t("证明草图", "Proof sketch"),
            };
            let prose = out.prose(
                first_text(&task, &["informalStatement", "objective", "id"]),
                false,
            );
            let inputs = strings(&task, "dependsOn");
            let label = if inputs.is_empty() {
                self.t("无前置依赖", "No prerequisites")
            } else {
                self.t("先完成：", "Depends on: ")
            };
            let inputs = self.task_list(&inputs, " + ");
            let _ = write!(
                out.html,
                r#"<li><div>{name}<span>{kind}</span></div><div translate="no">{prose}</div><p>{label}{inputs}</p></li>"#
            );
        }
        out.html.push_str("</ol>");
    }

    fn draw_routes(&self, out: &mut Content, summary: &JsValue) {
        let routes = array_field(summary, "routes");
        if routes.length() == 0 {
            return;
        }
        let label = self.t("可选证明路线", "Alternative proof routes");
        let _ = write!(
            out.html,
            r#"<div class="decision-summary-routes"><strong>{label}</strong>"#
        );
        for route in routes.iter() {
            let id = escape(&text(&route, "id"));
            let inputs = self.task_list(&strings(&route, "prerequisiteTaskIds"), " + ");
            let arrow = if inputs.is_empty() { "" } else { " → " };
            let closing = self.task(&text(&route, "closingTaskId"), None);
            let target = self.task(&text(&route, "targetTaskId"), None);
            let _ = write!(
                out.html,
                "<p><code>{id}</code> · {inputs}{arrow}{closing} → {target}</p>"
            );
        }
        out.html.push_str("</div>");
    }

    fn draw_changes(&self, out: &mut Content, changes: &[JsValue]) {
        if changes.is_empty() {
            return;
        }
        out.html.push_str(r#"<ul class="decision-summary-diff">"#);
        for change in changes {
            let kind = text(change, "kind");
            let label = self.change_label(&kind);
            let before = field(change, "before");
            let after = field(change, "after");
            let task = self.task(&text(change, "taskId"), Some(&before));
            let fields = strings(change, "fields");
            let _ = write!(out.html, "<li><strong>{label} </strong>{task}");
            if !fields.is_empty() {
                let labels = fields
                    .iter()
                    .map(|key| self.field_name(key))
                    .collect::<Vec<_>>()
                    .join(self.t("、", ", "));
                let _ = write!(out.html, "<span> · {}</span>", escape(&labels));
            }
            if fields.iter().any(|key| key == "dependsOn") {
                let dependencies = |item: &JsValue| {
                    let ids = strings(item, "dependsOn");
                    if ids.is_empty() {
                        "∅".into()
                    } else {
                        escape(&ids.join(" + "))
                    }
                };
                let label = self.t("前置依赖：", "Dependencies: ");
                let _ = write!(
                    out.html,
                    "<p>{label}<code>{}</code> → <code>{}</code></p>",
                    dependencies(&before),
                    dependencies(&after)
                );
            }
            out.html.push_str("</li>");
        }
        out.html.push_str("</ul>");
    }

    fn impact_heading(&self, impact: &JsValue) -> String {
        let status = text(impact, "status");
        let label = match status.as_str() {
            "preview" => self.t("预览影响", "Previewed impact"),
            "received" => self.t("等待应用", "Awaiting application"),
            "applied" => self.t("计划已应用", "Plan applied"),
            "rejected" => self.t("调整未应用", "Change rejected"),
            "stale" => self.t(
                "草稿已变化，请重新预览影响。",
                "The draft changed. Preview its impact again.",
            ),
            _ => self.t("应用情况待核对", "Application unconfirmed"),
        };
        let mut label = label.to_owned();
        if yes(impact, "affectedTaskIds") {
            let count = array_field(impact, "affectedTaskIds").length();
            let count_label = if self.english {
                format!(" · {count} tasks affected")
            } else {
                format!(" · 涉及 {count} 个任务")
            };
            label.push_str(&count_label);
        }
        label
    }

    fn draw_impact(&self, out: &mut Content, impact: &JsValue) {
        if yes(impact, "affectedTaskIds") {
            let ids = strings(impact, "affectedTaskIds");
            let label = self.t(
                "预览或应用回执中的关联任务：",
                "Tasks named by the preview or application receipt: ",
            );
            let tasks = if ids.is_empty() {
                self.t("无", "None").into()
            } else {
                self.task_list(&ids, " · ")
            };
            let _ = write!(out.html, "<p>{label}{tasks}</p>");
        }
        let recheck = field(impact, "recheck");
        if recheck.is_truthy() {
            let label = self.t("重新检查记录", "Recheck record");
            let status = escape(&text(&recheck, "status"));
            let _ = write!(
                out.html,
                r#"<div class="decision-summary-recheck" data-decision-recheck><strong>{label} · {status}</strong><ul>"#
            );
            for item in array_field(&recheck, "tasks").iter() {
                let task = self.task(&text(&item, "taskId"), None);
                let digest = escape(&text(&item, "taskDigest"));
                let status = escape(&text(&item, "status"));
                let _ = write!(out.html, "<li>{task} · <code>{digest}</code> · {status}");
                let reason = text(&item, "reason");
                if !reason.is_empty() {
                    let _ = write!(out.html, "<p>{}</p>", escape(&reason));
                }
                out.html.push_str("</li>");
            }
            out.html.push_str("</ul></div>");
        }
    }

    fn draw_facts(
        &self,
        out: &mut Content,
        summary: &JsValue,
        comparison: &JsValue,
        version: &str,
    ) {
        let label = self.t("计划版本", "Plan version");
        let _ = write!(
            out.html,
            r#"<dl class="decision-summary-facts"><div><dt>{label}</dt><dd><code>{}</code></dd></div>"#,
            escape(version)
        );
        if comparison.is_truthy() {
            let label = self.t("对照版本", "Compared with");
            let version = escape(&text(comparison, "version"));
            let _ = write!(
                out.html,
                "<div><dt>{label}</dt><dd><code>{version}</code></dd></div>"
            );
        }
        let label = self.t("调整理由", "Reason for this plan");
        let reason = field(summary, "reason");
        let _ = write!(out.html, "<div><dt>{label}</dt><dd>");
        if reason.is_truthy() {
            let prose = out.prose(text(&reason, "text"), true);
            let _ = write!(
                out.html,
                "{prose}<span>{}</span>",
                escape(&text(&reason, "source"))
            );
        } else {
            out.html.push_str(self.t("暂无记录", "Not recorded"));
        }
        out.html.push_str("</dd></div></dl>");
    }

    fn render(&self, props: &JsValue, plan: &JsValue) -> Result<Content, JsValue> {
        let mut out = Content::default();
        let version = text(plan, "baseVersion");
        let expected = text(props, "expectedVersion");
        if !plan.is_truthy() || (!expected.is_empty() && expected != version) {
            out.paragraph(
                "decision-summary-empty",
                "data-decision-summary-waiting",
                self.t(
                    "正在读取此版本的计划。",
                    "Loading this version of the plan.",
                ),
            );
            return Ok(out);
        }
        if !has_plan_summary_content(plan) {
            out.paragraph(
                "decision-summary-empty",
                "data-decision-summary-incomplete",
                self.t(
                    "补全任务与依赖后，可查看计划摘要。",
                    "Complete the tasks and dependencies to review the plan summary.",
                ),
            );
            return Ok(out);
        }
        let summary = summarize_plan_decision(
            plan,
            &field(props, "previousPlan"),
            &field(props, "impact"),
            &field(props, "reason"),
        )?;
        let comparison = field(&summary, "comparison");
        let changes: Vec<_> = array_field(&comparison, "changes").iter().collect();
        let impact = field(&summary, "impact");
        let _ = write!(
            out.html,
            r#"<section class="decision-summary" data-decision-summary data-plan-version="{}">"#,
            escape(&version)
        );
        self.draw_heading(&mut out, &summary, &text(props, "mode"));
        if comparison.is_truthy() {
            out.paragraph(
                "decision-summary-change",
                "data-decision-summary-changes",
                &self.counts(&changes, &comparison),
            );
        }
        if impact.is_truthy() {
            let data = format!(
                r#"data-decision-impact="{}""#,
                escape(&text(&impact, "status"))
            );
            out.paragraph(
                "decision-summary-impact",
                &data,
                &self.impact_heading(&impact),
            );
        }
        let label = self.t(
            "查看任务衔接与调整详情",
            "Review task connections and changes",
        );
        let _ = write!(
            out.html,
            r#"<details class="decision-summary-details" data-decision-summary-details data-detail-key="decision-summary"><summary>{label}</summary>"#
        );
        self.draw_facts(&mut out, &summary, &comparison, &version);
        self.draw_tasks(&mut out, plan);
        self.draw_routes(&mut out, &summary);
        self.draw_changes(&mut out, &changes);
        self.draw_impact(&mut out, &impact);
        out.html.push_str("</details></section>");
        Ok(out)
    }
}

#[wasm_bindgen]
pub struct PlanDecisionSummaryView {
    root: Element,
    english: bool,
    last: Option<Content>,
    prose: Rc<Prose>,
    _click: Listener,
}

#[wasm_bindgen]
impl PlanDecisionSummaryView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element, english: bool, open_task: Function) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = root.owner_document().ok_or("Missing plan document")?;
        let click = Listener::new(EventTarget::from(root.clone()), "click", move |event| {
            let task = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| {
                    target
                        .closest("button[data-plan-summary-task]")
                        .ok()
                        .flatten()
                })
                .and_then(|target| target.get_attribute("data-plan-summary-task"));
            if let Some(task) = task
                && let Err(error) = open_task.call1(&JsValue::UNDEFINED, &task.into())
            {
                wasm_bindgen::throw_val(error);
            }
        })?;
        Ok(Self {
            root,
            english,
            last: None,
            prose: Prose::workbench(window, document)?,
            _click: click,
        })
    }

    pub fn update(&mut self, props: &JsValue, can_open: bool) -> Result<(), JsValue> {
        let plan = field(props, "plan");
        let renderer = PlanSummary {
            english: self.english,
            can_open,
            tasks: array_field(&plan, "tasks")
                .iter()
                .map(|task| (task_id(&task), task))
                .collect(),
        };
        let content = renderer.render(props, &plan)?;
        if self.last.as_ref() == Some(&content) {
            return Ok(());
        }
        let details = || -> Option<HtmlDetailsElement> {
            self.root
                .query_selector("[data-decision-summary-details]")
                .ok()
                .flatten()?
                .dyn_into()
                .ok()
        };
        let open = details().is_some_and(|details| details.open());
        let controls = || {
            self.root
                .query_selector_all("summary, button[data-plan-summary-task]")
        };
        let active = self
            .root
            .owner_document()
            .and_then(|document| document.active_element());
        let previous = controls()?;
        let focus = active.and_then(|active| {
            (0..previous.length())
                .filter_map(|index| previous.item(index))
                .filter(|node| node.node_name() == active.node_name())
                .filter_map(|node| node.dyn_into::<Element>().ok())
                .filter(|node| {
                    node.get_attribute("data-plan-summary-task")
                        == active.get_attribute("data-plan-summary-task")
                })
                .position(|node| node == active)
                .map(|index| {
                    (
                        active.node_name(),
                        active.get_attribute("data-plan-summary-task"),
                        index,
                    )
                })
        });
        self.root.set_inner_html(&content.html);
        if open && let Some(details) = details() {
            details.set_open(true);
        }
        if let Some((node_name, id, index)) = focus {
            let current = controls()?;
            if let Some(node) = (0..current.length())
                .filter_map(|index| current.item(index))
                .filter(|node| node.node_name() == node_name)
                .filter_map(|node| node.dyn_into::<HtmlElement>().ok())
                .filter(|node| node.get_attribute("data-plan-summary-task") == id)
                .nth(index)
            {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                node.focus_with_options(&options)?;
            }
        }
        let slots = self.root.query_selector_all("[data-plan-summary-prose]")?;
        for (index, (text, block)) in content.rich.iter().enumerate() {
            if let Some(slot) = slots.item(index as u32) {
                self.prose
                    .render_route(slot.unchecked_ref(), text, *block)?;
            }
        }
        self.last = Some(content);
        Ok(())
    }
}
