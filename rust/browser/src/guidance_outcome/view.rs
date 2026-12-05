use super::{array_field, field, guidance_outcome};
use crate::{browser_prose::Prose, markup_text::escape_html as html};
use js_sys::Date;
use std::{fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlDetailsElement, HtmlElement, UrlSearchParams};

fn text(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

#[wasm_bindgen]
pub struct GuidanceOutcomeView {
    root: Element,
    prose: Rc<Prose>,
    markup: String,
    reason: String,
}

#[wasm_bindgen]
impl GuidanceOutcomeView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element) -> Result<Self, JsValue> {
        let document = root.owner_document().ok_or("Missing guidance document")?;
        let window = document.default_view().ok_or("Missing guidance window")?;
        Ok(Self {
            root,
            prose: Prose::workbench(window, document)?,
            markup: String::new(),
            reason: String::new(),
        })
    }

    pub fn update(
        &mut self,
        feedback: &JsValue,
        guidance: &JsValue,
        english: bool,
        can_open_run_task: bool,
    ) -> Result<(), JsValue> {
        let outcome = guidance_outcome(feedback, guidance)?;
        let (markup, reason) = render(&outcome, feedback, guidance, english, can_open_run_task)?;
        if markup != self.markup {
            let open = self.root.query_selector("details[open]")?.is_some();
            let focused = self.focused_control();
            self.root.set_inner_html(&markup);
            self.markup = markup;
            self.reason.clear();
            if open
                && let Some(details) = self
                    .root
                    .query_selector(".guidance-outcome-details")?
                    .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
            {
                details.set_open(true);
            }
            if let Some(selector) = focused
                && let Some(control) = self
                    .root
                    .query_selector(&selector)?
                    .or(self.root.query_selector("summary")?)
                    .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                control.focus_with_options(&options)?;
            }
        }
        if reason != self.reason
            && let Some(host) = self.root.query_selector(".guidance-outcome-reason")?
        {
            self.prose.render_route(&host, &reason, true)?;
            self.reason = reason;
        }
        Ok(())
    }
}

impl GuidanceOutcomeView {
    fn focused_control(&self) -> Option<String> {
        let focused = self.root.owner_document()?.active_element()?;
        if !self.root.contains(Some(&focused)) {
            return None;
        }
        if focused.local_name() == "summary" {
            return Some("summary".into());
        }
        let kind = web_sys::css::escape(&focused.get_attribute("data-guidance-task")?);
        let id = web_sys::css::escape(&focused.get_attribute("data-guidance-task-id")?);
        let version = web_sys::css::escape(&focused.get_attribute("data-guidance-task-version")?);
        Some(format!(
            r#"[data-guidance-task="{kind}"][data-guidance-task-id="{id}"][data-guidance-task-version="{version}"]"#
        ))
    }
}

