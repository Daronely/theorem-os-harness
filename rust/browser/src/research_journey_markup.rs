use crate::{
    browser_prose::Prose,
    markup_text::{escape_html as escape, text},
    research_inbox::stamp,
    research_journey_model::{source_id, status_label},
    research_page::element,
    research_problem_routes::{array, string},
};
use serde_json::Value;
use std::{borrow::Cow, fmt::Write, rc::Rc};
use wasm_bindgen::JsValue;
use web_sys::Element;

pub(crate) fn render_attempt_picker(
    root: &Element,
    journey: &Value,
    english: bool,
    prose: &Rc<Prose>,
) -> Result<(), JsValue> {
    let label = |zh, en| text(english, zh, en);
    let attempts = array(&journey["attempts"]);
    let resolved_links = array(&journey["lineage"])
        .iter()
        .filter(|edge| edge["status"] == "recorded")
        .count();
    let mut markup = format!(
        r#"<p>{} {} · {resolved_links} {}</p><div class="journey-attempt-picker" role="group" aria-label="{}">"#,
        attempts.len(),
        label("次尝试", "attempts"),
        label("条已定位的续跑关系", "resolved continuation links"),
        label("选择并展开尝试", "Select and expand an attempt"),
    );
    for (index, attempt) in attempts.iter().enumerate() {
        let order = index + 1;
        let status = if attempt["accepted"] == true {
            Cow::Borrowed(label("独立验收通过", "Independently accepted"))
        } else {
            status_label(string(&attempt["status"]), english)
        };
        write!(
            markup,
            r#"<button class="journey-attempt-button" type="button" data-journey-attempt="{}" aria-pressed="false"><span>{order:02}</span><strong data-journey-attempt-title="{index}"></strong><small>{} · {} {}</small></button>"#,
            escape(string(&attempt["id"])),
            escape(&status),
            array(&attempt["tasks"]).len(),
            label("步", "steps"),
        )
        .unwrap();
    }
    write!(
        markup,
        r#"</div><div class="research-actions"><button type="button" class="text-button" data-journey-expand-all>{}</button><button type="button" class="text-button" data-journey-collapse-all>{}</button></div>"#,
        label("展开所有尝试的步骤", "Expand steps in every attempt"),
        label("只看尝试关系", "Show attempts only"),
    )
    .unwrap();
    root.set_inner_html(&markup);
    for (index, attempt) in attempts.iter().enumerate() {
        let title = element(root, &format!(r#"[data-journey-attempt-title="{index}"]"#))?;
        prose.render_route(&title, string(&attempt["title"]), false)?;
    }
    Ok(())
}

pub(crate) fn render_attempt_detail(
    root: &Element,
    attempt: &Value,
    lineage: &[Value],
    english: bool,
    prose: &Rc<Prose>,
) -> Result<(), JsValue> {
    let label = |zh, en| text(english, zh, en);
    let id = string(&attempt["id"]);
    let accepted = if attempt["accepted"] == true {
        label("Lean 陈述证明通过", "Lean statement accepted")
    } else {
        label(
            "原题尚未通过独立验收",
            "The original statement has not passed independent acceptance",
        )
    };
    let mut markup = format!(
        r#"<header><div><h3 data-journey-detail-title></h3><p>{} · {accepted}</p></div><a class="text-button" href="{}">{} ↗</a></header>"#,
        escape(&stamp(english, string(&attempt["createdAt"]))),
        escape(string(&attempt["href"])),
        label("进入这次尝试", "Open this attempt"),
    );
    let failure = string(&attempt["failure"]);
    if !failure.is_empty() {
        markup.push_str("<div data-journey-failure></div>");
    }
    for edge in lineage.iter().filter(|edge| edge["toRunId"] == id) {
        let title = edge["task"]["title"]
            .as_str()
            .unwrap_or_else(|| string(&edge["taskId"]));
        let status = string(&edge["status"]);
        let commit: String = string(&edge["commit"]).chars().take(12).collect();
        write!(
            markup,
            r#"<div class="journey-lineage" data-journey-lineage="{}"><h4>{}</h4><p>{} · <code>{}</code></p>"#,
            escape(status),
            label("这次尝试从哪里继续", "Where this attempt continues from"),
            escape(title),
            escape(&commit),
        )
        .unwrap();
        if let Some(source) = edge.get("source").filter(|source| !source.is_null()) {
            write!(
                markup,
                r#"<p>{}</p><button type="button" class="button" data-journey-source="{}">{} →</button>"#,
                label(
                    "引用的是保存的固定版本；本次尝试的结果需另行验收。",
                    "This continuation references a saved version. This attempt has its own acceptance result.",
                ),
                escape(&source_id(source)),
                label("查看继承的前提、推导与源码", "Read inherited premises, derivation and source"),
            )
            .unwrap();
        } else {
            let missing = if status == "ambiguous" {
                label(
                    "此续跑引用匹配多个版本，无法确定当时使用哪一个。",
                    "This continuation matches multiple versions; the exact source is undetermined.",
                )
            } else {
                label(
                    "来源记录未保存或已不可访问。",
                    "The source was not saved or is no longer accessible.",
                )
            };
            write!(markup, "<p>{missing}</p>").unwrap();
        }
        markup.push_str("</div>");
    }

    let tasks = array(&attempt["tasks"]);
    if tasks.is_empty() {
        write!(
            markup,
            r#"<p class="research-empty">{}</p>"#,
            label(
                "这次尝试尚未保存任务路线。",
                "No task route was saved for this attempt."
            ),
        )
        .unwrap();
    } else {
        write!(
            markup,
            r#"<div class="journey-task-picker" role="group" aria-label="{}">"#,
            label("选择解题步骤", "Select a proof step"),
        )
        .unwrap();
        for (index, entry) in tasks.iter().enumerate() {
            let task = &entry["task"];
            let status = if array(&task["checks"])
                .iter()
                .any(|check| check["passed"] == true)
            {
                Cow::Borrowed(label("检查通过", "Checked"))
            } else {
                status_label(string(&task["proofStatus"]), english)
            };
            write!(
                markup,
                r#"<button class="journey-task-button" type="button" data-journey-task="{}" aria-pressed="false"><span data-journey-task-title="{index}"></span><span>{}</span></button>"#,
                escape(string(&task["id"])),
                escape(&status),
            )
            .unwrap();
        }
        markup.push_str("</div>");
    }
    markup.push_str(r#"<article class="journey-task-detail" data-journey-task-host hidden></article>"#);
    root.set_class_name("journey-attempt-detail");
    root.set_attribute("data-journey-attempt-detail", id)?;
    root.set_inner_html(&markup);
    prose.render_route(
        &element(root, "[data-journey-detail-title]")?,
        string(&attempt["title"]),
        false,
    )?;
    if !failure.is_empty() {
        prose.render_route(
            &element(root, "[data-journey-failure]")?,
            &status_label(failure, english),
            true,
        )?;
    }
    for (index, entry) in tasks.iter().enumerate() {
        let title = element(root, &format!(r#"[data-journey-task-title="{index}"]"#))?;
        prose.render_route(&title, string(&entry["task"]["title"]), false)?;
    }
    Ok(())
}
