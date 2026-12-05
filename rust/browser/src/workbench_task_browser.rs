use crate::{
    browser_translate::translated, markup_text::escape_html as escape,
    workbench_task_inspector::state_label,
};
use js_sys::{Function, JsString};
use serde::Deserialize;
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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    theorem: Option<String>,
    objective: String,
    #[serde(rename = "type")]
    lean_type: Option<String>,
    owner: Option<String>,
    group: String,
    status: String,
    control: String,
    planned_dependencies: Vec<String>,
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
        }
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
