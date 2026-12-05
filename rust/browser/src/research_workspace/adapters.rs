use super::{Context, Mounted, collections, stamp};
use crate::{
    research_brief::ResearchBriefView, research_page::field,
    research_task_evidence::render_task_evidence, workbench_messages::localize,
    workspace_records::WorkspaceRecords, workspace_search::WorkspaceSearchPanel,
    workspace_usage::WorkspaceUsageView,
};
use js_sys::{Array, Function, JSON, Number, Object, Promise, Reflect};
use serde_json::json;
use std::cell::RefCell;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::future_to_promise;
use web_sys::{AbortSignal, Element, RequestInit};

pub(super) fn callback<T: ?Sized>(closure: &Closure<T>) -> Function {
    closure.as_ref().unchecked_ref::<Function>().clone()
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        web_sys::console::error_1(&error);
    }
}

fn read(context: &Context) -> Closure<dyn Fn(String, AbortSignal) -> Promise> {
    let context = context.clone();
    Closure::new(move |path: String, signal: AbortSignal| {
        let context = context.clone();
        future_to_promise(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            loop {
                let result = context
                    .transport
                    .request(path.clone(), options.clone().unchecked_into())
                    .await;
                match result {
                    Err(cause) if renewed(&context, &signal, &cause) => continue,
                    result => return result,
                }
            }
        })
    })
}

fn renewed(context: &Context, signal: &AbortSignal, cause: &JsValue) -> bool {
    !signal.aborted() && context.transport.is_bound() && field(cause, "name") == "AbortError"
}

fn date(context: &Context) -> Closure<dyn Fn(String) -> String> {
    let english = context.english;
    Closure::new(move |value: String| stamp(english, &value))
}

fn prose(context: &Context, node: &Element, value: &JsValue, block: bool) -> Result<(), JsValue> {
    if let Some(value) = value.as_string() {
        context.prose.render_route(node, &value, block)?;
    } else {
        node.set_text_content(None);
    }
    Ok(())
}

fn usage_request(context: &Context) -> Closure<dyn Fn(String, AbortSignal, JsValue) -> Promise> {
    let context = context.clone();
    Closure::new(move |path: String, signal: AbortSignal, body: JsValue| {
        let context = context.clone();
        future_to_promise(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            if let Some(body) = body.as_string() {
                options.set_method("PUT");
                options.set_body_opt_str(Some(&body));
            }
            context
                .transport
                .request(path, options.unchecked_into())
                .await
                .map_err(|cause| {
                    let detail = Object::new();
                    let _ = Reflect::set(&detail, &"message".into(), &context.error(&cause).into());
                    let _ = Reflect::set(&detail, &"status".into(), &field(&cause, "status"));
                    let _ = Reflect::set(&detail, &"retryAt".into(), &field(&cause, "retryAt"));
                    let _ = Reflect::set(
                        &detail,
                        &"renewed".into(),
                        &(body.is_undefined() && renewed(&context, &signal, &cause)).into(),
                    );
                    detail.into()
                })
        })
    })
}

pub(super) fn usage(host: &Element, context: &Context) -> Result<Mounted, JsValue> {
    let request = usage_request(context);
    let format = formatter(context, false);
    let renderer = context.clone();
    let rich = Closure::<dyn Fn(Element, JsValue)>::new(move |node: Element, value: JsValue| {
        report(prose(&renderer, &node, &value, false))
    });
    let view = WorkspaceUsageView::new(
        host.clone(),
        context.english,
        true,
        callback(&request),
        callback(&format),
        callback(&rich),
    )?;
    Ok(Mounted::new((view, request, format, rich)))
}

#[derive(Default)]
struct Child(RefCell<Option<(Element, Mounted)>>);

impl Child {
    fn clear(&self, node: &Element) {
        let matching = self
            .0
            .borrow()
            .as_ref()
            .is_some_and(|(current, _)| current == node);
        if matching {
            self.0.take();
        }
        node.set_text_content(None);
    }

    fn replace(&self, node: Element, panel: Mounted) {
        self.0.replace(Some((node, panel)));
    }
}

