use super::{field, present, string};
use crate::{
    archive_chrome::{lucide_icon, render_archive_icons},
    archive_markup::icon,
    browser_translate::translated,
    markup_text::escape_html as esc,
};
use js_sys::{Date, Function};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, Window};

#[wasm_bindgen]
pub struct ChatProofStatusView {
    root: Element,
    state: Element,
    heading: Element,
    active_icon: String,
    stop: Element,
    description: Element,
    queue: Element,
    background: Element,
    verdict: Element,
}

#[wasm_bindgen]
impl ChatProofStatusView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element, translate: Function) -> Result<ChatProofStatusView, JsValue> {
        root.set_class_name("research-conversation-status");
        root.set_inner_html(&format!(
            r#"
<div class="chat-task-status-line">
  <p class="research-conversation-state" role="status" aria-atomic="true"><strong></strong></p>
  <button type="button" class="text-button" data-research-stop>{}</button>
</div>
<div class="chat-thread-slot" data-chat-status-meta-slot></div>
<p class="research-conversation-description"></p>
<div class="chat-thread-slot" data-chat-status-failure-slot></div>
<p class="research-conversation-latest" data-formalization-queue></p>
<p class="chat-statement-verdict" data-chat-background-review role="status"></p>
<p class="chat-statement-verdict" data-statement-verdict></p>"#,
            esc(&translated(&translate, "停止解题", &[])),
        ));
        let query = |selector| -> Result<Element, JsValue> {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        Ok(Self {
            root: root.clone(),
            state: query(".research-conversation-state")?,
            heading: query(".research-conversation-state > strong")?,
            active_icon: String::new(),
            stop: query("[data-research-stop]")?,
            description: query(".research-conversation-description")?,
            queue: query("[data-formalization-queue]")?,
            background: query("[data-chat-background-review]")?,
            verdict: query("[data-statement-verdict]")?,
        })
    }

    pub fn update(&mut self, status: &JsValue, show_stop: bool) -> Result<(), JsValue> {
        for key in ["active", "accepted", "failed"] {
            self.root.set_attribute(
                &format!("data-{key}"),
                if present(status, key) {
                    "true"
                } else {
                    "false"
                },
            )?;
        }
        let icon = string(status, "icon");
        if self.active_icon != icon {
            if let Some(old) = self.state.query_selector("svg")? {
                old.remove();
            }
            if let Some(document) = self.root.owner_document()
                && let Some(icon) = lucide_icon(&document, &icon)?
            {
                self.state.insert_before(&icon, Some(&self.heading))?;
            }
            self.active_icon = icon;
        }
        set_text(&self.heading, &string(status, "title"));
        place(
            &self.state.parent_element().ok_or("Missing status row")?,
            &self.stop,
            show_stop,
            None,
        )?;
        let failure = self
            .root
            .query_selector("[data-chat-status-failure-slot]")?
            .ok_or("Missing failure slot")?;
        let description = string(status, "description");
        set_text(&self.description, &description);
        place(
            &self.root,
            &self.description,
            present(status, "showDescription"),
            Some(&failure),
        )?;
        let mut next = None;
        for (element, key) in [
            (&self.verdict, "verdict"),
            (&self.background, "background"),
            (&self.queue, "queue"),
        ] {
            let value = string(status, key);
            let visible = !value.is_empty();
            set_text(element, &value);
            place(&self.root, element, visible, next)?;
            if visible {
                next = Some(element);
            }
        }
        Ok(())
    }
}

fn set_text(node: &Element, text: &str) {
    if node.text_content().as_deref() != Some(text) {
        node.set_text_content(Some(text));
    }
}

fn place(
    parent: &Element,
    node: &Element,
    visible: bool,
    next: Option<&Element>,
) -> Result<(), JsValue> {
    if visible {
        if node.parent_element().is_none() {
            parent.insert_before(node, next.map(AsRef::as_ref))?;
        }
    } else {
        node.remove();
    }
    Ok(())
}

#[wasm_bindgen]
pub struct ChatProofMetaView {
    root: Element,
    time: Element,
    tokens: Element,
    live: Element,
    stop: Element,
    window: Window,
    ticker: Option<(i32, Closure<dyn FnMut()>)>,
    period: (String, String),
}

