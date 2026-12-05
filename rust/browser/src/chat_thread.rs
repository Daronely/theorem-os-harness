use crate::{
    archive_chrome::render_archive_icons,
    archive_markup::icon,
    browser::{Listener, translated},
    markup_text::escape_html as escape,
};
use js_sys::{Array, Function, Object, Reflect};
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement};

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn array(value: &JsValue, key: &str) -> Array {
    field(value, key).dyn_into().unwrap_or_default()
}

const BYLINE: &str = r#"<div class="research-conversation-byline"><img src="assets/mark.svg" alt="" width="24" height="24"><span>TheoremOS</span></div>"#;

#[derive(PartialEq, Eq)]
enum View {
    Start,
    Preview,
    Conversation(String),
}

struct MessageRow {
    article: Element,
    content: Element,
    status: Element,
    status_markup: String,
    role: String,
}

impl MessageRow {
    fn new(document: &web_sys::Document) -> Result<Self, JsValue> {
        let article = document.create_element("article")?;
        article.set_inner_html(r#"<div class="chat-thread-slot" data-thread-body></div><div class="chat-thread-slot" data-thread-status></div>"#);
        Ok(Self {
            content: article.first_element_child().unwrap(),
            status: article.last_element_child().unwrap(),
            article,
            role: String::new(),
            status_markup: String::new(),
        })
    }

    fn update_header(
        &mut self,
        id: &str,
        role: &str,
        status: &str,
        you: &str,
    ) -> Result<(), JsValue> {
        if self.role != role {
            self.role = role.to_owned();
            self.article.set_class_name(if role == "user" {
                "chat-message chat-message-user"
            } else {
                "chat-message chat-message-assistant"
            });
            self.article
                .set_attribute("aria-label", if role == "user" { you } else { "TheoremOS" })?;
            if let Some(byline) = self
                .article
                .query_selector(".research-conversation-byline")?
            {
                byline.remove();
            }
            if role == "assistant" {
                self.article.insert_adjacent_html("afterbegin", BYLINE)?;
            }
        }
        self.article.set_attribute("data-message-id", id)?;
        self.article.set_attribute("data-message-status", status)?;
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ChatThreadView {
    root: HtmlElement,
    translate: Function,
    localize: Function,
    mount: Function,
    props: Rc<RefCell<JsValue>>,
    view: Option<View>,
    rows: HashMap<String, MessageRow>,
    body_markup: String,
    notice_markup: String,
    _click: Listener,
}

#[wasm_bindgen]
impl ChatThreadView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        translate: Function,
        localize: Function,
        mount: Function,
    ) -> Result<Self, JsValue> {
        let props = Rc::new(RefCell::new(JsValue::UNDEFINED));
        let active = Rc::downgrade(&props);
        let click = Listener::new(root.clone().into(), "click", move |event| {
            let action = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("[data-chat-thread-action]").ok().flatten());
            if let (Some(action), Some(active)) = (action, active.upgrade()) {
                let props = active.borrow().clone();
                if let Err(error) = dispatch(&props, &action) {
                    wasm_bindgen::throw_val(error);
                }
            }
        })?;
        Ok(Self {
            root,
            translate,
            localize,
            mount,
            props,
            view: None,
            rows: HashMap::new(),
            body_markup: String::new(),
            notice_markup: String::new(),
            _click: click,
        })
    }

