mod answer;
mod controls;
mod step;
pub(crate) use answer::workbench_trajectory_answer_markup;

use crate::{
    archive_markup::escape_html as escape, browser_translate::translated,
    workbench_trajectory_reader::workbench_trajectory_same_words,
};
use js_sys::Function;
use serde::Deserialize;
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::prelude::*;

pub(super) type Names = HashMap<String, String>;
const VISIBLE_CHIPS: usize = 12;
const VISIBLE_TASKS: usize = 12;

pub(super) fn name<'a>(names: &'a Names, id: &'a str) -> &'a str {
    names.get(id).map(String::as_str).unwrap_or(id)
}

fn short_name(value: &str) -> &str {
    value
        .rsplit('.')
        .next()
        .filter(|last| !last.is_empty())
        .unwrap_or(value)
}

pub(super) fn label(translator: &Function, text: &str, args: &[&str]) -> String {
    escape(&translated(translator, text, args))
}

pub(super) fn with_chips<'a>(
    translator: &Function,
    text: &str,
    ids: &[&'a str],
    display_name: impl Fn(&'a str) -> &'a str,
) -> String {
    let mut chips = String::from(r#"<span class="trajectory-chips">"#);
    for id in ids.iter().take(VISIBLE_CHIPS) {
        let _ = write!(
            chips,
            r#"<code class="trajectory-chip" title="{}">{}</code>"#,
            escape(id),
            escape(display_name(id))
        );
    }
    if ids.len() > VISIBLE_CHIPS {
        let rest = (ids.len() - VISIBLE_CHIPS).to_string();
        let _ = write!(
            chips,
            r#"<span class="trajectory-more">{}</span>"#,
            label(translator, "另 {0} 个", &[&rest])
        );
    }
    chips.push_str("</span>");
    label(translator, text, &[]).replace("{0}", &chips)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    kind: String,
    name: Option<String>,
    objective: String,
    depends_on: Vec<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
struct Revision {
    before: Task,
    after: Task,
}

#[derive(Deserialize)]
struct Plan {
    added: Vec<Task>,
    changed: Vec<Revision>,
    removed: Vec<Task>,
    omitted: usize,
}

fn task_kind(translator: &Function, kind: &str) -> String {
    let key = match kind {
        "research" => "研究",
        "sketch" => "草图",
        "lemma" => "引理",
        "goal" => "原始目标",
        _ => return kind.to_owned(),
    };
    translated(translator, key, &[])
}

fn status_key(status: &str) -> Option<&'static str> {
    match status {
        "paused" => Some("已暂停"),
        "stopped" => Some("已停止"),
        _ => None,
    }
}

struct PlanView<'a> {
    names: Names,
    translator: &'a Function,
    localize: &'a Function,
}

impl PlanView<'_> {
    fn dependencies(&self, text: &str, tasks: &[String]) -> String {
        let ids: Vec<_> = tasks.iter().map(String::as_str).collect();
        with_chips(self.translator, text, &ids, |id| name(&self.names, id))
    }

    fn row(&self, task: &Task, kind: &str, details: &str, objective: Option<&str>) -> String {
        let title = task.name.as_deref().unwrap_or(&task.id);
        let displayed = task
            .name
            .as_deref()
            .filter(|title| !title.is_empty())
            .map(short_name)
            .unwrap_or_else(|| name(&self.names, &task.id));
        let mut row = format!(
            r#"<li><div class="trajectory-plan-line"><span class="trajectory-kind">{}</span><code title="{}">{}</code>{details}</div>"#,
            escape(kind),
            escape(title),
            escape(displayed)
        );
        if let Some(objective) = objective.filter(|text| !text.is_empty()) {
            let _ = write!(
                row,
                r#"<p class="trajectory-objective">{}</p>"#,
                label(self.localize, objective, &[])
            );
        }
        row.push_str("</li>");
        row
    }

    fn first(&self, task: &Task) -> String {
        let mut details = String::new();
        if !task.depends_on.is_empty() {
            let _ = write!(
                details,
                r#"<span class="trajectory-dependency">{}</span>"#,
                self.dependencies("依赖 {0}", &task.depends_on)
            );
        }
        if let Some(key) = task.status.as_deref().and_then(status_key) {
            let _ = write!(
                details,
                r#"<span class="badge warning">{}</span>"#,
                label(self.translator, key, &[])
            );
        }
        self.row(
            task,
            &task_kind(self.translator, &task.kind),
            &details,
            Some(&task.objective),
        )
    }

    fn changed(&self, revision: &Revision) -> String {
        let before = &revision.before;
        let after = &revision.after;
        let translate = |key| label(self.translator, key, &[]);
        let mut changes = Vec::new();
        if before.depends_on != after.depends_on {
            changes.push(if after.depends_on.is_empty() {
                translate("不再依赖其他任务")
            } else {
                self.dependencies("改为依赖 {0}", &after.depends_on)
            });
        }
        if before.status.as_deref().unwrap_or("active")
            != after.status.as_deref().unwrap_or("active")
        {
            changes.push(translate(
                after
                    .status
                    .as_deref()
                    .and_then(status_key)
                    .unwrap_or("恢复"),
            ));
        }
        if before.kind != after.kind {
            changes.push(label(
                self.translator,
                "改为{0}",
                &[&task_kind(self.translator, &after.kind)],
            ));
        }
        let same = workbench_trajectory_same_words(&before.objective, &after.objective);
        if before.objective != after.objective {
            changes.push(translate(match same.as_deref() {
                Some("whole") => "目标仅改了空白",
                Some("shown") => "目标显示部分仅改了空白",
                _ => "改写目标",
            }));
        }
        if changes.is_empty() {
            changes.push(translate("调整细节"));
        }
        self.row(
            after,
            &translated(self.translator, "修改", &[]),
            &change_markup(changes),
            same.is_none().then_some(&after.objective),
        )
    }
}

