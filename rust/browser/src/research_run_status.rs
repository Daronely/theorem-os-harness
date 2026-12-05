use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::{escape_html as escape, text as label},
    research_inbox::stamp,
    research_page::element,
    workbench_messages::localize,
};
use js_sys::Function;
use serde::Deserialize;
use std::{fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunState {
    status: String,
    title: String,
    detail: String,
    updated_at: String,
    elapsed_ms: Option<f64>,
    waiting_for_approval: bool,
    revising_plan: bool,
    has_task_route: bool,
    active: bool,
    stalled_minutes: Option<u64>,
    actions: Vec<Recovery>,
    controls_href: String,
}

#[derive(Deserialize)]
struct Recovery {
    id: String,
    label: String,
    href: String,
}

#[wasm_bindgen]
pub struct ResearchRunStatus {
    root: Element,
    english: bool,
    prose: Rc<Prose>,
    detail: Option<String>,
    actions: String,
    _click: Listener,
}

#[wasm_bindgen]
impl ResearchRunStatus {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        open_route: Function,
        review_plan: Function,
    ) -> Result<ResearchRunStatus, JsValue> {
        let document = root.owner_document().ok_or("Missing run status document")?;
        let window = document.default_view().ok_or("Missing run status window")?;
        let prose = Prose::workbench(window, document)?;
        root.set_class_name("problem-run-state");
        root.set_attribute("aria-labelledby", "problem-run-state-title")?;
        root.set_inner_html(
            r#"<header><div><p class="research-eyebrow"></p><h2 id="problem-run-state-title"></h2></div><span></span></header>
            <div data-run-status-detail></div><p class="problem-run-route-note" hidden></p><p role="status" hidden></p>
            <div class="research-actions"></div><p class="problem-run-updated"></p>"#,
        );
        element(&root, ".research-eyebrow")?.set_text_content(Some(label(
            english,
            "这次尝试",
            "This attempt",
        )));
        let click = Listener::new(root.clone().into(), "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| {
                    target
                        .closest("[data-problem-open-route], [data-problem-review-plan]")
                        .ok()
                        .flatten()
                })
            else {
                return;
            };
            let action = if button.has_attribute("data-problem-review-plan") {
                &review_plan
            } else {
                &open_route
            };
            if let Err(error) = action.call0(&JsValue::UNDEFINED) {
                web_sys::console::error_1(&error);
            }
        })?;
        Ok(Self {
            root,
            english,
            prose,
            detail: None,
            actions: String::new(),
            _click: click,
        })
    }

    pub fn update(&mut self, value: &str) -> Result<(), JsValue> {
        let state: RunState = serde_json::from_str(value).map_err(|error| error.to_string())?;
        let t = |zh, en| label(self.english, zh, en);
        self.root
            .set_attribute("data-problem-run-state", &state.status)?;
        element(&self.root, "h2")?.set_text_content(Some(&localize(self.english, &state.title)));
        element(&self.root, "header > span")?.set_text_content(Some(&format!(
            "{} {}",
            t("已用时", "Elapsed"),
            duration(state.elapsed_ms),
        )));
        if self.detail.as_deref() != Some(state.detail.as_str()) {
            self.prose.render_route(
                &element(&self.root, "[data-run-status-detail]")?,
                &localize(self.english, &state.detail),
                true,
            )?;
            self.detail = Some(state.detail.clone());
        }
        let route: HtmlElement = element(&self.root, ".problem-run-route-note")?.unchecked_into();
        route.set_hidden(state.has_task_route);
        route.set_text_content(Some(if state.active {
            t("任务路线还未生成；准备和计划进度会在这里更新。", "The task route is not ready yet. Preparation and planning progress will update here.")
        } else {
            t("这次尝试结束前没有生成任务路线。可先处理结束原因，再准备新的尝试。", "This attempt ended before a task route was recorded. Address the reason above before preparing another attempt.")
        }));
        let stalled: HtmlElement = element(&self.root, "[role=status]")?.unchecked_into();
        let stalled_notice = state.stalled_minutes.map(|minutes| {
            if self.english {
                format!("No new passing check or integrated result in {minutes} minutes.")
            } else {
                format!("已有 {minutes} 分钟没有新的检查通过或结果集成。")
            }
        });
        stalled.set_hidden(stalled_notice.is_none());
        if stalled.text_content().as_deref() != stalled_notice.as_deref() {
            stalled.set_text_content(stalled_notice.as_deref());
        }
        let actions = actions(&state, self.english);
        // Keep focused controls in place while a refresh only updates elapsed time or status text.
        if self.actions != actions {
            element(&self.root, ".research-actions")?.set_inner_html(&actions);
            self.actions = actions;
        }
        element(&self.root, ".problem-run-updated")?.set_text_content(Some(&format!(
            "{} {}",
            t("记录更新", "Record updated"),
            stamp(self.english, &state.updated_at),
        )));
        Ok(())
    }
}

fn duration(millis: Option<f64>) -> String {
    let Some(millis) = millis.filter(|value| value.is_finite()) else {
        return "--:--".into();
    };
    let seconds = (millis.max(0.0) / 1000.0).floor() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn actions(state: &RunState, english: bool) -> String {
    let t = |zh, en| label(english, zh, en);
    let controls = escape(&state.controls_href);
    let mut html = String::new();
    if state.waiting_for_approval && !state.revising_plan {
        write!(html, r#"<button type="button" class="button button-primary" data-problem-review-plan>{}</button>"#,
            t("审阅计划并决定", "Review the plan and decide")).unwrap();
    } else if !state.actions.is_empty() {
        for (index, action) in state.actions.iter().enumerate() {
            let class = if index == 0 {
                "button button-primary"
            } else {
                "button"
            };
            write!(
                html,
                r#"<a class="{class}" data-problem-recovery="{}" href="{}">{}</a>"#,
                escape(&action.id),
                escape(&action.href),
                escape(&localize(english, &action.label))
            )
            .unwrap();
        }
    } else if state.has_task_route {
        write!(html, r#"<button type="button" class="button button-primary" data-problem-open-route>{}</button>"#,
            t("查看当前证明路线", "Read the current proof route")).unwrap();
    } else {
        write!(
            html,
            r#"<a class="button button-primary" href="{controls}">{}</a>"#,
            t("查看运行进度", "View run progress")
        )
        .unwrap();
    }
    if state.active {
        write!(
            html,
            r#"<a class="button" data-problem-run-controls href="{controls}">{}</a>"#,
            t("管理或停止本次运行", "Manage or stop this run")
        )
        .unwrap();
    } else if state.has_task_route && !state.actions.is_empty() {
        write!(
            html,
            r#"<button type="button" class="text-button" data-problem-open-route>{}</button>"#,
            t("先阅读已保存的路线", "Read the saved route first")
        )
        .unwrap();
    }
    html
}
