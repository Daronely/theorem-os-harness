use crate::{
    browser_translate::translated, markup_text::escape_html as escape,
    workbench_messages::localize_text,
};
use js_sys::Function;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlElement};

#[derive(Deserialize)]
struct Observation {
    workers: Vec<Worker>,
    tasks: Vec<Task>,
    waiting: Option<Waiting>,
}

#[derive(Deserialize)]
struct Task {
    id: String,
    theorem: Option<String>,
    objective: String,
}

#[derive(Deserialize)]
struct Waiting {
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Worker {
    id: String,
    role: String,
    session_role: Option<String>,
    phase: String,
    turns: u64,
    task: Option<String>,
    scheduling: Option<Scheduling>,
    dispatch_wait: Option<Value>,
    last_failure: Option<Value>,
    recovery: Option<Value>,
}

#[derive(Deserialize)]
struct Scheduling {
    status: String,
}

pub(super) fn role_label(role: &str) -> &str {
    match role {
        "lead" => "Lead",
        "researcher" => "Researcher",
        "prover" => "Prover",
        "engineer" => "Engineer",
        "reviewer" => "Reviewer",
        role => role,
    }
}

pub(super) fn worker_names<'a>(
    workers: impl Iterator<Item = (&'a str, &'a str)> + Clone,
) -> HashMap<&'a str, String> {
    let mut counts = HashMap::new();
    for (_, role) in workers.clone().filter(|(_, role)| !role.is_empty()) {
        *counts.entry(role_label(role)).or_insert(0) += 1;
    }
    let mut seen = HashMap::new();
    workers
        .filter(|(_, role)| !role.is_empty())
        .map(|(id, role)| {
            let role = role_label(role);
            let name = if counts[role] > 1 {
                let index = seen.entry(role).or_insert(0);
                *index += 1;
                format!("{role} {index}")
            } else {
                role.to_owned()
            };
            (id, name)
        })
        .collect()
}

impl Worker {
    fn scheduling(&self) -> Option<&str> {
        Some(self.scheduling.as_ref()?.status.as_str())
    }

    fn phase_label(&self, translate: &Function) -> String {
        let key = match self.phase.as_str() {
            "prepared" => "已准备",
            "running" => "研究中",
            "checking" => "检查中",
            "evaluating" => "验收中",
            "finished" => "已结束",
            phase => return phase.to_owned(),
        };
        translated(translate, key, &[])
    }
}

fn element(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| format!("Missing agent panel element: {selector}").into())
}

fn text(node: &Element, value: &str) {
    if node.text_content().as_deref() != Some(value) {
        node.set_text_content(Some(value));
    }
}

struct AgentCard {
    node: Element,
    task: Option<String>,
}

impl AgentCard {
    fn new(root: &Element, worker: &Worker, translate: &Function) -> Result<Self, JsValue> {
        let document = root.owner_document().ok_or("Missing workbench document")?;
        let t = |key| escape(&translated(translate, key, &[]));
        let id = escape(&worker.id);
        let node = document.create_element("article")?;
        node.set_class_name("collab-agent");
        node.set_attribute("data-worker-id", &worker.id)?;
        node.set_inner_html(&format!(
            r#"<div class="collab-section-heading"><strong><span class="collab-agent-dot" aria-hidden="true"></span>{id}</strong><span class="collab-agent-actions">
                <button type="button" class="text-button" data-collab-deliveries-worker="{id}" data-focus-key="deliveries-worker-{id}">{}</button>
                <button type="button" class="text-button" data-collab-guide-worker="{id}" data-focus-key="guide-worker-{id}">{}</button></span></div>
                <span class="collab-eyebrow" data-worker-role></span>
                <dl class="collab-facts" data-worker-facts>
                  <div><dt>{}</dt><dd data-worker-fact="scheduling"></dd></div>
                  <div><dt>{}</dt><dd data-worker-fact="phase"></dd></div>
                  <div><dt>{}</dt><dd data-worker-fact="turns"></dd></div>
                </dl>
                <div class="collab-agent-assignment"><span>{}</span><span class="collab-agent-idle">{}</span></div>"#,
            t("交付"), t("指导"), t("调度"), t("会话阶段"), t("轮次"), t("当前任务"), t("未分配"),
        ));
        Ok(Self { node, task: None })
    }

