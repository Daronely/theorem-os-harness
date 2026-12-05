use super::{Names, label, name, short_name, with_chips, workbench_trajectory_plan_markup};
use crate::{archive_chrome::lucide_icon, markup_text::escape_html as escape};
use js_sys::Function;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt::Write;
use wasm_bindgen::prelude::*;
use web_sys::Document;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    run_id: String,
    live: bool,
    key: String,
    simple: bool,
    retry: bool,
    proofs: usize,
    final_source: bool,
    own: bool,
    checked_version: Option<String>,
    usage: Option<String>,
    lead: Option<String>,
    tone: String,
    names: Names,
    tasks: Names,
    modes: Vec<String>,
    open_mode: Option<String>,
    end_label: Option<String>,
    goals: Option<Vec<Goal>>,
    latest: Option<Latest>,
}

#[derive(Deserialize)]
struct Goal {
    name: String,
    state: String,
}

#[derive(Deserialize)]
struct Latest {
    message: String,
    at: String,
    clock: String,
    elapsed: String,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Content {
    title: String,
    code: bool,
    meta: Vec<String>,
    badge: Option<(String, String)>,
    body: String,
    continuation: Option<Continuation>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Continuation {
    run_id: String,
    task_id: String,
    commit: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_version: Option<String>,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn string_values(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn call(function: &Function, value: &str) -> String {
    function
        .call1(&JsValue::UNDEFINED, &value.into())
        .ok()
        .and_then(|response| response.as_string())
        .unwrap_or_default()
}

fn svg(document: &Document, name: &str) -> String {
    lucide_icon(document, name)
        .ok()
        .flatten()
        .map(|node| node.outer_html())
        .unwrap_or_default()
}

fn outcome_tone(status: &str) -> &str {
    match status {
        "passed" => "passed",
        "failed" => "failed",
        "conditional" => "warning",
        _ => "running",
    }
}

#[wasm_bindgen]
pub fn workbench_trajectory_outcome_text(
    outcome: &str,
    headline: Option<String>,
    translator: &Function,
) -> String {
    let (key, arguments) = match (
        outcome,
        headline.as_deref().filter(|value| !value.is_empty()),
    ) {
        ("passed", _) => ("Lean 检查通过", Vec::new()),
        ("conditional", _) => ("有条件通过：依赖的任务还没有证完", Vec::new()),
        ("running", _) => ("检查中", Vec::new()),
        (_, Some(headline)) => ("未通过：{0}", vec![headline]),
        _ => ("未通过", Vec::new()),
    };
    crate::browser_translate::translated(translator, key, &arguments)
}

#[wasm_bindgen]
pub fn workbench_trajectory_delivery_title(kind: &str, translator: &Function) -> String {
    let title = match kind {
        "review" => "审阅意见",
        "research" => "研究发现",
        "progress" => "研究进展",
        "failure" => "失败报告",
        "backtranslation" => "声明回译",
        "statement-review" => "声明审阅",
        _ => return kind.to_owned(),
    };
    crate::browser_translate::translated(translator, title, &[])
}

struct View<'a> {
    context: Context,
    document: Document,
    translator: &'a Function,
    localize: &'a Function,
    event_label: &'a Function,
    phase_label: &'a Function,
}

impl View<'_> {
    fn translate(&self, key: &str, args: &[&str]) -> String {
        crate::browser_translate::translated(self.translator, key, args)
    }

    fn plan(&self, plan: &Value, first: bool) -> Result<String, JsValue> {
        let markup = workbench_trajectory_plan_markup(
            &plan.to_string(),
            first,
            &serde_json::to_string(&self.context.tasks).map_err(super::serde_error)?,
            &format!("{}-plan", self.context.key),
            self.translator,
            self.localize,
        )?;
        Ok(if markup.is_empty() {
            markup
        } else {
            format!(r#"<div class="trajectory-plan-details">{markup}</div>"#)
        })
    }

    fn rechecks(&self, results: &Value) -> String {
        let mut body = String::from(r#"<ul class="trajectory-rechecks">"#);
        for result in results.as_array().into_iter().flatten() {
            let passed = result["passed"] == true;
            let conditional = result["conditional"] == true;
            let headline = text(&result["ref"]["check"]["headline"]);
            let (tone, mark, status) = if passed {
                (
                    if conditional { "warning" } else { "passed" },
                    svg(&self.document, "check"),
                    self.translate(
                        if conditional {
                            "有条件通过"
                        } else {
                            "通过"
                        },
                        &[],
                    ),
                )
            } else {
                (
                    "failed",
                    r#"<span class="trajectory-dot" aria-hidden="true"></span>"#.into(),
                    self.translate(
                        if headline.is_empty() {
                            "未通过"
                        } else {
                            "未通过：{0}"
                        },
                        &[headline],
                    ),
                )
            };
            let task = escape(name(&self.context.tasks, text(&result["taskId"])));
            write!(
                body,
                r#"<li class="{tone}">{mark}<code>{task}</code><span>{}</span></li>"#,
                escape(&status)
            )
            .unwrap();
        }
        body.push_str("</ul>");
        body
    }

    fn end(&self) -> String {
        let Some(goals) = &self.context.goals else {
            return String::new();
        };
        let mut body = String::new();
        for (key, states, tone) in [
            ("已通过 Lean 检查 {0}", &["proved", "checked"][..], "passed"),
            ("有条件成立 {0}", &["conditional"][..], "warning"),
            ("仍未解决 {0}", &["open", "working", "planned"][..], ""),
        ] {
            let ids = goals
                .iter()
                .filter(|goal| states.contains(&goal.state.as_str()))
                .map(|goal| goal.name.as_str())
                .collect::<Vec<_>>();
            if !ids.is_empty() {
                let summary = with_chips(self.translator, key, &ids, short_name);
                let data_tone = if tone.is_empty() { "open" } else { tone };
                write!(body, r#"<p class="trajectory-result {tone}" data-end-goals="{data_tone}">{summary}</p>"#).unwrap();
            }
        }
        body
    }

    fn result(&self, outcome: &str, headline: Option<String>) -> String {
        let label = workbench_trajectory_outcome_text(outcome, headline, self.translator);
        format!(
            r#"<p class="trajectory-result {}">{}</p>"#,
            outcome_tone(outcome),
            escape(&label)
        )
    }

    fn buttons(&self, step: &Value, title: &str, number: &str) -> (String, Option<Continuation>) {
        let mut buttons = String::new();
        let key = escape(&self.context.key);
        for mode in &self.context.modes {
            let label = match mode.as_str() {
                "code" => "看代码",
                "diff" => "对比上一版",
                "feedback" => "看 Lean 反馈",
                "ask" => "问为什么",
                "finding" => "展开全文",
                _ => continue,
            };
            let open = self.context.open_mode.as_deref() == Some(mode.as_str());
            write!(
                buttons,
                r#"<button type="button" class="text-button{}" aria-expanded="{open}"{} data-focus-key="{key}-{mode}" data-trajectory-mode="{mode}">{}{}</button>"#,
                if open { " active" } else { "" }, if open { r#" aria-controls="trajectory-viewer""# } else { "" },
                label_html(self, label), svg(&self.document, "panel-right"),
            ).unwrap();
        }
        if step["kind"] == "delivery" {
            return (actions(buttons), None);
        }
        let version = &step["ref"]["version"];
        if version.is_null() && step["kind"] == "proof" && self.context.final_source {
            write!(
                buttons, r#"<button type="button" class="text-button" data-action="open-source">{}{}</button>"#,
                label_html(self, "完整源码"), svg(&self.document, "arrow-up-right"),
            ).unwrap();
        }
        let saved = version.get("source").is_some();
        let attempt = step["kind"] == "attempt";
        let continuation = if saved && self.context.own {
            let task_id = text(&version["taskId"]);
            let commit = text(&version["commit"]);
            let task_version = self
                .context
                .checked_version
                .clone()
                .filter(|value| !value.is_empty());
            let label = if attempt || (self.context.proofs > 1 && step["assembled"] != true) {
                format!("{title} · {number}")
            } else {
                title.to_owned()
            };
            write!(
                buttons,
                r#"<button type="button" class="text-button" data-focus-key="{key}-continue" data-trajectory-continue title="{}">{}{}</button>"#,
                label_html(self, "用这道题开一次新运行，把这一版的代码交给每个 Agent 参考"),
                svg(&self.document, "git-branch-plus"), label_html(self, "从这一版继续"),
            ).unwrap();
            if attempt && step["outcome"] == "passed" && step["reused"] != true {
                let mut query = form_urlencoded::Serializer::new(String::new());
                query
                    .append_pair("create", "1")
                    .append_pair("fromRun", &self.context.run_id)
                    .append_pair("task", task_id)
                    .append_pair("commit", commit);
                if let Some(version) = &task_version {
                    query.append_pair("taskVersion", version);
                }
                write!(
                    buttons,
                    r#"<a class="text-button" data-save-library href="library.html?{}">{}{}</a>"#,
                    escape(&query.finish()),
                    svg(&self.document, "book-open"),
                    label_html(self, "保存到我的 Library"),
                )
                .unwrap();
            }
            Some(Continuation {
                run_id: self.context.run_id.clone(),
                task_id: task_id.into(),
                commit: commit.into(),
                label,
                task_version,
            })
        } else {
            None
        };
        if attempt && !saved && !self.context.live {
            write!(
                buttons,
                r#"<span class="trajectory-note">{}</span>"#,
                label_html(self, "这一版的代码没有保存")
            )
            .unwrap();
        }
        (actions(buttons), continuation)
    }

    fn render(&self, step: &Value) -> Result<Content, JsValue> {
        let ctx = &self.context;
        let mut content = Content::default();
        let task = |id| name(&ctx.tasks, id);
        let worker = |id: &str| {
            if ctx.simple || id.is_empty() {
                String::new()
            } else {
                name(&ctx.names, id).to_owned()
            }
        };
        let t = |key| self.translate(key, &[]);
        let kind = text(&step["kind"]);
        match kind {
            "problem" => {
                content.title = t("读题");
                let ids = string_values(&step["targets"]);
                if !ids.is_empty() {
                    content.body = format!(
                        r#"<p class="trajectory-result">{}</p>"#,
                        with_chips(self.translator, "要证明 {0}", &ids, short_name)
                    );
                }
            }
            "plan" => {
                let first = step["first"] == true;
                content.title = t(if first {
                    "拟定计划"
                } else {
                    "调整计划"
                });
                content.meta.push(worker(text(&step["workerId"])));
                content.body = self.plan(&step["plan"], first)?;
            }
            "attempt" | "proof" => {
                let assembled = step["assembled"] == true;
                let attempt = kind == "attempt";
                let outcome = text(&step["outcome"]);
                let number = self.translate("第 {0} 次", &[&step["number"].to_string()]);
                let headline = step["ref"]["check"]["headline"].as_str().map(str::to_owned);
                let task_title = if attempt {
                    task(text(&step["taskId"])).to_owned()
                } else {
                    t(if assembled {
                        "组装完整证明"
                    } else {
                        "完整证明"
                    })
                };
                content.title = if attempt && ctx.retry {
                    number.clone()
                } else {
                    task_title.clone()
                };
                content.code = attempt && !ctx.retry;
                content.meta.push(worker(text(&step["workerId"])));
                if attempt && ctx.retry {
                    content.meta.push(workbench_trajectory_outcome_text(
                        outcome,
                        headline.clone(),
                        self.translator,
                    ));
                } else {
                    if (attempt && (!ctx.simple || step["number"] != 1))
                        || (!attempt && !assembled && ctx.proofs > 1)
                    {
                        content.meta.push(number.clone());
                    }
                    content.body.push_str(&self.result(outcome, headline));
                }
                if attempt {
                    content.meta.extend(ctx.usage.iter().cloned());
                    content.badge = if step["integrated"] == true {
                        Some((t("已集成"), "passed".into()))
                    } else if step["reused"] == true {
                        Some((t("沿用上次检查"), "muted".into()))
                    } else {
                        None
                    };
                    let note = text(&step["note"]);
                    if !note.is_empty() {
                        content.body.push_str(&quote(note));
                    }
                }
                let (buttons, continuation) = self.buttons(step, &task_title, &number);
                content.body.push_str(&buttons);
                content.continuation = continuation;
            }
            "recheck" => {
                content.title = t("重新检查");
                content.body = self.rechecks(&step["results"]);
            }
            "edit" => {
                content.title = t(if step["edit"]["status"] == "rejected" {
                    "计划修改未被接受"
                } else {
                    "你修改了计划"
                });
                if let Some(plan) = step.get("plan") {
                    content.body = self.plan(plan, false)?;
                } else {
                    let ids = string_values(&step["edit"]["affectedTasks"]);
                    if !ids.is_empty() {
                        content.body = format!(
                            r#"<p class="trajectory-result">{}</p>"#,
                            with_chips(self.translator, "涉及 {0}", &ids, task)
                        );
                    }
                }
                if step["results"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty())
                {
                    content.body.push_str(&self.rechecks(&step["results"]));
                }
            }
            "guidance" => {
                let guidance = &step["guidance"];
                let recipient = &guidance["recipient"];
                let id = text(&recipient["id"]);
                let to = match text(&recipient["kind"]) {
                    "lead" => ctx
                        .lead
                        .as_deref()
                        .map(|lead| name(&ctx.names, lead))
                        .unwrap_or("Lead"),
                    "task" => task(id),
                    _ if id.is_empty() => "Agent",
                    _ => name(&ctx.names, id),
                };
                content.title = t("你的指导");
                content.meta.push(format!("→ {to}"));
                content.badge = match text(&guidance["status"]) {
                    "queued" => Some(("排队中", "muted")),
                    "delivered" => Some(("已送达", "passed")),
                    "deferred" => Some(("暂缓", "warning")),
                    "failed" => Some(("失败", "failed")),
                    _ => None,
                }
                .map(|(label, tone)| (t(label), tone.into()));
                content.body = quote(&call(self.localize, text(&guidance["text"])));
            }
            "delivery" => {
                let delivery = &step["delivery"];
                content.title =
                    workbench_trajectory_delivery_title(text(&delivery["kind"]), self.translator);
                let task_id = text(&delivery["taskId"]);
                content.meta.extend([
                    worker(text(&delivery["producer"])),
                    task(task_id).to_owned(),
                ]);
                content.badge = match text(&delivery["status"]) {
                    "accepted" => Some("审阅接受"),
                    "changes_requested" => Some("请求修改"),
                    "verified" => Some("记录为已验证"),
                    "failed" => Some("失败"),
                    "superseded" => Some("已被替代"),
                    "conditional" => Some("有条件结果"),
                    _ => None,
                }
                .map(|label| (t(label), ctx.tone.clone()));
                let summary = text(&delivery["summary"]);
                if !summary.is_empty() {
                    content.body = quote(&call(self.localize, summary));
                }
                content.body.push_str(&self.buttons(step, "", "").0);
            }
            "evaluation" => {
                content.title = t("独立验收完整原题");
                let outcome = text(&step["outcome"]);
                let title = match outcome {
                    "passed" => "通过",
                    "running" => "验收中",
                    _ => "未通过",
                };
                content.body = format!(
                    r#"<p class="trajectory-result {}">{}</p>"#,
                    outcome_tone(outcome),
                    label_html(self, title)
                );
            }
            "notice" | "stop" => {
                let json = js_sys::JSON::parse(&step["event"].to_string())?;
                content.title = self
                    .event_label
                    .call1(&JsValue::UNDEFINED, &json)?
                    .as_string()
                    .unwrap_or_default();
                if kind == "notice" {
                    let id = text(&step["event"]["details"]["taskId"]);
                    let count = step["count"].as_u64().unwrap_or(0);
                    content.meta.push(task(id).to_owned());
                    if count > 1 {
                        content.meta.push(format!("×{count}"));
                    }
                }
            }
            "approval" => {
                content.title = t(match text(&step["event"]["type"]) {
                    "plan_approved" => "你批准了研究计划，Agent 开始工作",
                    "plan_approval_requested" => "研究计划等你批准",
                    _ => "运行结束时研究计划仍未批准",
                });
            }
            "end" => {
                content.title = match text(&step["status"]) {
                    "cancelled" => t("运行已取消"),
                    "error" => t("运行失败"),
                    _ => ctx.end_label.clone().unwrap_or_default(),
                };
                content.body = self.end();
            }
            "live" => {
                content.title = t("进行中");
                if let Some(latest) = &ctx.latest {
                    content
                        .body
                        .push_str(r#"<p class="trajectory-live-latest">"#);
                    if !latest.elapsed.is_empty() {
                        write!(
                            content.body,
                            r#"<time datetime="{}" title="{}">{}</time>"#,
                            escape(&latest.at),
                            escape(&latest.clock),
                            escape(&latest.elapsed)
                        )
                        .unwrap();
                    }
                    let message = latest.message.split('\n').next().unwrap_or_default();
                    write!(content.body, "<span>{}</span></p>", escape(message)).unwrap();
                }
                content.body.push_str(r#"<ul class="trajectory-live">"#);
                for item in step["workers"].as_array().into_iter().flatten() {
                    let id = name(&ctx.names, text(&item["id"]));
                    let phase = call(self.phase_label, text(&item["phase"]));
                    write!(
                        content.body,
                        r#"<li><span class="trajectory-live-worker">{}</span><span>{}</span>"#,
                        escape(id),
                        escape(&phase)
                    )
                    .unwrap();
                    let id = text(&item["task"]);
                    if !id.is_empty() {
                        write!(content.body, "<code>{}</code>", escape(task(id))).unwrap();
                    }
                    content.body.push_str("</li>");
                }
                content.body.push_str("</ul>");
            }
            _ => {}
        }
        Ok(content)
    }
}

fn actions(buttons: String) -> String {
    if buttons.is_empty() {
        buttons
    } else {
        format!(r#"<div class="trajectory-actions">{buttons}</div>"#)
    }
}

fn quote(text: &str) -> String {
    format!(r#"<p class="trajectory-quote">{}</p>"#, escape(text))
}

fn label_html(view: &View, key: &str) -> String {
    label(view.translator, key, &[])
}

#[wasm_bindgen]
pub fn workbench_trajectory_step_content(
    step: &str,
    context: &str,
    translator: &Function,
    localize: &Function,
    event_label: &Function,
    phase_label: &Function,
) -> Result<String, JsValue> {
    let step = serde_json::from_str(step).map_err(super::serde_error)?;
    let context = serde_json::from_str(context).map_err(super::serde_error)?;
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or("Missing trajectory document")?;
    let view = View {
        context,
        document,
        translator,
        localize,
        event_label,
        phase_label,
    };
    serde_json::to_string(&view.render(&step)?).map_err(super::serde_error)
}