    pub fn update(&mut self, props: &JsValue) -> Result<(), JsValue> {
        self.props.replace(props.clone());
        let conversation = field(props, "conversation");
        let run = field(props, "run");
        let item = field(props, "formalization");
        let view = if conversation.is_truthy() {
            View::Conversation(text(&conversation, "id"))
        } else if run.is_truthy() || item.is_truthy() {
            View::Preview
        } else {
            View::Start
        };
        if self.view.as_ref() != Some(&view) {
            for row in self.rows.drain().map(|(_, row)| row) {
                self.mount
                    .call2(&JsValue::UNDEFINED, &row.content, &JsValue::UNDEFINED)?;
            }
            if let Some(preview) = self.root.query_selector("[data-thread-task]")? {
                self.mount
                    .call2(&JsValue::UNDEFINED, &preview, &JsValue::UNDEFINED)?;
            }
            let class = if view == View::Start {
                "chat-start"
            } else {
                "chat-messages"
            };
            let body = if matches!(view, View::Conversation(_)) {
                ""
            } else {
                r#"<div class="chat-thread-slot"></div>"#
            };
            self.root.set_inner_html(&format!(
                r#"<div class="{class}">{body}<div class="chat-thread-slot"></div></div>"#
            ));
            self.view = Some(view);
            self.body_markup.clear();
            self.notice_markup.clear();
        }
        let outer = self.root.first_element_child().unwrap();
        let notice = outer.last_element_child().unwrap();
        match self.view.as_ref().unwrap() {
            View::Start => self.start(&outer.first_element_child().unwrap(), props),
            View::Preview => {
                self.preview(
                    &outer,
                    &outer.first_element_child().unwrap(),
                    props,
                    &item,
                    &run,
                )?;
            }
            View::Conversation(id) => {
                outer.set_attribute("data-conversation", id)?;
                self.messages(&outer, &conversation, &run, props)?;
            }
        }
        let markup = self.error_notice(props);
        replace_markup(&notice, &mut self.notice_markup, markup);
        render_archive_icons()
    }
}

fn replace_markup(element: &Element, current: &mut String, next: String) {
    if current != &next {
        element.set_inner_html(&next);
        *current = next;
    }
}

impl ChatThreadView {
    fn t(&self, key: &str) -> String {
        escape(&translated(&self.translate, key, &[]))
    }