    fn update(&mut self, worker: &Worker, translate: &Function) -> Result<(), JsValue> {
        let t = |key| translated(translate, key, &[]);
        let role = role_label(&worker.role);
        let session = worker
            .session_role
            .as_deref()
            .map(role_label)
            .map(str::to_owned)
            .unwrap_or_else(|| t("无当前会话"));
        let scheduling = worker.scheduling();
        let scheduling_label = match scheduling {
            Some("working") => t("工作中"),
            Some("preparing") => t("准备中"),
            Some("stopping") => t("停止中"),
            Some("idle") => t("空闲"),
            Some("stopped") => t("已停止"),
            None => t("未记录"),
            Some(code) => code.to_owned(),
        };
        self.node
            .set_attribute("data-agent-state", scheduling.unwrap_or("unknown"))?;
        for (selector, value) in [
            ("[data-worker-role]", format!("{role} / {session}")),
            ("[data-worker-fact=scheduling]", scheduling_label),
            ("[data-worker-fact=phase]", worker.phase_label(translate)),
            ("[data-worker-fact=turns]", worker.turns.to_string()),
        ] {
            text(&element(&self.node, selector)?, &value);
        }

        let task = worker.task.as_deref().filter(|task| !task.is_empty());
        if self.task.as_deref() != task {
            let assignment = element(&self.node, ".collab-agent-assignment")?;
            if let Some(task) = task {
                let button = match assignment.query_selector("[data-worker-task]")? {
                    Some(button) => button,
                    None => {
                        element(&assignment, ".collab-agent-idle")?.remove();
                        let node = assignment
                            .owner_document()
                            .unwrap()
                            .create_element("button")?;
                        node.set_class_name("text-button");
                        node.set_attribute("type", "button")?;
                        node.set_attribute("data-worker-task", "")?;
                        node.set_attribute("data-focus-key", &format!("agent-task-{}", worker.id))?;
                        assignment.append_child(&node)?;
                        node
                    }
                };
                button.set_attribute("data-collab-task", task)?;
                button.set_attribute(
                    "aria-label",
                    &translated(translate, "查看任务 {0}", &[task]),
                )?;
                text(&button, &format!("{task} →"));
            } else {
                element(&assignment, "[data-worker-task]")?.remove();
                let idle = assignment
                    .owner_document()
                    .unwrap()
                    .create_element("span")?;
                idle.set_class_name("collab-agent-idle");
                idle.set_text_content(Some(&t("未分配")));
                assignment.append_child(&idle)?;
            }
            self.task = task.map(str::to_owned);
        }

        let wait = worker.dispatch_wait.as_ref().and_then(|wait| {
            let title = match wait.get("status")?.as_str()? {
                "unknown" => return None,
                "recorded" => t("已记录"),
                "stale" => t("记录已过期"),
                status => status.to_owned(),
            };
            Some((translated(translate, "等待原因 · {0}", &[&title]), wait))
        });
        let mut cursor = element(&self.node, ".collab-agent-assignment")?.next_element_sibling();
        for (kind, detail) in [
            ("wait", wait),
            (
                "failure",
                worker
                    .last_failure
                    .as_ref()
                    .map(|value| (t("最近故障"), value)),
            ),
            (
                "recovery",
                worker.recovery.as_ref().map(|value| (t("恢复状态"), value)),
            ),
        ] {
            let previous = self
                .node
                .query_selector(&format!("[data-worker-detail={kind}]"))?;
            let Some((title, value)) = detail else {
                if let Some(node) = previous {
                    if cursor.as_ref() == Some(&node) {
                        cursor = node.next_element_sibling();
                    }
                    node.remove();
                }
                continue;
            };
            let detail = match previous {
                Some(node) => node,
                None => {
                    let node = self
                        .node
                        .owner_document()
                        .unwrap()
                        .create_element("details")?;
                    node.set_class_name("collab-detail");
                    node.set_attribute("data-worker-detail", kind)?;
                    node.set_attribute("data-detail-key", &format!("{kind}-{}", worker.id))?;
                    node.set_inner_html(
                        r#"<summary></summary><pre class="collab-code" tabindex="0"></pre>"#,
                    );
                    node
                }
            };
            text(&element(&detail, "summary")?, &title);
            let value = match value.as_str() {
                Some(value) => value.to_owned(),
                None => serde_json::to_string_pretty(value).unwrap_or_default(),
            };
            text(&element(&detail, "pre")?, &value);
            if cursor.as_ref() != Some(&detail) {
                self.node.insert_before(&detail, cursor.as_deref())?;
            }
            cursor = detail.next_element_sibling();
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct WorkbenchAgentPanels {
    agents: Element,
    now: Element,
    translate: Function,
    english: bool,
    cards: HashMap<String, AgentCard>,
    now_markup: Option<String>,
}

#[wasm_bindgen]
impl WorkbenchAgentPanels {
    #[wasm_bindgen(constructor)]
    pub fn new(root: &Element, translate: Function, english: bool) -> Result<Self, JsValue> {
        Ok(Self {
            agents: element(root, "[data-collab-agents]")?,
            now: element(root, "[data-collab-now]")?,
            translate,
            english,
            cards: HashMap::new(),
            now_markup: None,
        })
    }

    pub fn update(&mut self, observation: &str, ended: bool) -> Result<(), JsValue> {
        let observation: Observation = serde_json::from_str(observation)
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.draw_cards(&observation.workers)?;
        self.draw_now(&observation, ended)
    }
}

impl WorkbenchAgentPanels {
    fn draw_cards(&mut self, workers: &[Worker]) -> Result<(), JsValue> {
        if workers.is_empty() {
            if self.agents.first_element_child().is_none() || !self.cards.is_empty() {
                let message = escape(&translated(&self.translate, "尚无 Agent 调度记录", &[]));
                self.agents
                    .set_inner_html(&format!(r#"<p class="collab-help">{message}</p>"#));
                self.cards.clear();
            }
            return Ok(());
        }
        if self.cards.is_empty() {
            self.agents.set_text_content(None);
        }
        let mut previous = std::mem::take(&mut self.cards);
        let mut cursor = self.agents.first_element_child();
        for worker in workers {
            let mut card = match previous.remove(&worker.id) {
                Some(card) => card,
                None => AgentCard::new(&self.agents, worker, &self.translate)?,
            };
            card.update(worker, &self.translate)?;
            if cursor.as_ref() != Some(&card.node) {
                self.agents.insert_before(&card.node, cursor.as_deref())?;
            }
            cursor = card.node.next_element_sibling();
            self.cards.insert(worker.id.clone(), card);
        }
        for card in previous.into_values() {
            card.node.remove();
        }
        Ok(())
    }

    fn draw_now(&mut self, observation: &Observation, ended: bool) -> Result<(), JsValue> {
        let t = |key, args: &[&str]| escape(&translated(&self.translate, key, args));
        let mut markup = String::new();
        if let Some(waiting) = &observation.waiting {
            write!(
                markup,
                r#"<div class="collab-now-waiting"><strong>{}</strong>"#,
                t("研究正在等待新的数学输入", &[])
            )
            .unwrap();
            if !waiting.reason.is_empty() {
                write!(markup, "<p>{}</p>", escape(&waiting.reason)).unwrap();
            }
            write!(
                markup,
                r#"<p class="collab-help">{}</p></div>"#,
                t("可以在下方提供指导，补充思路或换一条路线。", &[])
            )
            .unwrap();
        }
        let working: Vec<_> = observation
            .workers
            .iter()
            .filter(|worker| worker.scheduling() == Some("working"))
            .collect();
        if working.is_empty() {
            if !ended {
                write!(
                    markup,
                    r#"<p class="collab-help">{}</p>"#,
                    t("现在没有 Agent 在工作。", &[])
                )
                .unwrap();
            }
        } else {
            let names = worker_names(
                observation
                    .workers
                    .iter()
                    .map(|worker| (worker.id.as_str(), worker.role.as_str())),
            );
            let tasks: HashMap<_, _> = observation
                .tasks
                .iter()
                .map(|task| (task.id.as_str(), task))
                .collect();
            markup.push_str(r#"<ul class="collab-now-list">"#);
            for worker in &working {
                let id = escape(&worker.id);
                let name = escape(
                    names
                        .get(worker.id.as_str())
                        .map_or(worker.id.as_str(), String::as_str),
                );
                let phase = escape(&worker.phase_label(&self.translate));
                write!(markup, r#"<li class="collab-now-worker"><span class="collab-now-who" title="{id}"><span class="collab-agent-dot" aria-hidden="true"></span>{name}<small>{phase}</small></span>"#).unwrap();
                if let Some(task_id) = worker.task.as_deref().filter(|id| !id.is_empty()) {
                    let task = tasks.get(task_id);
                    let name = task
                        .and_then(|task| task.theorem.as_deref())
                        .filter(|name| !name.is_empty())
                        .map_or(task_id, |name| name.rsplit('.').next().unwrap_or(name));
                    write!(markup, r#"<span class="collab-now-task"><button type="button" class="text-button" data-collab-task="{}" data-focus-key="now-task-{id}" aria-label="{}">{} →</button>"#,
                        escape(task_id), t("查看任务 {0}", &[name]), escape(name)).unwrap();
                    if let Some(task) = task.filter(|task| !task.objective.is_empty()) {
                        write!(
                            markup,
                            r#"<span class="collab-now-objective">{}</span>"#,
                            escape(&localize_text(self.english, &task.objective))
                        )
                        .unwrap();
                    }
                    markup.push_str("</span>");
                } else {
                    write!(
                        markup,
                        r#"<span class="collab-agent-idle">{}</span>"#,
                        t("未分配", &[])
                    )
                    .unwrap();
                }
                markup.push_str("</li>");
            }
            markup.push_str("</ul>");
        }
        let others = observation.workers.len() - working.len();
        if !ended && others > 0 {
            write!(
                markup,
                r#"<p class="collab-help">{}</p>"#,
                t(
                    "另有 {0} 个 Agent 空闲、准备中或已停止。",
                    &[&others.to_string()]
                )
            )
            .unwrap();
        }
        if self.now_markup.as_ref() != Some(&markup) {
            let focus_key = self
                .now
                .owner_document()
                .and_then(|doc| doc.active_element())
                .filter(|node| self.now.contains(Some(node)))
                .and_then(|node| node.get_attribute("data-focus-key"));
            self.now.set_inner_html(&markup);
            self.now_markup = Some(markup);
            if let Some(key) = focus_key {
                let buttons = self.now.query_selector_all("[data-focus-key]")?;
                for index in 0..buttons.length() {
                    if let Some(button) = buttons
                        .item(index)
                        .and_then(|node| node.dyn_into::<HtmlElement>().ok())
                        && button.get_attribute("data-focus-key").as_deref() == Some(&key)
                    {
                        let options = FocusOptions::new();
                        options.set_prevent_scroll(true);
                        button.focus_with_options(&options)?;
                        break;
                    }
                }
            }
        }
        Ok(())
    }
}