pub(super) fn search(host: &Element, context: &Context) -> Result<Mounted, JsValue> {
    let request = read(context);
    let stamp = date(context);
    let renderer = context.clone();
    let history = Child::default();
    let mount = Closure::<dyn Fn(Element, String, JsValue)>::new(
        move |node: Element, kind: String, value: JsValue| {
            report(match kind.as_str() {
                "history" => {
                    history.clear(&node);
                    records(&node, &renderer, value.as_string().unwrap_or_default())
                        .map(|panel| history.replace(node, panel))
                }
                "inline" | "prose" => prose(&renderer, &node, &value, kind == "prose"),
                _ => {
                    history.clear(&node);
                    Ok(())
                }
            });
        },
    );
    let view = WorkspaceSearchPanel::new(
        host.clone(),
        context.english,
        callback(&request),
        callback(&mount),
        callback(&stamp),
    )?;
    Ok(Mounted::new((view, request, mount, stamp)))
}

pub(super) fn records(host: &Element, context: &Context, id: String) -> Result<Mounted, JsValue> {
    let request = read(context);
    let format = formatter(context, true);
    let renderer = context.clone();
    let brief_view = Child::default();
    let mount = Closure::<dyn Fn(Element, String, JsValue)>::new(
        move |node: Element, kind: String, value: JsValue| {
            report(match kind.as_str() {
                "brief" => {
                    brief_view.clear(&node);
                    brief(&node, &renderer, &value).map(|panel| brief_view.replace(node, panel))
                }
                "task" => task(&node, &renderer, &value),
                "inline" | "prose" => prose(&renderer, &node, &value, kind == "prose"),
                _ => {
                    brief_view.clear(&node);
                    Ok(())
                }
            });
        },
    );
    let helpers = Object::new();
    Reflect::set(&helpers, &"request".into(), &callback(&request))?;
    Reflect::set(&helpers, &"format".into(), &callback(&format))?;
    Reflect::set(&helpers, &"mount".into(), &callback(&mount))?;
    let view = WorkspaceRecords::new(host.clone(), context.english, id, helpers.into())?;
    Ok(Mounted::new((view, request, format, mount)))
}

fn brief(host: &Element, context: &Context, data: &JsValue) -> Result<Mounted, JsValue> {
    let article = context.document.create_element("article")?;
    article.set_class_name("workspace-brief");
    article.set_attribute("data-research-brief", "")?;
    host.append_child(&article)?;
    let format = formatter(context, true);
    let renderer = context.clone();
    let bookmark = Child::default();
    let mount = Closure::<dyn Fn(Element, String, JsValue)>::new(
        move |node: Element, kind: String, value: JsValue| {
            report(match kind.as_str() {
                "bookmark" => {
                    bookmark.clear(&node);
                    let values = value.unchecked_into::<Array>();
                    let run = values.get(0).as_string().unwrap_or_default();
                    let mut target = json!({"kind":"run","runId":run});
                    if let Some(project) = values.get(1).as_string().filter(|id| !id.is_empty()) {
                        target["projectId"] = project.into();
                    }
                    collections::mount_bookmark(&node, renderer.clone(), target)
                        .map(|panel| bookmark.replace(node, panel))
                }
                "inline" | "prose" => prose(&renderer, &node, &value, kind == "prose"),
                _ => {
                    bookmark.clear(&node);
                    Ok(())
                }
            });
        },
    );
    let renderer = context.prose.clone();
    let math = Closure::<dyn Fn() -> Promise>::new(move || renderer.math_runtime());
    let view = ResearchBriefView::new(
        article,
        context.english,
        callback(&format),
        callback(&mount),
        callback(&math),
    )?;
    view.update(data)?;
    Ok(Mounted::new((view, format, mount, math)))
}

fn task(host: &Element, context: &Context, record: &JsValue) -> Result<(), JsValue> {
    let encoded = String::from(JSON::stringify(record)?);
    let task = serde_json::from_str(&encoded).map_err(|error| error.to_string())?;
    render_task_evidence(
        host,
        Some(&task),
        std::slice::from_ref(&task),
        None,
        &context.prose,
        context.english,
    )
}

fn formatter(context: &Context, evidence: bool) -> Closure<dyn Fn(String, JsValue) -> String> {
    let context = context.clone();
    Closure::new(move |kind: String, value: JsValue| {
        let string = value.as_string().unwrap_or_default();
        let number = || value.as_f64().unwrap_or_default();
        match kind.as_str() {
            "date" => stamp(context.english, &string),
            "tokens" => tokens(number(), context.english),
            "duration" => duration(number(), context.english),
            "confirmation" => confirmation(&context, value.unchecked_into()),
            "status" if evidence => evidence_status(&context, &string),
            _ => name(&context, &string),
        }
    })
}