    fn start(&mut self, body: &Element, props: &JsValue) {
        let markup = if field(props, "loading").is_truthy() {
            format!(r#"<p role="status">{}</p>"#, self.t("正在读取对话…"))
        } else if field(props, "error").is_truthy() {
            String::new()
        } else {
            format!(
                r#"<div class="chat-start-emblem" aria-hidden="true"><span class="chat-start-rule"></span><img src="assets/mark.svg" alt="" width="18" height="18"><span class="chat-start-tag mono">LEAN 4 · ATELIER</span><span class="chat-start-rule"></span></div><h1>{}</h1><p class="chat-start-flow" data-chat-start-flow>{}</p>"#,
                self.t("今天想证明什么？"),
                self.t("TheoremOS 先把命题写成 Lean 陈述并核对题意，再由 Agent 团队尝试证明，最后由 Lean 独立检查结果。研究级问题可能需要数小时，可以关闭页面，稍后回来查看。")
            )
        };
        replace_markup(body, &mut self.body_markup, markup);
    }

    fn preview(
        &self,
        outer: &Element,
        body: &Element,
        props: &JsValue,
        item: &JsValue,
        run: &JsValue,
    ) -> Result<(), JsValue> {
        if let Some(id) = field(run, "id").as_string() {
            outer.set_attribute("data-research-conversation", &id)?;
        } else {
            outer.remove_attribute("data-research-conversation")?;
        }
        if !body.has_child_nodes() {
            body.set_inner_html(&format!(
                r#"<article class="chat-message chat-message-user" aria-label="{}"><div class="chat-message-text" translate="no" hidden></div><pre class="research-conversation-lean" tabindex="0" aria-label="{}" translate="no" hidden><code></code></pre></article><article class="chat-message chat-message-assistant" aria-label="TheoremOS">{BYLINE}<div class="chat-thread-slot" data-thread-task></div></article>"#,
                self.t("你"), self.t("Lean 源码")
            ));
        }
        let original = field(item, "original")
            .as_string()
            .or_else(|| field(&field(run, "formalization"), "original").as_string());
        let statement = body.query_selector(".chat-message-text")?.unwrap();
        let source = body.query_selector("pre")?.unwrap();
        statement.toggle_attribute_with_force("hidden", original.is_none())?;
        source.toggle_attribute_with_force("hidden", original.is_some())?;
        let (node, display) = if let Some(original) = original {
            (statement, original)
        } else {
            (source.first_element_child().unwrap(), text(run, "source"))
        };
        if node.text_content().as_deref() != Some(display.as_str()) {
            node.set_text_content(Some(&display));
        }
        self.mount.call4(
            &JsValue::UNDEFINED,
            &body.query_selector("[data-thread-task]")?.unwrap(),
            &"task".into(),
            &JsValue::UNDEFINED,
            props,
        )?;
        Ok(())
    }

    fn messages(
        &mut self,
        outer: &Element,
        conversation: &JsValue,
        run: &JsValue,
        props: &JsValue,
    ) -> Result<(), JsValue> {
        let document = self.root.owner_document().unwrap();
        let inspected = field(&field(&field(run, "observation"), "inspection"), "tasks");
        let tasks: Array = inspected.dyn_into().unwrap_or_default();
        let messages = array(conversation, "messages");
        let last = messages.length().saturating_sub(1);
        let mut retained = HashMap::new();
        let mut next = outer.first_element_child();
        for (index, message) in messages.iter().enumerate() {
            let id = text(&message, "id");
            let role = text(&message, "role");
            let status = text(&message, "status");
            let kind = text(&message, "kind");
            let mut row = match self.rows.remove(&id) {
                Some(row) => row,
                None => MessageRow::new(&document)?,
            };
            row.update_header(&id, &role, &status, &self.t("你"))?;
            if next.as_ref() != Some(&row.article) {
                outer.insert_before(&row.article, next.as_ref().map(|element| element.as_ref()))?;
            }
            next = row.article.next_element_sibling();
            self.mount.call4(
                &JsValue::UNDEFINED,
                &row.content,
                &JsValue::from_str(&kind),
                &message,
                props,
            )?;
            let markup = if kind == "task" {
                String::new()
            } else {
                self.message_status(&message, &tasks, props, index == 0, index as u32 == last)?
            };
            replace_markup(&row.status, &mut row.status_markup, markup);
            retained.insert(id, row);
        }
        for row in self.rows.drain().map(|(_, row)| row) {
            self.mount
                .call2(&JsValue::UNDEFINED, &row.content, &JsValue::UNDEFINED)?;
            row.article.remove();
        }
        self.rows = retained;
        Ok(())
    }

    fn error_notice(&self, props: &JsValue) -> String {
        let error = text(props, "error");
        if error.is_empty() {
            return String::new();
        }
        let mut markup = format!(
            r#"<div id="formalize-error" class="chat-error" role="alert"><p>{}</p>"#,
            escape(&error)
        );
        if field(props, "onRetry").is_function() {
            write!(markup, r#"<button type="button" class="text-button" data-chat-thread-action="retry">{}</button>"#, self.t("重试")).unwrap();
        }
        if field(props, "onManageRecords").is_function() {
            write!(markup, r#"<button type="button" class="text-button" data-chat-thread-action="records" data-chat-error-records>{}</button>"#, self.t("管理题目记录")).unwrap();
        }
        markup.push_str("</div>");
        markup
    }

    fn message_status(
        &self,
        message: &JsValue,
        tasks: &Array,
        props: &JsValue,
        first: bool,
        last: bool,
    ) -> Result<String, JsValue> {
        let original = text(message, "text");
        let guidance = field(&field(&field(message, "guidance"), "input"), "taskRef");
        let task_ref = field(&guidance, "id").as_string();
        let mut links = String::new();
        for task in tasks.iter() {
            let theorem = text(&task, "theorem");
            let id = text(&task, "id");
            if (!theorem.is_empty() && original.contains(&theorem))
                || task_ref.as_ref() == Some(&id)
            {
                let objective = text(&task, "objective");
                let title = [&theorem, &objective, &id]
                    .into_iter()
                    .find(|value| !value.is_empty())
                    .map_or("", String::as_str);
                write!(links, r#"<button type="button" class="text-button" data-chat-thread-action="task" data-chat-task-link="{}">{}{}</button>"#, escape(&id), icon("network"), escape(title)).unwrap();
            }
        }
        let mut markup = if links.is_empty() {
            String::new()
        } else {
            format!(
                r#"<div class="chat-task-links" aria-label="{}">{links}</div>"#,
                self.t("相关引理与任务")
            )
        };
        let is_text = text(message, "kind") == "text";
        match text(message, "status").as_str() {
            "pending" if is_text => {
                let label = if original.is_empty() {
                    "正在思考…"
                } else {
                    "正在回答…"
                };
                write!(markup, r#"<p class="chat-answer-state" role="status"><span class="spinner"></span>{}</p>"#, self.t(label)).unwrap();
            }
            "interrupted" => {
                write!(
                    markup,
                    r#"<p class="chat-answer-state">{}</p>"#,
                    self.t("已停止回答")
                )
                .unwrap();
            }
            "error" if is_text => {
                let reason = text(message, "error");
                let reason = if reason.is_empty() {
                    self.t("回答未完成，请重试。")
                } else {
                    escape(
                        &self
                            .localize
                            .call1(&JsValue::UNDEFINED, &reason.into())?
                            .as_string()
                            .unwrap_or_default(),
                    )
                };
                write!(
                    markup,
                    r#"<div class="chat-error" role="alert"><p>{reason}</p>"#
                )
                .unwrap();
                if last && field(props, "onRetryAnswer").is_function() {
                    write!(markup, r#"<button class="text-button" type="button" data-chat-thread-action="answer">{}</button>"#, self.t("重新回答")).unwrap();
                }
                markup.push_str("</div>");
            }
            _ => {}
        }
        if field(message, "truncated").is_truthy() {
            write!(
                markup,
                r#"<p class="chat-answer-state">{}</p>"#,
                self.t("回答已达到长度上限，可继续追问。")
            )
            .unwrap();
        }
        if is_text
            && text(message, "role") == "user"
            && !first
            && field(props, "onGuidance").is_function()
        {
            write!(markup, r#"<button type="button" class="text-button chat-message-action" data-chat-use-guidance data-chat-thread-action="guidance">{}</button>"#, self.t("转为研究指导")).unwrap();
        }
        Ok(markup)
    }
}

fn dispatch(props: &JsValue, button: &Element) -> Result<(), JsValue> {
    let action = button
        .get_attribute("data-chat-thread-action")
        .unwrap_or_default();
    let id = button
        .closest("[data-message-id]")?
        .and_then(|row| row.get_attribute("data-message-id"));
    let find_message = || {
        let id = id.as_deref().unwrap_or_default();
        array(&field(props, "conversation"), "messages")
            .iter()
            .find(|message| text(message, "id") == id)
    };
    let (name, args) = match action.as_str() {
        "retry" => ("onRetry", Array::new()),
        "records" => ("onManageRecords", Array::new()),
        "answer" => {
            let Some(message) = find_message() else {
                return Ok(());
            };
            ("onRetryAnswer", Array::of1(&message))
        }
        "guidance" => {
            let Some(message) = find_message() else {
                return Ok(());
            };
            ("onGuidance", Array::of1(&field(&message, "text")))
        }
        "task" => {
            let target = Object::new();
            let task_id = button
                .get_attribute("data-chat-task-link")
                .unwrap_or_default();
            Reflect::set(&target, &"taskId".into(), &task_id.into())?;
            Reflect::set(&target, &"messageId".into(), &id.into())?;
            ("onArtifact", Array::of2(&"roadmap".into(), &target))
        }
        _ => return Ok(()),
    };
    if let Ok(callback) = field(props, name).dyn_into::<Function>() {
        callback.apply(&JsValue::UNDEFINED, &args)?;
    }
    Ok(())
}