fn render(
    outcome: &JsValue,
    feedback: &JsValue,
    guidance: &JsValue,
    english: bool,
    can_open_run_task: bool,
) -> Result<(String, String), JsValue> {
    fn label(english: bool, chinese: &'static str, translation: &'static str) -> &'static str {
        if english { translation } else { chinese }
    }
    let t = |chinese, translation| label(english, chinese, translation);
    if !field(outcome, "recorded").is_truthy() {
        return Ok((
            format!(
                r#"<p class="guidance-outcome-waiting" data-guidance-outcome="not-recorded">{}</p>"#,
                t("待观察后续", "Waiting for follow-up")
            ),
            String::new(),
        ));
    }
    let delivery = field(outcome, "delivery");
    let decision = field(outcome, "decision");
    let execution = field(outcome, "execution");
    let decision_status = text(&decision, "status");
    let delivery_label = match text(&delivery, "status").as_str() {
        "not-sent" => t("尚未发送", "Not sent"),
        "queued" => t("排队中", "Queued"),
        "delivered" => t("已送达", "Delivered"),
        "deferred" => t("暂缓投递", "Delivery deferred"),
        "failed" => t("投递失败", "Delivery failed"),
        "unknown" => t("投递待核对", "Delivery unconfirmed"),
        _ => "",
    };
    let decision_label = match decision_status.as_str() {
        "pending" => t("等待判断", "Awaiting a decision"),
        "accepted" => t("已采纳", "Accepted"),
        "declined" => t("未采纳", "Declined"),
        "needs-info" => t("需要补充", "Needs information"),
        "not-recorded" => t("采纳情况暂无记录", "No adoption decision recorded"),
        _ => "",
    };
    let execution_label = match text(&execution, "status").as_str() {
        "not-started" => t("尚未执行", "Not started"),
        "running" => t("执行中", "Executing"),
        "completed" => t("执行已完成", "Execution completed"),
        "failed" => t("执行失败", "Execution failed"),
        "superseded" => t("已由后续安排接替", "Superseded"),
        _ if !execution.is_truthy() => t("暂无记录", "Not recorded"),
        _ => "",
    };
    let mut output = format!(
        r#"<div class="guidance-outcome" data-guidance-outcome="{}""#,
        html(&decision_status)
    );
    for (name, record) in [
        ("data-guidance-feedback-id", feedback),
        ("data-guidance-record-id", guidance),
    ] {
        if let Some(id) = field(record, "id").as_string() {
            let _ = write!(output, r#" {name}="{}""#, html(&id));
        }
    }
    let _ = write!(
        output,
        r#"><ol class="guidance-outcome-stages" aria-label="{}">"#,
        t("指导后续进展", "Guidance follow-up")
    );
    for (name, value) in [
        (t("投递", "Delivery"), delivery_label),
        (t("判断", "Decision"), decision_label),
        (t("执行", "Execution"), execution_label),
    ] {
        let _ = write!(
            output,
            "<li><span>{name}</span><strong>{value}</strong></li>"
        );
    }
    let _ = write!(
        output,
        r#"</ol><details class="guidance-outcome-details"><summary>{}</summary>"#,
        t(
            "查看理由与后续记录",
            "View the reason and follow-up records"
        )
    );
    let reason = text(&decision, "reason");
    if reason.is_empty() {
        let _ = write!(
            output,
            "<p>{}</p>",
            t("判断理由暂无记录。", "No decision reason recorded.")
        );
    } else {
        output.push_str(r#"<div class="guidance-outcome-reason" translate="no"></div>"#);
    }
    let actor = field(&decision, "actor");
    if actor.is_truthy() {
        let _ = write!(
            output,
            "<p>{}{}",
            t("记录人：", "Recorded by: "),
            html(&text(&actor, "displayName"))
        );
        let decided_at = text(&decision, "decidedAt");
        if !decided_at.is_empty() {
            let time = Date::new(&decided_at.as_str().into())
                .to_locale_string(t("zh-CN", "en-US"), &JsValue::UNDEFINED);
            let _ = write!(
                output,
                r#" · <time datetime="{}">{}</time>"#,
                html(&decided_at),
                html(&String::from(time))
            );
        }
        output.push_str("</p>");
    }
    let delivery_reason = text(&delivery, "reason");
    if !delivery_reason.is_empty() {
        let _ = write!(
            output,
            "<p>{}{}</p>",
            t("投递记录：", "Delivery record: "),
            html(&delivery_reason)
        );
    }
    for (label, version) in [
        (
            t("执行关联计划：", "Execution plan: "),
            text(&execution, "planVersion"),
        ),
        (
            t("作出判断时的计划：", "Plan when decided: "),
            text(&decision, "sourcePlanVersion"),
        ),
    ] {
        if !version.is_empty() {
            let _ = write!(output, "<p>{label}<code>{}</code></p>", html(&version));
        }
    }
    let target = field(outcome, "target");
    let tasks = array_field(outcome, "taskRefs");
    if target.is_truthy() && tasks.length() > 0 {
        output.push_str(r#"<ul class="guidance-outcome-tasks">"#);
        for task in tasks.iter() {
            let id = text(&task, "id");
            let version = text(&task, "version");
            let params = UrlSearchParams::new()?;
            params.set("id", &text(outcome, "projectId"));
            params.set("run", &text(&target, "runId"));
            params.set("version", &text(&target, "statementVersionId"));
            params.set("task", &id);
            params.set("taskVersion", &version);
            let _ = write!(
                output,
                r#"<li><a href="theorems.html?{}" {}>{} · {}</a><code>{}</code></li>"#,
                html(&String::from(params.to_string())),
                task_attributes("execution", &id, &version),
                t("查看执行节点", "View execution node"),
                html(&id),
                html(&version)
            );
        }
        output.push_str("</ul>");
    }
    let decision_tasks = array_field(outcome, "decisionTaskRefs");
    if decision_tasks.length() > 0 {
        output.push_str(r#"<ul class="guidance-outcome-tasks">"#);
        for task in decision_tasks.iter() {
            let id = text(&task, "id");
            let version = text(&task, "version");
            output.push_str("<li>");
            if can_open_run_task {
                let _ = write!(
                    output,
                    r#"<button type="button" class="text-button" {}>{} · {}</button>"#,
                    task_attributes("decision", &id, &version),
                    t("查看判断关联节点", "View a node referenced by the decision"),
                    html(&id)
                );
            } else {
                let _ = write!(
                    output,
                    "<span>{} · {}</span>",
                    t("判断关联节点", "Node referenced by the decision"),
                    html(&id)
                );
            }
            let _ = write!(output, "<code>{}</code></li>", html(&version));
        }
        output.push_str("</ul>");
    }
    let evidence = array_field(outcome, "evidenceRefs");
    if evidence.length() > 0 {
        let _ = write!(
            output,
            r#"<div class="guidance-outcome-evidence"><strong>{}</strong><ul>"#,
            t("记录中的结果与证据", "Recorded results and evidence")
        );
        for reference in evidence.iter().filter_map(|value| value.as_string()) {
            let _ = write!(output, "<li><code>{}</code></li>", html(&reference));
        }
        output.push_str("</ul></div>");
    }
    output.push_str("</details></div>");
    Ok((output, reason))
}

fn task_attributes(kind: &str, id: &str, version: &str) -> String {
    format!(
        r#"data-guidance-task="{kind}" data-guidance-task-id="{}" data-guidance-task-version="{}""#,
        html(id),
        html(version)
    )
}
