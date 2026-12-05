use super::{
    Brief,
    model::{Decision, Formalization},
    nonempty, translate,
};
use crate::markup_text::escape_html as esc;
use js_sys::{Function, encode_uri_component};
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::JsValue;
use web_sys::{Url, UrlSearchParams};

pub(super) struct Labels {
    pub english: bool,
    pub format: Function,
}

impl Labels {
    pub fn display(&self, kind: &str, value: &JsValue) -> Result<String, JsValue> {
        Ok(self
            .format
            .call2(&JsValue::UNDEFINED, &kind.into(), value)?
            .as_string()
            .unwrap_or_default())
    }

    pub fn confirmation(&self, formalization: &Formalization) -> Result<String, JsValue> {
        let args = js_sys::Array::of2(
            &formalization.confirmation.clone().into(),
            &formalization.review_mode.clone().into(),
        );
        self.display("confirmation", &args.into())
    }

    pub fn decision<'a>(&self, decision: &'a Decision) -> &'a str {
        match decision.kind.as_deref() {
            Some("plan-edit") => translate(self.english, "计划修改", "Plan edit"),
            Some("plan-approval") => translate(self.english, "批准研究计划", "Plan approval"),
            _ => &decision.text,
        }
    }
}

fn prose(html: &mut String, value: &str) {
    let _ = write!(html, r#"<div data-brief-rich="prose">{}</div>"#, esc(value));
}

fn inline(html: &mut String, value: &str) {
    let _ = write!(
        html,
        r#"<span data-brief-rich="inline">{}</span>"#,
        esc(value)
    );
}

fn heading(html: &mut String, label: &str) {
    let _ = write!(html, "<section><h3>{label}</h3>");
}

fn identity(html: &mut String, label: &str, value: &str) {
    let _ = write!(html, "<dt>{label}</dt><dd><code>{}</code></dd>", esc(value));
}

fn closure_state(status: &str, display: &str) -> String {
    format!(
        r#"<span class="research-state" data-state="{}">{}</span>"#,
        esc(status),
        esc(display)
    )
}

pub(super) fn project(brief: &Brief, base: &str) -> Result<Option<String>, JsValue> {
    Ok(Url::new_with_base(&brief.run_href, base)?
        .search_params()
        .get("id")
        .filter(|id| !id.is_empty()))
}

pub(super) fn markup(brief: &Brief, labels: &Labels, base: &str) -> Result<String, JsValue> {
    let t = |zh, en| translate(labels.english, zh, en);
    let date = |value: &str| {
        labels
            .display("date", &value.into())
            .map(|value| esc(&value))
    };
    let status = |value: &str| {
        labels
            .display("status", &value.into())
            .map(|value| esc(&value))
    };
    let badge = |kind, value: &str| {
        labels
            .display(kind, &value.into())
            .map(|display| closure_state(value, &display))
    };
    let query = UrlSearchParams::new()?;
    query.set("run", &brief.selected_run_id);
    if let Some(project) = project(brief, base)? {
        query.set("project", &project);
    }
    let workspace = format!("problem.html?{}", String::from(query.to_string()));
    let acceptance = if !brief.accepted {
        status(&brief.acceptance.status)?
    } else if let Some(formalization) = &brief.formalization {
        match formalization.confirmation.as_deref() {
            Some("pending" | "rejected" | "interrupted" | "superseded") => t(
                "候选 Lean 陈述证明通过",
                "Candidate Lean statement accepted",
            )
            .into(),
            _ => t("Lean 陈述证明通过", "Lean statement accepted").into(),
        }
    } else {
        t("完整原题验收通过", "Full problem accepted").into()
    };
    let header_acceptance = if brief.accepted {
        acceptance.as_str()
    } else {
        t("尚未通过完整原题验收", "Full problem not accepted")
    };
    let mut html = format!(
        r#"<div class="workspace-brief-controls research-actions" data-brief-controls>
<button class="button" type="button" data-brief-action="markdown">Markdown</button>
<button class="button" type="button" data-brief-action="html">HTML</button>
<button class="button" type="button" data-brief-action="print">{}</button>
<a href="{}">{}</a><a href="{}">{}</a><div data-brief-bookmark></div>
</div><p class="research-error" role="alert" data-brief-error hidden></p>
<header class="workspace-brief-heading"><p class="research-eyebrow">TheoremOS · {}</p><h2>"#,
        t("打印 / 存为 PDF", "Print / Save as PDF"),
        esc(&brief.run_href),
        t("回到研究", "Open research"),
        esc(&workspace),
        t("题目工作区", "Problem workspace"),
        t("研究简报", "Research brief"),
    );
    inline(&mut html, &brief.title);
    let _ = write!(
        html,
        "</h2><p><span data-brief-generated></span> · {}</p>{}</header>",
        esc(&brief.environment),
        closure_state(
            if brief.accepted {
                "accepted"
            } else {
                "pending"
            },
            header_acceptance
        ),
    );
    heading(&mut html, t("问题", "Problem"));
    prose(&mut html, &brief.statement);
    let _ = write!(
        html,
        "<details data-brief-details=\"statement\"><summary>{}</summary><pre><code>{}</code></pre></details>",
        t("冻结的 Lean 陈述", "Frozen Lean statement"),
        esc(&brief.lean_statement),
    );
    if let Some(formalization) = &brief.formalization {
        let _ = write!(html, "<p>{}</p>", esc(&labels.confirmation(formalization)?));
    }
    let _ = write!(
        html,
        "<details data-brief-details=\"identity\"><summary>{}</summary><dl>",
        t("冻结身份", "Frozen identities")
    );
    identity(
        &mut html,
        t("原题源码摘要", "Original source digest"),
        &brief.source_digest,
    );
    if let Some(digest) = nonempty(&brief.environment_digest) {
        identity(&mut html, t("环境摘要", "Environment digest"), digest);
    }
    if let Some(digest) = brief
        .formalization
        .as_ref()
        .and_then(|item| nonempty(&item.evidence_digest))
    {
        identity(&mut html, t("形式化证据", "Formalization evidence"), digest);
    }
    html.push_str("</dl></details></section>");

    if !brief.attempts.is_empty() {
        heading(&mut html, t("历次尝试", "Research attempts"));
        html.push_str(r#"<ol class="workspace-attempts">"#);
        for attempt in &brief.attempts {
            let _ = write!(html, r#"<li><a href="{}">"#, esc(&attempt.href));
            inline(&mut html, &attempt.title);
            let display = if attempt.accepted {
                t("验收通过", "Accepted").into()
            } else {
                status(&attempt.status)?
            };
            let _ = write!(
                html,
                r#"</a><span>{display}</span><time datetime="{}">{}</time>"#,
                esc(&attempt.created_at),
                date(&attempt.created_at)?,
            );
            if let Some(failure) = nonempty(&attempt.failure) {
                let _ = write!(
                    html,
                    "<p>{}: {}</p>",
                    t("停止原因", "Stop reason"),
                    esc(failure)
                );
            }
            html.push_str("</li>");
        }
        html.push_str("</ol></section>");
    }
    if !brief.routes.is_empty() || !brief.tasks.is_empty() {
        heading(
            &mut html,
            t("记录的计划与尝试", "Recorded plans and attempts"),
        );
        let names: HashMap<&str, &str> = brief
            .tasks
            .iter()
            .map(|task| (task.id.as_str(), task.title.as_str()))
            .collect();
        fn task_name<'a>(names: &HashMap<&str, &'a str>, id: &'a str) -> &'a str {
            names.get(id).copied().unwrap_or(id)
        }
        for route in &brief.routes {
            let prerequisites = if route.prerequisites.is_empty() {
                "∅".into()
            } else {
                route
                    .prerequisites
                    .iter()
                    .map(|id| task_name(&names, id))
                    .collect::<Vec<_>>()
                    .join(" + ")
            };
            let _ = write!(
                html,
                r#"<div class="workspace-route"><strong>{}</strong><p>{} → {} → {}</p></div>"#,
                esc(&route.id),
                esc(&prerequisites),
                esc(task_name(&names, &route.closing_task_id)),
                esc(task_name(&names, &route.target_task_id)),
            );
        }
        html.push_str(r#"<ol class="workspace-brief-steps">"#);
        for task in &brief.tasks {
            let id = esc(&task.id);
            let _ = write!(
                html,
                r#"<li id="brief-task-{id}"><h4><a href="{}">"#,
                esc(&task.href)
            );
            inline(&mut html, &task.title);
            let _ = write!(
                html,
                r#"</a></h4><p class="workspace-step-state">{} · {}</p>"#,
                status(&task.kind)?,
                status(&task.proof_status)?
            );
            prose(&mut html, &task.objective);
            if let Some(statement) =
                nonempty(&task.statement).filter(|statement| *statement != task.objective)
            {
                prose(&mut html, statement);
            }
            if !task.depends_on.is_empty() {
                let _ = write!(html, "<p>{}: ", t("接在这些步骤之后", "Depends on"));
                for (index, id) in task.depends_on.iter().enumerate() {
                    let _ = write!(
                        html,
                        r##"{}<a href="#brief-task-{}">"##,
                        if index > 0 { " · " } else { "" },
                        esc(&String::from(encode_uri_component(id))),
                    );
                    inline(&mut html, task_name(&names, id));
                    html.push_str("</a>");
                }
                html.push_str("</p>");
            }
            if !task.premises.is_empty() {
                let _ = write!(html, "<p>{}: ", t("前提", "Premises"));
                inline(&mut html, &task.premises.join("; "));
                html.push_str("</p>");
            }
            if let Some(value) = nonempty(&task.derivation) {
                let _ = write!(
                    html,
                    r#"<div class="workspace-derivation"><h5>{}</h5>"#,
                    t("怎样推出", "Derivation")
                );
                prose(&mut html, value);
                html.push_str("</div>");
            }
            for (value, label) in [
                (&task.finding, t("研究结论", "Finding")),
                (&task.feedback, t("反馈", "Feedback")),
            ] {
                if let Some(value) = nonempty(value) {
                    let _ = write!(html, "<h5>{label}</h5>");
                    prose(&mut html, value);
                }
            }
            let _ = write!(
                html,
                r#"<details data-brief-details="task:{id}:{}"><summary>{} · {}</summary><code>{}</code>"#,
                esc(&task.version),
                t("版本与检查", "Version and checks"),
                task.checks.len(),
                esc(&task.version),
            );
            if let Some(commit) = nonempty(&task.commit) {
                let _ = write!(html, "<p><code>{}</code></p>", esc(commit));
            }
            for check in &task.checks {
                let message = if check.passed {
                    t("任务检查通过", "Task check passed")
                } else {
                    t("任务检查未通过", "Task check failed")
                };
                let _ = write!(html, "<p>{message} · <code>{}</code></p>", esc(&check.id));
            }
            html.push_str("</details></li>");
        }
        html.push_str("</ol></section>");
    }
    if !brief.decisions.is_empty() {
        heading(
            &mut html,
            t("人工决定与处理", "Human decisions and responses"),
        );
        for (index, decision) in brief.decisions.iter().enumerate() {
            html.push_str(r#"<div class="workspace-decision">"#);
            prose(&mut html, labels.decision(decision));
            let _ = write!(
                html,
                "<p>{}: {} · {}: {}",
                t("投递", "Delivery"),
                badge("status", &decision.delivery)?,
                t("决定", "Decision"),
                badge("status", &decision.decision)?,
            );
            if let Some(execution) = nonempty(&decision.execution) {
                let _ = write!(
                    html,
                    " · {}: {}",
                    t("执行", "Execution"),
                    badge("name", execution)?
                );
            }
            html.push_str("</p>");
            if let Some(reason) = nonempty(&decision.reason) {
                prose(&mut html, reason);
            }
            if !decision.evidence_refs.is_empty() {
                let _ = write!(
                    html,
                    r#"<details data-brief-details="decision:{index}"><summary>{}</summary>"#,
                    t("依据", "Evidence")
                );
                for value in &decision.evidence_refs {
                    let _ = write!(html, "<p><code>{}</code></p>", esc(value));
                }
                html.push_str("</details>");
            }
            html.push_str("</div>");
        }
        html.push_str("</section>");
    }
    heading(&mut html, t("独立验收", "Independent acceptance"));
    let _ = write!(
        html,
        "<p>{acceptance}</p><p>{}</p>",
        t(
            "任务检查与完整原题的验收分别记录。",
            "Task checks and full problem acceptance are recorded separately."
        )
    );
    if !brief.acceptance.checks.is_empty() {
        let _ = write!(
            html,
            r#"<details data-brief-details="acceptance"><summary>{} · {}</summary>"#,
            t("全部任务检查", "All task checks"),
            brief.acceptance.checks.len(),
        );
        for check in &brief.acceptance.checks {
            let label = if check.passed {
                t("通过", "Passed")
            } else {
                t("未通过", "Failed")
            };
            let _ = write!(
                html,
                "<p><code>{}</code> · {label} · <code>{}</code></p>",
                esc(&check.task_id),
                esc(&check.id)
            );
        }
        html.push_str("</details>");
    }
    html.push_str("</section>");
    heading(&mut html, t("用量与成果", "Usage and outcomes"));
    let _ = write!(
        html,
        "<p>{} {} · {} {}</p>",
        esc(&labels.display("tokens", &brief.usage.known_tokens.into())?),
        t("已记录 Token", "recorded tokens"),
        brief.usage.missing_entries,
        t("条记录缺少用量", "records without usage"),
    );
    for outcome in &brief.outcomes {
        let _ = write!(html, r#"<p><a href="{}">"#, esc(&outcome.href));
        inline(&mut html, &outcome.title);
        let _ = write!(html, "</a><br><code>{}</code></p>", esc(&outcome.detail));
    }
    html.push_str("</section>");
    Ok(html)
}