#[wasm_bindgen]
impl ChatProofMetaView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element, translate: &Function) -> Result<ChatProofMetaView, JsValue> {
        let t = |key| esc(&translated(translate, key, &[]));
        root.set_class_name("research-conversation-meta");
        root.set_attribute("data-chat-run-meta", "")?;
        root.set_inner_html(&format!(
            r#"<time></time><span></span>
<button type="button" class="text-button" data-research-artifact="live">{}{}</button>
<button type="button" class="text-button" data-research-stop>{}</button>"#,
            icon("panel-right"),
            t("实时工作区"),
            t("停止解题"),
        ));
        let query = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        render_archive_icons()?;
        Ok(Self {
            root: root.clone(),
            time: query("time")?,
            tokens: query("span")?,
            live: query("[data-research-artifact=live]")?,
            stop: query("[data-research-stop]")?,
            window: web_sys::window().ok_or("Missing window")?,
            ticker: None,
            period: (String::new(), String::new()),
        })
    }

    pub fn update(
        &mut self,
        process: &JsValue,
        token_label: Option<String>,
        show_live: bool,
        show_stop: bool,
    ) -> Result<(), JsValue> {
        let from = string(process, "startedAt");
        let to = string(process, "endedAt");
        if self.period.0 != from || self.period.1 != to {
            self.stop_ticking();
            self.time.set_attribute("datetime", &from)?;
            if !from.is_empty() {
                let start = Date::parse(&from);
                if to.is_empty() {
                    let time = self.time.clone();
                    let tick = Closure::<dyn FnMut()>::new(move || {
                        show_elapsed(&time, Date::now() - start)
                    });
                    let id = self
                        .window
                        .set_interval_with_callback_and_timeout_and_arguments_0(
                            tick.as_ref().unchecked_ref(),
                            1000,
                        )?;
                    self.ticker = Some((id, tick));
                    show_elapsed(&self.time, Date::now() - start);
                } else {
                    show_elapsed(&self.time, Date::parse(&to) - start);
                }
            }
            self.period = (from, to);
        }
        let mut next = None;
        for (node, visible) in [
            (&self.stop, show_stop),
            (&self.live, show_live),
            (&self.tokens, token_label.is_some()),
            (&self.time, !self.period.0.is_empty()),
        ] {
            place(&self.root, node, visible, next)?;
            if visible {
                next = Some(node);
            }
        }
        if let Some(text) = token_label {
            set_text(&self.tokens, &text);
        }
        Ok(())
    }
}

impl ChatProofMetaView {
    fn stop_ticking(&mut self) {
        if let Some((id, _)) = self.ticker.take() {
            self.window.clear_interval_with_handle(id);
        }
    }
}

impl Drop for ChatProofMetaView {
    fn drop(&mut self) {
        self.stop_ticking();
    }
}

fn show_elapsed(element: &Element, millis: f64) {
    if !millis.is_finite() {
        set_text(element, "--:--");
        return;
    }
    let seconds = (millis.max(0.0) / 1000.0) as u64;
    let pair = format!("{:02}:{:02}", seconds / 60 % 60, seconds % 60);
    if seconds >= 3600 {
        set_text(element, &format!("{:02}:{pair}", seconds / 3600));
    } else {
        set_text(element, &pair);
    }
}

#[wasm_bindgen]
pub fn chat_proof_activity(process: &JsValue) -> bool {
    present(process, "active")
        || !field(process, "current").is_undefined()
        || js_sys::Array::from(&field(process, "checks"))
            .iter()
            .any(|check| !field(&check, "source").is_undefined())
}

#[wasm_bindgen]
pub struct ChatProofActionsView {
    root: Element,
    html: String,
}

