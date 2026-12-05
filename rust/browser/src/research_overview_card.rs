use crate::{
    markup_text::{escape_html as escape, text},
    research_overview_model::{
        accepted_run, research_overview_project_href, research_overview_verified_runs,
    },
};
use js_sys::{Array, Date, Function, Object, Reflect, encode_uri_component};
use std::fmt::Write;
use wasm_bindgen::{JsCast, JsValue};

fn field(item: &JsValue, name: &str) -> JsValue {
    if item.is_object() {
        Reflect::get(item, &name.into()).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn string(item: &JsValue, name: &str) -> String {
    field(item, name).as_string().unwrap_or_default()
}

fn array(item: &JsValue, name: &str) -> Array {
    field(item, name).dyn_into().unwrap_or_default()
}

fn call(helpers: &JsValue, name: &str, value: &JsValue) -> Result<String, JsValue> {
    let callback = field(helpers, name).dyn_into::<Function>()?;
    Ok(callback
        .call1(&JsValue::UNDEFINED, value)?
        .as_string()
        .unwrap_or_default())
}

fn date(at: &str, english: bool, options: &Object) -> String {
    let parsed = Date::new(&at.into());
    if parsed.get_time().is_finite() {
        parsed
            .to_locale_date_string(text(english, "zh-CN", "en-US"), options)
            .into()
    } else {
        at.to_owned()
    }
}

fn problem_href(
    helpers: &JsValue,
    run_id: &str,
    project_id: Option<&str>,
    href: Option<&str>,
    tab: Option<&str>,
) -> Result<String, JsValue> {
    let input = Object::new();
    for (key, value) in [
        ("runId", Some(run_id)),
        ("projectId", project_id),
        ("href", href),
        ("tab", tab),
    ] {
        if let Some(value) = value {
            Reflect::set(&input, &key.into(), &value.into())?;
        }
    }
    call(helpers, "problemEntryHref", &input)
}

fn project_href(project_id: &str, binding: &JsValue) -> Result<String, JsValue> {
    research_overview_project_href(
        project_id,
        field(binding, "runId").as_string(),
        field(binding, "statementVersionId").as_string(),
        None,
        &JsValue::UNDEFINED,
    )
}

fn controls_href(target: &str, id: &str) -> String {
    format!("?{target}={}", String::from(encode_uri_component(id)))
}

fn open_target(run_id: Option<&str>, conversation_id: Option<&str>) -> String {
    if let Some(id) = conversation_id.filter(|id| !id.is_empty()) {
        format!(r#" data-overview-open-chat="{}""#, escape(id))
    } else if let Some(id) = run_id.filter(|id| !id.is_empty()) {
        format!(r#" data-overview-open-run="{}""#, escape(id))
    } else {
        String::new()
    }
}

fn action_label(english: bool, kind: &str) -> &'static str {
    match kind {
        "statement" => text(english, "确认题意", "Review statement"),
        "research" => text(english, "继续研究", "Continue research"),
        "plan" => text(english, "审阅计划", "Review plan"),
        "feedback" => text(english, "处理反馈", "Review feedback"),
        "update" => text(english, "查看更新", "View update"),
        _ => "",
    }
}

fn verified_markup(
    html: &mut String,
    card: &JsValue,
    project_id: Option<&str>,
    english: bool,
    options: &Object,
    helpers: &JsValue,
) -> Result<(), JsValue> {
    let verified = research_overview_verified_runs(card)?;
    if verified.length() == 0 {
        return Ok(());
    }
    write!(
        html,
        r#"<section data-overview-verified aria-label="{}"><ul class="research-overview-records">"#,
        text(english, "通过记录", "Verified runs")
    )
    .unwrap();
    for item in verified.iter() {
        let run = field(&item, "run");
        let id = string(&run, "id");
        let version = field(&item, "version");
        write!(
            html,
            r#"<li><a class="text-button" data-overview-verified-run="{}" href="{}">"#,
            escape(&id),
            escape(&problem_href(helpers, &id, project_id, None, None)?)
        )
        .unwrap();
        if let Some(version) = version.as_f64() {
            write!(html, "{} v{version} · ", text(english, "陈述", "Statement")).unwrap();
        }
        write!(html, "{} →</a>", escape(&call(helpers, "runLabel", &run)?)).unwrap();
        if field(&run, "formalization").is_truthy() {
            write!(
                html,
                "<span>{}</span>",
                escape(&call(helpers, "meaning", &run)?)
            )
            .unwrap();
        }
        write!(
            html,
            "<span>{}</span></li>",
            escape(&date(&string(&run, "updatedAt"), english, options))
        )
        .unwrap();
    }
    html.push_str("</ul></section>");
    Ok(())
}

fn history_markup(
    html: &mut String,
    card: &JsValue,
    project: &JsValue,
    english: bool,
    helpers: &JsValue,
) -> Result<(), JsValue> {
    let runs = array(card, "runs");
    let conversations = array(card, "conversations");
    let bindings = array(project, "runs");
    if runs.length() == 0 && conversations.length() == 0 && bindings.length() == 0 {
        return Ok(());
    }
    let project_id = field(project, "id").as_string();
    let versions = array(project, "versions");
    let run_label = text(english, "次研究", "research runs");
    let summary = if project_id.is_some() {
        format!(
            "{} {} · {} {run_label}",
            versions.length(),
            text(english, "个陈述版本", "statement versions"),
            bindings.length()
        )
    } else {
        format!(
            "{} {run_label} · {} {}",
            runs.length(),
            conversations.length(),
            text(english, "段对话", "conversations")
        )
    };
    write!(
        html,
        r#"<details data-overview-details="history"><summary>{} · {summary}</summary><ul class="research-overview-records">"#,
        text(english, "历次研究与对话", "Runs and conversations")
    )
    .unwrap();
    if let Some(project_id) = project_id.as_deref() {
        for binding in bindings.iter() {
            let id = string(&binding, "runId");
            let version_id = field(&binding, "statementVersionId");
            let version = versions
                .iter()
                .position(|item| field(&item, "id") == version_id)
                .map_or(0, |index| index + 1);
            let href = problem_href(
                helpers,
                &id,
                Some(project_id),
                Some(&project_href(project_id, &binding)?),
                None,
            )?;
            write!(
                html,
                r#"<li><a data-overview-rich="inline" href="{}">{}</a><span>v{version}</span></li>"#,
                escape(&href),
                escape(&string(&binding, "title"))
            )
            .unwrap();
        }
    }
    for run in runs.iter() {
        let id = string(&run, "id");
        if bindings
            .iter()
            .any(|binding| field(&binding, "runId") == id)
        {
            continue;
        }
        write!(
            html,
            r#"<li><a data-overview-rich="inline" href="{}">{}</a><a href="{}"{}>{}</a><span>{}"#,
            escape(&problem_href(helpers, &id, None, None, None)?),
            escape(&string(&run, "title")),
            escape(&controls_href("run", &id)),
            open_target(Some(&id), None),
            text(english, "研究操作", "Controls"),
            escape(&call(helpers, "runLabel", &run)?)
        )
        .unwrap();
        if accepted_run(&run) && field(&run, "formalization").is_truthy() {
            write!(
                html,
                "<small>{}</small>",
                escape(&call(helpers, "meaning", &run)?)
            )
            .unwrap();
        }
        html.push_str("</span></li>");
    }
    for conversation in conversations.iter() {
        let id = string(&conversation, "id");
        write!(
            html,
            r#"<li><a data-overview-rich="inline" href="{}"{}>{}</a><span>{}</span></li>"#,
            escape(&controls_href("chat", &id)),
            open_target(None, Some(&id)),
            escape(&string(&conversation, "title")),
            text(english, "对话", "Conversation")
        )
        .unwrap();
    }
    html.push_str("</ul></details>");
    Ok(())
}

pub(crate) fn card_markup(
    card: &JsValue,
    english: bool,
    helpers: &JsValue,
) -> Result<String, JsValue> {
    let project = field(card, "project");
    let project_id = field(&project, "id").as_string();
    let project_run = array(&project, "runs").get(0);
    let latest = array(card, "runs").get(0);
    let latest_id = field(&latest, "id").as_string();
    let conversation = array(card, "conversations").get(0);
    let conversation_id = field(&conversation, "id").as_string();
    let formalization = array(card, "formalizations").get(0);
    let action = array(card, "actions").get(0);
    let kind = string(&action, "kind");
    let action_href = field(&action, "href").as_string();
    let action_run = field(&action, "runId").as_string();
    let workspace_run = action_run
        .clone()
        .or_else(|| latest_id.clone())
        .or_else(|| field(&project_run, "runId").as_string());
    let workspace_href = workspace_run
        .as_deref()
        .filter(|id| !id.is_empty())
        .map(|id| {
            let via_action = action_run.as_ref().is_some_and(|run| !run.is_empty());
            let tab = match (via_action, kind.as_str()) {
                (true, "feedback") => "discussion",
                (true, "plan") => "route",
                _ => "overview",
            };
            problem_href(
                helpers,
                id,
                project_id.as_deref(),
                if via_action {
                    action_href.as_deref()
                } else {
                    None
                },
                Some(tab),
            )
        })
        .transpose()?;
    let target = if action.is_object() {
        open_target(
            action_run.as_deref(),
            field(&action, "conversationId").as_string().as_deref(),
        )
    } else if let Some(id) = latest_id.as_deref() {
        open_target(Some(id), None)
    } else {
        open_target(None, conversation_id.as_deref())
    };
    let href = if let Some(href) = action_href {
        href
    } else if let Some(id) = latest_id.as_deref() {
        controls_href("run", id)
    } else if let Some(id) = conversation_id.as_deref() {
        controls_href("chat", id)
    } else if let Some(id) = project_id.as_deref() {
        project_href(id, &project_run)?
    } else if let Some(id) = field(&formalization, "id").as_string() {
        format!(
            "formalize.html?id={}",
            String::from(encode_uri_component(&id))
        )
    } else {
        "./".into()
    };
    let primary_href = escape(workspace_href.as_deref().unwrap_or(&href));
    let primary_target = if workspace_href.is_some() {
        ""
    } else {
        &target
    };
    let id = escape(&string(card, "id"));
    let title = escape(&string(card, "title"));
    let updated_at = string(card, "updatedAt");
    let date_options = Object::new();
    Reflect::set(&date_options, &"month".into(), &"short".into())?;
    Reflect::set(&date_options, &"day".into(), &"numeric".into())?;
    let label = if project_id.is_some() {
        text(english, "定理项目", "Theorem project")
    } else if latest_id.is_some() {
        text(english, "研究题目", "Research problem")
    } else {
        text(english, "对话与题意", "Conversation and statement")
    };
    let mut html = format!(
        r#"<article class="research-overview-card" data-overview-card="{id}"><div class="research-overview-meta"><span>{label}</span><time datetime="{}">{}</time></div><h3><a href="{primary_href}" data-overview-primary="{id}" data-overview-rich="inline" title="{title}"{primary_target}>{title}</a></h3>"#,
        escape(&updated_at),
        escape(&date(&updated_at, english, &date_options))
    );
    if let Some(id) = latest_id.as_deref() {
        let id = escape(id);
        let progress = call(helpers, "progress", &latest)?;
        write!(
            html,
            r#"<p class="research-overview-progress" data-overview-progress="{id}"><span data-overview-run-status="{id}">{} · {}</span>"#,
            text(english, "最新尝试", "Latest attempt"),
            escape(&call(helpers, "runLabel", &latest)?)
        )
        .unwrap();
        if !progress.is_empty() {
            write!(html, " · {}", escape(&progress)).unwrap();
        }
        html.push_str("</p>");
    }
    verified_markup(
        &mut html,
        card,
        project_id.as_deref(),
        english,
        &date_options,
        helpers,
    )?;
    write!(
        html,
        r#"<div data-overview-personal-note></div><div class="research-overview-card-actions"><a class="button" data-overview-open="{id}" href="{primary_href}"{primary_target}>{} →</a>"#,
        if action.is_object() {
            text(english, "继续处理", "Continue")
        } else {
            text(english, "打开研究", "Open research")
        }
    )
    .unwrap();
    if workspace_href.is_some() {
        write!(
            html,
            r#"<a class="text-button" href="{}"{target}>{}</a>"#,
            escape(&href),
            if action.is_object() {
                action_label(english, &kind)
            } else {
                text(english, "研究操作", "Research controls")
            }
        )
        .unwrap();
    }
    if let Some(id) = project_id.as_deref().filter(|_| latest_id.is_some()) {
        write!(
            html,
            r#"<a class="text-button" href="{}">{}</a>"#,
            escape(&project_href(id, &JsValue::UNDEFINED)?),
            text(english, "协作与版本", "Collaboration and versions")
        )
        .unwrap();
    }
    html.push_str("</div>");
    history_markup(&mut html, card, &project, english, helpers)?;
    let versions = array(&project, "versions");
    let natural_statement = field(&formalization, "original")
        .as_string()
        .or_else(|| field(&field(&latest, "formalization"), "original").as_string())
        .or_else(|| {
            field(
                &versions.get(versions.length().saturating_sub(1)),
                "statement",
            )
            .as_string()
        });
    let is_prose = natural_statement.is_some();
    if let Some(statement) = natural_statement
        .or_else(|| field(&latest, "source").as_string())
        .filter(|statement| !statement.is_empty())
    {
        write!(
            html,
            r#"<details class="research-overview-statement" data-overview-details="statement"><summary>{}</summary>"#,
            text(english, "查看原题", "Read the original statement")
        )
        .unwrap();
        if is_prose {
            write!(
                html,
                r#"<div data-overview-rich="prose">{}</div>"#,
                escape(&statement)
            )
            .unwrap();
        } else {
            // The HTML parser discards one leading newline inside a pre element.
            write!(html, "<pre>\n{}</pre>", escape(&statement)).unwrap();
        }
        html.push_str("</details>");
    }
    let can_organize = if project_id.is_some() {
        field(&field(&project, "permissions"), "member").is_truthy()
    } else {
        latest_id.is_some()
    };
    if can_organize {
        html.push_str("<div data-overview-personal-control></div>");
    }
    html.push_str("</article>");
    Ok(html)
}
