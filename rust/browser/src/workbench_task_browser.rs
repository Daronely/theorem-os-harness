use crate::{
    browser_translate::translated,
    markup_text::escape_html as escape,
    workbench_task_inspector::{kind_label, state_label},
    workbench_task_usage::{Usage, token_label},
};
use js_sys::{Function, JsString};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement, HtmlSelectElement};

#[derive(Default, Deserialize)]
struct Observation {
    tasks: Vec<Task>,
    routes: Vec<Route>,
    progress: Vec<Progress>,
    workers: Vec<Worker>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    version: String,
    kind: String,
    theorem: Option<String>,
    objective: String,
    #[serde(rename = "type")]
    lean_type: Option<String>,
    owner: Option<String>,
    group: String,
    status: String,
    control: String,
    proof: Proof,
    usage: Option<Usage>,
    planned_dependencies: Vec<String>,
}

#[derive(Deserialize)]
struct Proof {
    status: String,
}

#[derive(Deserialize)]
struct Worker {
    id: String,
    role: String,
}

impl Worker {
    fn role(&self) -> &str {
        match self.role.as_str() {
            "lead" => "Lead",
            "researcher" => "Researcher",
            "prover" => "Prover",
            "engineer" => "Engineer",
            "reviewer" => "Reviewer",
            role => role,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Feedback {
    task_id: String,
    task_version: String,
    total: u32,
    attention: u32,
}

impl Task {
    fn state(&self) -> &str {
        if self.control == "active" {
            &self.status
        } else {
            &self.control
        }
    }

    fn search_text(&self) -> JsString {
        JsString::from(format!(
            "{}\n{}\n{}\n{}\n{}",
            self.id,
            self.objective,
            self.lean_type.as_deref().unwrap_or_default(),
            self.owner.as_deref().unwrap_or_default(),
            self.group
        ))
        .to_locale_lower_case(None)
    }

    fn name(&self) -> &str {
        self.theorem
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| name.rsplit('.').next().unwrap_or_default())
            .unwrap_or(&self.id)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Route {
    id: String,
    target_task_id: String,
    prerequisite_task_ids: Vec<String>,
    closing_task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    route_id: String,
    ready: bool,
    remaining_prerequisite_task_ids: Vec<String>,
    closing_status: String,
    connection: String,
}

#[wasm_bindgen]
pub struct WorkbenchTaskBrowser {
    observation: Observation,
    search: Vec<JsString>,
    options_markup: Option<String>,
    route_markup: Option<String>,
    empty_markup: Option<String>,
    feedback: HashMap<(String, String), (u32, u32)>,
}

#[wasm_bindgen]
impl WorkbenchTaskBrowser {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self {
            observation: Observation::default(),
            search: Vec::new(),
            options_markup: None,
            route_markup: None,
            empty_markup: None,
            feedback: HashMap::new(),
        }
    }

    pub fn set_feedback(&mut self, values: &str) -> Result<(), JsValue> {
        let values: Vec<Feedback> =
            serde_json::from_str(values).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.feedback = values
            .into_iter()
            .map(|item| {
                (
                    (item.task_id, item.task_version),
                    (item.total, item.attention),
                )
            })
            .collect();
        Ok(())
    }

    pub fn project_cards(
        &self,
        visible: &str,
        selected: &str,
        version: Option<String>,
        translate: &Function,
        localize: &Function,
        english: bool,
    ) -> Result<String, JsValue> {
        let visible: Vec<String> = serde_json::from_str(visible)
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        let visible: HashSet<_> = visible.iter().map(String::as_str).collect();
        let tasks = &self.observation.tasks;
        let names: HashMap<_, _> = tasks
            .iter()
            .map(|task| (task.id.as_str(), task.name()))
            .collect();
        let mut role_counts = HashMap::new();
        for worker in &self.observation.workers {
            *role_counts.entry(worker.role()).or_insert(0u32) += 1;
        }
        let mut seen = HashMap::new();
        let mut owners = HashMap::new();
        for worker in &self.observation.workers {
            let role = worker.role();
            if role.is_empty() {
                continue;
            }
            let index = seen.entry(role).or_insert(0u32);
            *index += 1;
            let name = if role_counts[role] > 1 {
                format!("{role} {index}")
            } else {
                role.to_owned()
            };
            owners.insert(worker.id.as_str(), name);
        }
        let mut peak = 0.0_f64;
        let mut sum = None;
        for total in tasks.iter().filter_map(|task| task.usage.as_ref()?.total()) {
            peak = peak.max(total);
            sum = Some(sum.unwrap_or(0.0) + total);
        }
        let t = |key| translated(translate, key, &[]);
        let label = |value| token_label(value, english);
        let separator = t("、");
        let cards: Vec<Value> = tasks.iter().filter(|task| visible.contains(task.id.as_str())).map(|task| {
            let proof = &task.proof.status;
            let name = task.name();
            let owner = task.owner.as_deref().filter(|owner| !owner.is_empty());
            let owner = owner.and_then(|owner| owners.get(owner).map(String::as_str).or(Some(owner)));
            let objective = localize.call1(&JsValue::UNDEFINED, &task.objective.as_str().into())
                .ok().and_then(|value| value.as_string()).unwrap_or_else(|| task.objective.clone());
            let dependencies = if task.planned_dependencies.is_empty() {
                String::new()
            } else {
                let prerequisites = task.planned_dependencies.iter()
                    .map(|id| names.get(id.as_str()).copied().unwrap_or(id))
                    .collect::<Vec<_>>()
                    .join(&separator);
                translated(translate, "需先完成：{0}", &[&prerequisites])
            };
            let tokens = task.usage.as_ref().and_then(|usage| {
                let total = usage.total()?;
                Some(json!({
                    "label": label(total),
                    "share": if peak > 0.0 { total / peak } else { 0.0 },
                    "detail": usage.detail(translate, english),
                }))
            });
            let feedback = self.feedback.get(&(task.id.clone(), task.version.clone()))
                .map(|(total, attention)| json!({ "total": total, "attention": attention }));
            json!({
                "id": task.id,
                "version": task.version,
                "kind": task.kind,
                "kindLabel": kind_label(translate, &task.kind),
                "state": task.state(),
                "stateLabel": state_label(translate, task.state()),
                "name": if name.is_empty() { &task.id } else { name },
                "objective": objective,
                "owner": owner.map(str::to_owned).unwrap_or_else(|| t("待分配")),
                "proof": proof,
                "proofLabel": if proof == "checked" { t("已检查") } else { state_label(translate, proof) },
                "selected": task.id == selected && version.as_ref().is_none_or(|version| version == &task.version),
                "feedback": feedback,
                "tokens": tokens,
                "dependencies": dependencies,
            })
        }).collect();
        let legend = sum.map(|sum| {
            let run = self
                .observation
                .usage
                .as_ref()
                .and_then(Usage::total)
                .map(|total| translated(translate, " / 运行 {0}", &[&label(total)]))
                .unwrap_or_default();
            [
                t("Token 色条：相对用量最多的任务"),
                translated(translate, "任务 {0}{1}", &[&label(sum), &run]),
            ]
        });
        Ok(json!({ "cards": cards, "legend": legend }).to_string())
    }

    pub fn set_observation(&mut self, json: &str) -> Result<(), JsValue> {
        self.observation =
            serde_json::from_str(json).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.search = self
            .observation
            .tasks
            .iter()
            .map(Task::search_text)
            .collect();
        Ok(())
    }

    pub fn visible_tasks(&self, route: &str, state: &str, query: &JsString) -> Vec<u32> {
        let tasks = &self.observation.tasks;
        let scope = if route.is_empty() {
            None
        } else {
            let Some(route) = self.observation.routes.iter().find(|item| item.id == route) else {
                return Vec::new();
            };
            let task_by_id: HashMap<_, _> =
                tasks.iter().map(|task| (task.id.as_str(), task)).collect();
            let mut queue: Vec<_> = route
                .prerequisite_task_ids
                .iter()
                .map(String::as_str)
                .chain([
                    route.target_task_id.as_str(),
                    route.closing_task_id.as_str(),
                ])
                .collect();
            let mut closure = HashSet::new();
            while let Some(id) = queue.pop() {
                if closure.insert(id)
                    && let Some(task) = task_by_id.get(id)
                {
                    queue.extend(task.planned_dependencies.iter().map(String::as_str));
                }
            }
            Some(closure)
        };
        let query = String::from(&query.to_locale_lower_case(None).trim());
        tasks
            .iter()
            .zip(&self.search)
            .enumerate()
            .filter_map(|(index, (task, text))| {
                (scope
                    .as_ref()
                    .is_none_or(|ids| ids.contains(task.id.as_str()))
                    && (state.is_empty() || task.state() == state)
                    && (query.is_empty() || text.includes(&query, 0)))
                .then_some(index as u32)
            })
            .collect()
    }

    pub fn render_controls(
        &mut self,
        root: &Element,
        route: &str,
        state: &str,
        query: &JsString,
        count: u32,
        translate: &Function,
    ) -> Result<(), JsValue> {
        let get = |selector: &str| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let tasks = &self.observation.tasks;
        let routes = &self.observation.routes;
        let missing = !route.is_empty() && !routes.iter().any(|item| item.id == route);
        let names: HashMap<_, _> = tasks
            .iter()
            .map(|task| (task.id.as_str(), task.name()))
            .collect();
        let separator = translated(translate, "、", &[]);
        let named = |ids: &[String]| {
            ids.iter()
                .map(|id| names.get(id.as_str()).copied().unwrap_or(id))
                .collect::<Vec<_>>()
                .join(&separator)
        };
        let t = |text: &str| translated(translate, text, &[]);
        let mut options = format!(r#"<option value="">{}</option>"#, escape(&t("全部路线")));
        let mut summary = String::new();
        for item in routes {
            option(
                &mut options,
                &item.id,
                &format!(
                    "{} → {}",
                    item.id,
                    named(std::slice::from_ref(&item.target_task_id))
                ),
            );
            if !route.is_empty() && route != item.id {
                continue;
            }
            let progress = self
                .observation
                .progress
                .iter()
                .find(|record| record.route_id == item.id);
            let status = progress
                .map(|record| {
                    let readiness = if record.ready {
                        t("前置已就绪")
                    } else {
                        let pending = named(&record.remaining_prerequisite_task_ids);
                        let waiting = if pending.is_empty() {
                            state_label(translate, &record.closing_status)
                        } else {
                            pending
                        };
                        translated(translate, "等待 {0}", &[&waiting])
                    };
                    let connection = match record.connection.as_str() {
                        "closed-by-original-check" => t("已由原题检查连通"),
                        "awaiting-original-check" => t("等待原题检查连通"),
                        other => translated(translate, "连接 {0}", &[other]),
                    };
                    format!(" · {readiness} · {connection}")
                })
                .unwrap_or_default();
            let mut chain = Vec::new();
            if !item.prerequisite_task_ids.is_empty() {
                chain.push(named(&item.prerequisite_task_ids));
            }
            chain.push(named(std::slice::from_ref(&item.closing_task_id)));
            chain.push(named(std::slice::from_ref(&item.target_task_id)));
            let heading = translated(translate, "路线 {0}", &[&item.id]);
            let body = translated(translate, "：{0}{1}", &[&chain.join(" → "), &status]);
            write!(
                summary,
                "<span><strong>{}</strong>{}</span>",
                escape(&heading),
                escape(&body)
            )
            .unwrap();
        }
        if missing {
            option(
                &mut options,
                route,
                &translated(translate, "{0} · 已移除", &[route]),
            );
            summary = format!(
                "<span>{}</span>",
                escape(&translated(
                    translate,
                    "所选路线 {0} 已从当前计划移除，请选择其他路线或清除筛选。",
                    &[route]
                ))
            );
        }
        let picker = get("[data-collab-route]")?.unchecked_into::<HtmlSelectElement>();
        set_markup(&picker, &mut self.options_markup, options);
        if picker.value() != route {
            picker.set_value(route);
        }
        let summary_node = get("[data-collab-routes]")?.unchecked_into::<HtmlElement>();
        summary_node.set_hidden(summary.is_empty());
        set_markup(&summary_node, &mut self.route_markup, summary);

        let count_node = get("[data-collab-task-count]")?;
        let count_label = translated(
            translate,
            "显示 {0} / {1} 个任务",
            &[&count.to_string(), &tasks.len().to_string()],
        );
        if count_node.text_content().as_deref() != Some(&count_label) {
            count_node.set_text_content(Some(&count_label));
        }
        let filtered = !route.is_empty() || !state.is_empty() || query.trim().length() > 0;
        get("[data-collab-task-reset]")?
            .unchecked_into::<HtmlElement>()
            .set_hidden(!filtered);
        let empty = get("[data-collab-task-empty]")?.unchecked_into::<HtmlElement>();
        let (title, detail) = if tasks.is_empty() {
            ("尚无数学任务", "运行生成任务计划后会显示在这里。")
        } else {
            (
                "没有匹配的任务",
                "可以调整关键词、路线或状态，或清除筛选查看全部任务。",
            )
        };
        empty.set_hidden(count != 0);
        set_markup(
            &empty,
            &mut self.empty_markup,
            format!(
                "<strong>{}</strong><p>{}</p>",
                escape(&t(title)),
                escape(&t(detail))
            ),
        );
        get(".collab-map")?
            .set_attribute("data-task-empty", if count == 0 { "true" } else { "false" })?;
        Ok(())
    }
}

fn option(markup: &mut String, value: &str, label: &str) {
    write!(
        markup,
        r#"<option value="{}">{}</option>"#,
        escape(value),
        escape(label)
    )
    .unwrap();
}

fn set_markup(node: &Element, previous: &mut Option<String>, markup: String) {
    if previous.as_ref() != Some(&markup) {
        node.set_inner_html(&markup);
        *previous = Some(markup);
    }
}