#[wasm_bindgen]
impl ChatProofActionsView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element) -> Self {
        Self {
            root,
            html: String::new(),
        }
    }

    pub fn draw(&mut self, html: &str) -> Result<(), JsValue> {
        if self.html != html {
            self.root.set_inner_html(html);
            render_archive_icons()?;
            self.html = html.to_owned();
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub fn chat_proof_actions(
    kind: &str,
    status: &JsValue,
    props: &JsValue,
    english: bool,
    translate: &Function,
) -> String {
    use std::fmt::Write;
    let run = field(props, "run");
    let item = field(props, "formalization");
    let result = field(&run, "result");
    let accepted = present(status, "accepted");
    let reviewed = present(status, "reviewed");
    let sample = present(props, "sample");
    let source = present(&result, "proof") || present(&field(&run, "artifact"), "source");
    let run_id = string(&run, "id");
    let t = |key| esc(&translated(translate, key, &[]));
    let source_button = |primary: bool| {
        let (class, label) = if primary {
            ("chat-result-primary", "查看验收证明")
        } else {
            ("", "候选源码")
        };
        format!(
            r#"<button type="button" class="{class}" data-research-artifact="source" {}>{}<span>{}</span>{}</button>"#,
            if source { "" } else { "disabled" },
            icon("file-code-2"),
            t(label),
            icon("arrow-up-right"),
        )
    };
    let labeled = |key, glyph, label, class| {
        format!(
            r#"<button type="button" class="{class}" data-research-artifact="{key}">{}{}</button>"#,
            icon(glyph),
            t(label)
        )
    };
    let card = |key, glyph, label: &str| {
        format!(
            r#"<button type="button" data-research-artifact="{key}">{}<span>{label}</span>{}</button>"#,
            icon(glyph),
            icon("arrow-up-right")
        )
    };
    match kind {
        "accepted" if run.is_truthy() && accepted => {
            let mut html = source_button(true);
            if !sample && present(&result, "proof") {
                let mut query = form_urlencoded::Serializer::new(String::new());
                query.append_pair("run", &run_id);
                let conversation = field(props, "conversation");
                if conversation.is_truthy() {
                    query.append_pair("chat", &string(&conversation, "id"));
                }
                if web_sys::window()
                    .and_then(|window| window.location().search().ok())
                    .is_some_and(|search| {
                        form_urlencoded::parse(search.trim_start_matches('?').as_bytes())
                            .any(|(key, _)| key == "lang")
                    })
                {
                    query.append_pair("lang", if english { "en" } else { "zh" });
                }
                write!(html,
                    r#"<a class="chat-result-primary" data-chat-paper href="paper.html?{}">{}<span>{}</span>{}</a>"#,
                    esc(&query.finish()), icon("file-pen"),
                    if english { "Paper draft" } else { "论文初稿" }, icon("arrow-up-right"),
                ).unwrap();
            }
            html
        }
        "details" => {
            let mut html = String::new();
            let candidate = run.is_truthy() && !accepted;
            if candidate {
                html.push_str(&card("roadmap", "network", &t("路线图")));
            }
            if !present(status, "originalInFailure")
                && (run.is_truthy() || present(&item, "report") || present(&item, "compiled"))
            {
                html.push_str(&card(
                    "original",
                    "languages",
                    &format!("{} / Lean", t("原题")),
                ));
            }
            if candidate {
                html.push_str(&source_button(false));
            }
            html
        }
        "reports" if run.is_truthy() && !present(status, "proofActive") => {
            let encoded = esc(&String::from(js_sys::encode_uri_component(&run_id)));
            let mut html = String::new();
            if accepted {
                html.push_str(&labeled("roadmap", "network", "路线图", "text-button"));
            }
            html.push_str(&labeled(
                "result",
                "shield-check",
                if accepted {
                    "查看验收报告"
                } else {
                    "查看原因与报告"
                },
                "button",
            ));
            if accepted {
                write!(html, r#"<a class="button" data-chat-download-kit href="/api/runs/{encoded}/verification-kit" download>{}</a>"#, t("下载本地复核包")).unwrap();
                if reviewed && present(props, "onShare") {
                    write!(
                        html,
                        r#"<button type="button" class="button" data-chat-share>{}{}</button>"#,
                        icon("share-2"),
                        t("分享研究成果")
                    )
                    .unwrap();
                }
                if !sample {
                    let query = form_urlencoded::Serializer::new(String::new())
                        .append_pair("create", "1")
                        .append_pair("fromRun", &run_id)
                        .finish();
                    write!(
                        html,
                        r#"<a class="button" data-save-library href="library.html?{}">{}</a>"#,
                        esc(&query),
                        t("保存到我的 Library")
                    )
                    .unwrap();
                }
            }
            write!(
                html,
                r#"<a class="text-button" href="/api/runs/{encoded}/download" download>{}</a>"#,
                t("下载完整研究归档")
            )
            .unwrap();
            if accepted && present(props, "onEditProblem") {
                write!(html, r#"<button type="button" class="text-button" data-chat-edit-problem>{}</button>"#, t("修改题目")).unwrap();
            }
            html
        }
        "plan"
            if present(status, "proofActive")
                && present(props, "onOpenLivePlan")
                && !present(&field(props, "planDecision"), "approval") =>
        {
            let tasks = field(&field(&field(props, "solve"), "process"), "tasks");
            if !js_sys::Array::is_array(&tasks) {
                return String::new();
            }
            let tasks = js_sys::Array::from(&tasks);
            if tasks.length() == 0 {
                return String::new();
            }
            let done = tasks
                .iter()
                .filter(|task| string(task, "tone") == "done")
                .count();
            let label = translated(
                translate,
                "已完成 {0}/{1}",
                &[&done.to_string(), &tasks.length().to_string()],
            );
            format!(
                r#"<span>{}</span><button type="button" class="text-button" data-chat-open-live-plan>{}{}{}</button>"#,
                esc(&label),
                icon("network"),
                if english {
                    "Open progress map"
                } else {
                    "打开进展地图"
                },
                icon("arrow-up-right"),
            )
        }
        _ => String::new(),
    }
}
