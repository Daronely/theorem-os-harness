use crate::{browser_prose::Prose, markup_text::escape_html as escape, research_page::element};
use serde_json::Value;
use std::{fmt::Write, rc::Rc};
use wasm_bindgen::prelude::*;
use web_sys::Element;

fn strings(record: &Value, key: &str) -> Vec<String> {
    record[key]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub(crate) fn render_task_evidence(
    root: &Element,
    task: Option<&Value>,
    tasks: &[Value],
    missing: Option<&str>,
    prose: &Rc<Prose>,
    english: bool,
) -> Result<(), JsValue> {
    let text = |zh, en| if english { en } else { zh };
    let Some(task) = task else {
        root.set_inner_html(r#"<p class="research-status" data-problem-task-absent></p>"#);
        element(root, "[data-problem-task-absent]")?.set_text_content(Some(missing.unwrap_or(
            text(
                "此记录没有这个任务版本。",
                "This record has no matching task version.",
            ),
        )));
        return Ok(());
    };
    let get = |key: &str| task[key].as_str().unwrap_or_default();
    let id = get("id");
    let title = get("title");
    let version = get("version");
    let derivation = get("derivation");
    let expanded = root
        .query_selector(".problem-task-evidence > details[open]")?
        .is_some();
    let mut html = format!(
        r#"<article class="problem-task-evidence" data-problem-task-evidence="{}" data-task-version="{}"><h4></h4>"#,
        escape(id),
        escape(version),
    );
    let prerequisites = strings(task, "dependsOn")
        .into_iter()
        .map(|id| {
            tasks
                .iter()
                .find(|task| task["id"] == id)
                .and_then(|task| task["title"].as_str())
                .map(str::to_owned)
                .unwrap_or(id)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let parts = [
        (
            text("要证明什么", "Statement"),
            task["statement"]
                .as_str()
                .filter(|statement| !statement.is_empty())
                .unwrap_or_else(|| get("objective"))
                .to_owned(),
        ),
        (
            text("所用前提", "Premises"),
            strings(task, "premises").join("\n"),
        ),
        (text("这一步怎样推出", "Derivation"), derivation.to_owned()),
        (text("依赖哪些步骤", "Prerequisites"), prerequisites),
        (text("得到的结论", "Finding"), get("finding").to_owned()),
        (
            text("尚待解决", "Open feedback"),
            get("feedback").to_owned(),
        ),
    ];
    for (index, (label, value)) in parts.iter().enumerate() {
        if !value.is_empty() {
            write!(
                html,
                r#"<section><h5>{label}</h5><div data-task-field="{index}"></div></section>"#
            )
            .unwrap();
        }
    }
    if derivation.is_empty() {
        write!(
            html,
            r#"<p class="research-status">{}</p>"#,
            text(
                "这个版本未保存逐步推导。",
                "No step-by-step derivation was saved for this version."
            )
        )
        .unwrap();
    }
    write!(
        html,
        "<section><h5>{}</h5>",
        text("这一版本的检查", "Checks for this version"),
    )
    .unwrap();
    let checks = task["checks"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if checks.is_empty() {
        write!(
            html,
            "<p>{}</p>",
            text(
                "没有匹配这个任务、源码和环境版本的检查回执。",
                "No check receipt matches this task, source and environment version.",
            ),
        )
        .unwrap();
    }
    for check in checks {
        let id = escape(check["id"].as_str().unwrap_or_default());
        let status = if check["passed"] == true {
            text("任务检查通过", "Task check passed")
        } else {
            text("任务检查未通过", "Task check failed")
        };
        write!(
            html,
            r#"<p data-problem-evidence-check="{id}">{status} · <code>{id}</code></p>"#,
        )
        .unwrap();
    }
    let open = if expanded { " open" } else { "" };
    write!(
        html,
        "</section><details{open}><summary>{}</summary>",
        text("版本与源码", "Version and source"),
    )
    .unwrap();
    for (label, value) in [
        (text("任务版本", "Task version"), version),
        ("Commit", get("commit")),
        ("Source", get("sourceDigest")),
        (text("环境", "Environment"), get("environmentDigest")),
    ] {
        if !value.is_empty() {
            write!(html, "<p>{label}: <code>{}</code></p>", escape(value)).unwrap();
        }
    }
    write!(
        html,
        r#"</details><a class="text-button" href="{}">{} ↗</a></article>"#,
        escape(get("href")),
        text("打开此任务版本", "Open this task version"),
    )
    .unwrap();
    root.set_inner_html(&html);
    prose.render_route(&element(root, "h4")?, title, false)?;
    for (index, (_, value)) in parts.iter().enumerate() {
        if !value.is_empty() {
            let node = element(root, &format!("[data-task-field='{index}']"))?;
            prose.render_route(&node, value, true)?;
        }
    }
    Ok(())
}

#[wasm_bindgen]
pub fn render_research_task_evidence(
    root: &Element,
    english: bool,
    payload: &str,
) -> Result<(), JsValue> {
    let payload: Value = serde_json::from_str(payload).map_err(|error| error.to_string())?;
    let document = root
        .owner_document()
        .ok_or("Missing task evidence document")?;
    let window = document
        .default_view()
        .ok_or("Missing task evidence window")?;
    let prose = Prose::workbench(window, document)?;
    render_task_evidence(
        root,
        payload.get("task").filter(|task| !task.is_null()),
        payload["tasks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default(),
        payload["missing"].as_str(),
        &prose,
        english,
    )
}