fn change_markup(changes: impl IntoIterator<Item = String>) -> String {
    changes
        .into_iter()
        .map(|change| format!(r#"<span class="trajectory-change">{change}</span>"#))
        .collect()
}

fn serde_error(error: serde_json::Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[wasm_bindgen]
pub fn workbench_trajectory_plan_markup(
    plan: &str,
    first: bool,
    names: &str,
    detail_key: &str,
    translator: &Function,
    localize: &Function,
) -> Result<String, JsValue> {
    let plan: Plan = serde_json::from_str(plan).map_err(serde_error)?;
    let view = PlanView {
        names: serde_json::from_str(names).map_err(serde_error)?,
        translator,
        localize,
    };
    let rows = if first {
        plan.added
            .iter()
            .map(|task| view.first(task))
            .collect::<Vec<_>>()
    } else {
        let added = translated(translator, "新增", &[]);
        let removed = translated(translator, "已移除", &[]);
        plan.added
            .iter()
            .map(|task| {
                let details = if task.depends_on.is_empty() {
                    String::new()
                } else {
                    change_markup([view.dependencies("依赖 {0}", &task.depends_on)])
                };
                view.row(task, &added, &details, Some(&task.objective))
            })
            .chain(plan.changed.iter().map(|revision| view.changed(revision)))
            .chain(
                plan.removed
                    .iter()
                    .map(|task| view.row(task, &removed, "", None)),
            )
            .collect()
    };
    let (visible, folded) = rows.split_at(rows.len().min(VISIBLE_TASKS));
    let mut html = String::new();
    if first || !visible.is_empty() {
        let _ = write!(
            html,
            r#"<ul class="trajectory-plan">{}</ul>"#,
            visible.concat()
        );
    }
    if !folded.is_empty() {
        let _ = write!(
            html,
            r#"<details class="trajectory-rest" data-detail-key="{key}"><summary data-focus-key="{key}-summary">{}</summary><ul class="trajectory-plan">{}</ul></details>"#,
            label(translator, "另 {0} 项", &[&folded.len().to_string()]),
            folded.concat(),
            key = escape(detail_key),
        );
    }
    if !first && plan.omitted > 0 {
        let _ = write!(
            html,
            r#"<p class="trajectory-note">{}</p>"#,
            label(
                translator,
                "另有 {0} 处调整未列出",
                &[&plan.omitted.to_string()]
            )
        );
    }
    Ok(html)
}