fn name(context: &Context, value: &str) -> String {
    let labels = match value {
        "queued" => ("排队中", "Queued"),
        "running" => ("进行中", "Running"),
        "completed" => ("已完成", "Completed"),
        "validating" => ("正在校验", "Validating"),
        "failed" => ("失败", "Failed"),
        "cancelled" => ("已取消", "Cancelled"),
        _ => return localize(context.english, value).into_owned(),
    };
    context.text(labels.0, labels.1).into()
}

fn evidence_status(context: &Context, status: &str) -> String {
    let labels = match status {
        "accepted" => ("验收通过", "Accepted"),
        "confirmed" => ("已确认", "Confirmed"),
        "approved" => ("审核通过", "Approved"),
        "checked" => ("检查通过", "Checked"),
        "applied" => ("已应用", "Applied"),
        "recorded" => ("已记录", "Recorded"),
        "goal" => ("原题目标", "Original goal"),
        "lemma" => ("辅助引理", "Helper lemma"),
        "research" => ("研究任务", "Research task"),
        "sketch" => ("证明思路", "Proof sketch"),
        "evaluated_passed" => ("完整原题验收通过", "Full problem accepted"),
        "limit_reached" => ("达到预算后结束", "Stopped at the budget limit"),
        "evaluated_failed" | "evaluated_rejected" => ("验收未通过", "Acceptance failed"),
        _ => return name(context, status),
    };
    context.text(labels.0, labels.1).into()
}

fn confirmation(context: &Context, values: Array) -> String {
    let value = values.get(0).as_string();
    let zh = match value.as_deref() {
        Some("manual") => "原题含义：你已确认 Lean 陈述。",
        Some("pending") => "原题含义：后台审核中；代码与已有 Lean 验收结果可继续使用。",
        Some("rejected") => "原题含义：审核要求修改陈述；已有代码与证明对应此候选。",
        Some("interrupted") => {
            "原题含义：审核已停止，尚未审核通过；已有代码与 Lean 验收结果已保留。"
        }
        Some("superseded") => "原题含义：此陈述已被新版本替代；已有代码与证明对应旧候选。",
        _ if values.get(1) == "direct" => "Lean 陈述编译通过；原题含义请查看形式化记录。",
        Some("automatic") => "原题含义：模型审核通过，未经人工确认。",
        _ => "原题含义：未记录确认方式，请核对 Lean 陈述。",
    };
    localize(context.english, zh).into_owned()
}

fn tokens(value: f64, english: bool) -> String {
    let fixed = |number| {
        Number::from(number)
            .to_fixed(1)
            .map(String::from)
            .unwrap_or_default()
    };
    if english && value >= 1e6 {
        format!("{}M", fixed(value / 1e6))
    } else if english && value >= 1e4 {
        format!("{}K", (value / 1e3).round())
    } else if !english && value >= 1e8 {
        format!("{} 亿", fixed(value / 1e8))
    } else if !english && value >= 1e6 {
        format!("{} 万", (value / 1e4).round())
    } else if !english && value >= 1e4 {
        format!("{} 万", fixed(value / 1e4).trim_end_matches(".0"))
    } else {
        value.to_string()
    }
}

fn duration(value: f64, english: bool) -> String {
    let seconds = (value / 1000.0) as u64;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    match (hours, minutes % 60, seconds % 60) {
        (0, 0, s) => {
            if english {
                format!("{s} s")
            } else {
                format!("{s} 秒")
            }
        }
        (0, m, 0) => {
            if english {
                format!("{m} min")
            } else {
                format!("{m} 分钟")
            }
        }
        (0, m, s) => {
            if english {
                format!("{m} min {s} s")
            } else {
                format!("{m} 分 {s} 秒")
            }
        }
        (h, 0, _) => {
            if english {
                format!("{h} h")
            } else {
                format!("{h} 小时")
            }
        }
        (h, m, _) => {
            if english {
                format!("{h} h {m} min")
            } else {
                format!("{h} 小时 {m} 分")
            }
        }
    }
}
