use super::{escape, label};
use crate::archive_chrome::lucide_icon;
use js_sys::Function;
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::prelude::*;

fn icon(name: &str) -> String {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| lucide_icon(&document, name).ok().flatten())
        .map(|element| element.outer_html())
        .unwrap_or_default()
}

#[wasm_bindgen]
pub fn workbench_trajectory_heading_markup(
    mode: &str,
    simple: bool,
    show_title: bool,
    summary: Option<String>,
    translator: &Function,
) -> String {
    let translate = |key| label(translator, key, &[]);
    let mut html = String::new();
    if show_title {
        let key = if mode == "roadmap" {
            "解题路线图"
        } else {
            "解题轨迹"
        };
        write!(html, "<h3>{}</h3>", translate(key)).unwrap();
    }
    if let Some(summary) = summary.filter(|value| !value.is_empty()) {
        write!(
            html,
            r#"<span class="trajectory-summary">{}</span>"#,
            escape(&summary)
        )
        .unwrap();
    }
    write!(
        html,
        r#"<div class="trajectory-view-toggle" role="group" aria-label="{}">"#,
        translate("显示方式")
    )
    .unwrap();
    for (id, name, symbol) in [
        ("roadmap", "路线图", "git-branch"),
        ("steps", "事件明细", "list-ordered"),
    ] {
        write!(
            html,
            r#"<button type="button" data-trajectory-view="{id}" data-focus-key="trajectory-view-{id}" aria-pressed="{}">{}{}</button>"#,
            id == mode,
            icon(symbol),
            translate(name)
        )
        .unwrap();
    }
    html.push_str("</div>");
    if mode == "steps" {
        write!(html, r#"<div class="collab-detail-toggle trajectory-detail-toggle" role="group" aria-label="{}" title="{}">"#, translate("信息详略"), translate("简洁和详细对对话、协作与轨迹同时生效")).unwrap();
        for (id, name, pressed) in [("simple", "简洁", simple), ("full", "详细", !simple)] {
            write!(html, r#"<button type="button" aria-pressed="{pressed}" data-trajectory-detail="{id}" data-focus-key="trajectory-detail-{id}">{}</button>"#, translate(name)).unwrap();
        }
        html.push_str("</div>");
    }
    html
}

#[derive(Deserialize)]
struct Filters {
    tasks: Vec<(String, String)>,
    selected: String,
    window: Option<(String, String)>,
}

#[wasm_bindgen]
pub fn workbench_trajectory_filter_markup(
    input: &str,
    translator: &Function,
) -> Result<String, JsValue> {
    let Filters {
        tasks,
        selected,
        window,
    } = serde_json::from_str(input).map_err(super::serde_error)?;
    let mut html = String::new();
    if tasks.len() > 1 {
        write!(html, r#"<label class="trajectory-filter"><span>{}</span><select data-focus-key="trajectory-task"><option value="">{}</option>"#, label(translator, "只看", &[]), label(translator, "全部任务", &[])).unwrap();
        for (id, title) in tasks {
            let marker = if id == selected { " selected" } else { "" };
            write!(
                html,
                r#"<option value="{}"{marker}>{}</option>"#,
                escape(&id),
                escape(&title)
            )
            .unwrap();
        }
        html.push_str("</select></label>");
    }
    if let Some((from, to)) = window {
        write!(html, r#"<p class="trajectory-window" role="status">{}<span>{}</span><button type="button" class="text-button" data-focus-key="trajectory-window-clear">{}</button></p>"#, icon("clock-3"), label(translator, "只看 {0} 到 {1} 之间的步骤", &[&from, &to]), label(translator, "看全部", &[])).unwrap();
    }
    Ok(html)
}
