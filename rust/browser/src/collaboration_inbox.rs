use crate::{
    browser::Listener,
    markup_text::{escape_html as escape, text},
};
use js_sys::{Function, JSON, Promise, encode_uri_component};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, Event, HtmlElement, HtmlSelectElement, MouseEvent, Window,
};

const INBOX: &str = "/api/research/collaboration/inbox";
const MAIN_FILTERS: [&str; 4] = ["pending", "decision", "reply", "progress"];
const OTHER_FILTERS: [&str; 4] = ["unread", "claim", "processed", "all"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Author {
    id: String,
    display_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponseRecord {
    id: String,
    author: Author,
    recipient: Author,
    status: String,
    revision: u64,
    role: Option<String>,
    current_member_role: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    id: String,
    kind: String,
    category: String,
    project_id: String,
    project_title: String,
    title: String,
    text: Option<String>,
    created_at: String,
    href: String,
    read: bool,
    processed: bool,
    resolved: bool,
    invitation: Option<ResponseRecord>,
    handoff: Option<ResponseRecord>,
    review_reassignment: Option<bool>,
    annotation_action: Option<String>,
    issue_action: Option<String>,
}

impl Item {
    fn record(&self) -> Option<&ResponseRecord> {
        self.invitation.as_ref().or(self.handoff.as_ref())
    }

    fn matches(&self, filter: &str) -> bool {
        let processed = self.processed || self.resolved;
        match filter {
            "all" => true,
            "unread" => !self.read,
            "processed" => processed,
            "pending" => self.category != "progress" && !processed,
            "progress" => self.category == "progress",
            "decision" | "reply" => self.category == filter && !processed,
            "claim" => self.kind == "claim",
            _ => false,
        }
    }
}

#[derive(Deserialize)]
struct Inbox {
    items: Vec<Item>,
    unread: u64,
    pending: u64,
    counts: HashMap<String, u64>,
}

#[derive(PartialEq)]
struct Mutation {
    path: String,
    input: Value,
}

struct Row {
    element: Element,
    markup: String,
}

struct State {
    window: Window,
    root: Element,
    count: Element,
    english: bool,
    self_id: String,
    custom_empty: bool,
    request: Function,
    route: Function,
    prose: Function,
    stamp: Function,
    filter: String,
    data: Option<Inbox>,
    rows: HashMap<String, Row>,
    error: String,
    pending: Option<(Mutation, String)>,
    busy: bool,
    read: Option<AbortController>,
    lifetime: AbortController,
    timer: Option<i32>,
    tick: Option<Closure<dyn FnMut()>>,
}

#[wasm_bindgen]
pub struct CollaborationInboxPanel {
    state: Rc<RefCell<State>>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl CollaborationInboxPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        self_id: String,
        heading: bool,
        custom_empty: bool,
        request: Function,
        route: Function,
        prose: Function,
        stamp: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let filter = web_sys::UrlSearchParams::new_with_str(&window.location().search()?)?
            .get("inbox")
            .filter(|value| {
                MAIN_FILTERS.contains(&value.as_str()) || OTHER_FILTERS.contains(&value.as_str())
            })
            .unwrap_or_else(|| "pending".into());
        root.set_inner_html(&shell(english, heading));
        let state = Rc::new(RefCell::new(State {
            window,
            root: root.clone(),
            count: select(&root, "[data-inbox-count]")?,
            english,
            self_id,
            custom_empty,
            request,
            route,
            prose,
            stamp,
            filter,
            data: None,
            rows: HashMap::new(),
            error: String::new(),
            pending: None,
            busy: false,
            read: None,
            lifetime: AbortController::new()?,
            timer: None,
            tick: None,
        }));
        let weak = Rc::downgrade(&state);
        state.borrow_mut().tick = Some(Closure::new(move || {
            if let Some(state) = weak.upgrade() {
                report(refresh(&state));
            }
        }));
        let click_listener = {
            let state = state.clone();
            Listener::new(root.clone().into(), "click", move |event| {
                report(click(&state, &event))
            })?
        };
        let change_listener = {
            let state = state.clone();
            Listener::new(root.into(), "change", move |event| {
                if let Some(select) = event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
                    && select.has_attribute("data-inbox-other")
                    && OTHER_FILTERS.contains(&select.value().as_str())
                {
                    let mut state = state.borrow_mut();
                    state.filter = select.value();
                    report(state.render());
                }
            })?
        };
        state.borrow_mut().render()?;
        refresh(&state)?;
        Ok(Self {
            state,
            _listeners: vec![click_listener, change_listener],
        })
    }

    pub fn empty_slot(&self) -> Result<Element, JsValue> {
        select(&self.state.borrow().root, "[data-inbox-custom-empty]")
    }
}

impl Drop for CollaborationInboxPanel {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        state.cancel_read();
        state.lifetime.abort();
        for row in state.rows.values() {
            let _ = state.rich(&row.element, false);
        }
        state.root.set_text_content(None);
    }
}

fn select(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(selector))
}

fn hide(element: &Element, hidden: bool) {
    element.unchecked_ref::<HtmlElement>().set_hidden(hidden);
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

fn failure(error: JsValue, english: bool) -> String {
    error.as_string().unwrap_or_else(|| {
        text(
            english,
            "请求失败，请重试。",
            "Request failed. Please retry.",
        )
        .into()
    })
}

fn decode(data: &JsValue) -> Result<Inbox, JsValue> {
    serde_json::from_str(&String::from(JSON::stringify(data)?)).map_err(|_| JsValue::UNDEFINED)
}

impl State {
    fn cancel_read(&mut self) {
        if let Some(controller) = self.read.take() {
            controller.abort();
        }
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&mut self) -> Result<(), JsValue> {
        if let Some(tick) = &self.tick {
            self.timer = Some(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        tick.as_ref().unchecked_ref(),
                        15_000,
                    )?,
            );
        }
        Ok(())
    }

    fn rich(&self, element: &Element, mount: bool) -> Result<(), JsValue> {
        let slots = element.query_selector_all("[data-inbox-prose]")?;
        for index in 0..slots.length() {
            if let Some(slot) = slots.get(index) {
                let value = if mount {
                    let content = slot.text_content().unwrap_or_default();
                    slot.set_text_content(None);
                    content.into()
                } else {
                    JsValue::UNDEFINED
                };
                self.prose.call2(&JsValue::UNDEFINED, &slot, &value)?;
            }
        }
        Ok(())
    }
}

async fn request(
    callback: Function,
    path: String,
    signal: web_sys::AbortSignal,
    body: JsValue,
) -> Result<JsValue, JsValue> {
    let promise = callback.call3(&JsValue::UNDEFINED, &path.into(), &signal, &body)?;
    JsFuture::from(promise.dyn_into::<Promise>()?).await
}

fn refresh(state: &Rc<RefCell<State>>) -> Result<(), JsValue> {
    let (callback, signal) = {
        let mut state = state.borrow_mut();
        if state.busy {
            return Ok(());
        }
        state.cancel_read();
        let controller = AbortController::new()?;
        let signal = controller.signal();
        state.read = Some(controller);
        (state.request.clone(), signal)
    };
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = request(callback, INBOX.into(), signal.clone(), JsValue::UNDEFINED)
            .await
            .and_then(|value| decode(&value));
        if signal.aborted() {
            return;
        }
        if let Some(state) = weak.upgrade() {
            let mut state = state.borrow_mut();
            state.read = None;
            match result {
                Ok(data) => {
                    state.data = Some(data);
                    state.error.clear();
                }
                Err(error) => state.error = failure(error, state.english),
            }
            report(state.render().and_then(|_| state.schedule()));
        }
    });
    Ok(())
}

fn click(state: &Rc<RefCell<State>>, event: &Event) -> Result<(), JsValue> {
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    if let Some(filter) = target
        .closest("[data-inbox-filter]")?
        .and_then(|node| node.get_attribute("data-inbox-filter"))
    {
        let mut state = state.borrow_mut();
        state.filter = filter;
        return state.render();
    }
    if target.closest("[data-inbox-retry]")?.is_some() {
        return refresh(state);
    }
    let Some(action) = target.closest("[data-inbox-action]")? else {
        return Ok(());
    };
    let operation = action
        .get_attribute("data-inbox-action")
        .unwrap_or_default();
    let goto = if operation == "open" {
        if !event.dyn_ref::<MouseEvent>().is_some_and(|mouse| {
            mouse.button() == 0
                && !mouse.ctrl_key()
                && !mouse.meta_key()
                && !mouse.shift_key()
                && !mouse.alt_key()
        }) {
            return Ok(());
        }
        event.prevent_default();
        action.get_attribute("href")
    } else {
        None
    };
    let mutation = if operation == "read-all" {
        Mutation {
            path: format!("{INBOX}/read-all"),
            input: json!({}),
        }
    } else {
        let id = action
            .closest("[data-inbox-item]")?
            .and_then(|node| node.get_attribute("data-inbox-item"));
        let state = state.borrow();
        let Some(item) = state
            .data
            .as_ref()
            .and_then(|data| data.items.iter().find(|item| Some(&item.id) == id.as_ref()))
        else {
            return Ok(());
        };
        match operation.as_str() {
            "accept" | "decline" | "cancel" => {
                let Some(record) = item.record() else {
                    return Ok(());
                };
                let segment = if item.handoff.is_some() {
                    "handoffs"
                } else {
                    "invitations"
                };
                Mutation {
                    path: format!(
                        "/api/research/theorems/{}/{segment}/{}/respond",
                        enc(&item.project_id),
                        enc(&record.id)
                    ),
                    input: json!({ "action": operation, "expectedRevision": record.revision }),
                }
            }
            _ => Mutation {
                path: format!("{INBOX}/{}", enc(&item.id)),
                input: json!({ "action": if goto.is_some() { "read" } else { &operation } }),
            },
        }
    };
    write(state, mutation, goto)
}

fn write(
    state: &Rc<RefCell<State>>,
    mutation: Mutation,
    goto: Option<String>,
) -> Result<(), JsValue> {
    let (callback, signal, path, body) = {
        let mut state = state.borrow_mut();
        if state.busy {
            return Ok(());
        }
        if state
            .pending
            .as_ref()
            .is_none_or(|(pending, _)| pending != &mutation)
        {
            state.pending = Some((mutation, state.window.crypto()?.random_uuid()));
        }
        let (pending, id) = state.pending.as_ref().unwrap();
        let path = pending.path.clone();
        let mut body = pending.input.clone();
        body["requestId"] = id.as_str().into();
        state.cancel_read();
        state.busy = true;
        state.error.clear();
        state.render()?;
        (
            state.request.clone(),
            state.lifetime.signal(),
            path,
            body.to_string().into(),
        )
    };
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = request(callback, path, signal.clone(), body).await;
        if signal.aborted() {
            return;
        }
        let Some(state) = weak.upgrade() else {
            return;
        };
        let mut current = state.borrow_mut();
        current.busy = false;
        match result {
            Ok(result) => {
                current.pending = None;
                if let Ok(data) = decode(&result) {
                    current.data = Some(data);
                }
                report(current.render());
                if let Some(href) = goto {
                    report(current.window.location().assign(&href));
                } else {
                    drop(current);
                    report(refresh(&state));
                }
            }
            Err(error) => {
                current.error = failure(error, current.english);
                report(current.render().and_then(|_| current.schedule()));
            }
        }
    });
    Ok(())
}

fn enc(value: &str) -> String {
    String::from(encode_uri_component(value))
}

impl State {
    fn render(&mut self) -> Result<(), JsValue> {
        let empty = self.data.as_ref().is_some_and(|data| data.items.is_empty());
        let custom_empty = empty && self.custom_empty && self.error.is_empty();
        hide(
            &select(&self.root, "[data-inbox-custom-empty]")?,
            !custom_empty,
        );
        hide(&select(&self.root, ".collaboration-filter")?, custom_empty);
        hide(
            &select(&self.root, "[data-inbox-loading]")?,
            self.data.is_some() || !self.error.is_empty(),
        );
        let error = select(&self.root, "[data-inbox-error]")?;
        error.set_text_content(Some(&self.error));
        hide(&error, self.error.is_empty());
        hide(
            &select(&self.root, "[data-inbox-retry]")?,
            self.error.is_empty(),
        );

        if let Some(data) = self.data.as_ref().filter(|_| !custom_empty) {
            let count = &self.count;
            if count.parent_element().is_none() {
                select(&self.root, "header")?.append_child(count)?;
            }
            let read_all = select(count, "[data-inbox-read-all]")?;
            let summary = if self.english {
                format!("{} pending · {} unread", data.pending, data.unread)
            } else {
                format!("{} 项待处理 · {} 条未读", data.pending, data.unread)
            };
            select(count, "[data-inbox-count-text]")?.set_text_content(Some(&summary));
            hide(&read_all, data.unread == 0);
        } else {
            self.count.remove();
        }
        for filter in MAIN_FILTERS {
            let button = select(&self.root, &format!("[data-inbox-filter={filter}]"))?;
            button.set_attribute(
                "aria-pressed",
                if filter == self.filter {
                    "true"
                } else {
                    "false"
                },
            )?;
            let label = filter_label(self.english, filter);
            let value = match self.data.as_ref().and_then(|data| data.counts.get(filter)) {
                Some(count) if filter != "pending" => format!("{label} · {count}"),
                _ => label.to_owned(),
            };
            if button.text_content().as_deref() != Some(value.as_str()) {
                button.set_text_content(Some(&value));
            }
        }
        let other = select(&self.root, "[data-inbox-other]")?.dyn_into::<HtmlSelectElement>()?;
        let value = if OTHER_FILTERS.contains(&self.filter.as_str()) {
            &self.filter
        } else {
            ""
        };
        if other.value() != value {
            other.set_value(value);
        }

        let items = self
            .data
            .as_ref()
            .into_iter()
            .flat_map(|data| &data.items)
            .filter(|item| item.matches(&self.filter));
        let list = select(&self.root, "[data-inbox-rows]")?;
        let document = list.owner_document().ok_or("Missing inbox document")?;
        let mut previous = std::mem::take(&mut self.rows);
        let mut position = list.first_element_child();
        for item in items {
            let markup = self.markup(item)?;
            let element = match previous.remove(&item.id) {
                Some(row) if row.markup == markup => row.element,
                old => {
                    let template = document.create_element("div")?;
                    template.set_inner_html(&markup);
                    let element = template
                        .first_element_child()
                        .ok_or("Missing inbox message")?;
                    if let Some(old) = old {
                        self.rich(&old.element, false)?;
                        old.element.replace_with_with_node_1(&element)?;
                        if position.as_ref() == Some(&old.element) {
                            position = Some(element.clone());
                        }
                    }
                    self.rich(&element, true)?;
                    element
                }
            };
            if position.as_ref() != Some(&element) {
                list.insert_before(&element, position.as_deref())?;
            }
            position = element.next_element_sibling();
            self.rows.insert(item.id.clone(), Row { element, markup });
        }
        for row in previous.into_values() {
            self.rich(&row.element, false)?;
            row.element.remove();
        }
        let buttons = self.root.query_selector_all("button[data-inbox-action]")?;
        for index in 0..buttons.length() {
            if let Some(button) = buttons.get(index) {
                button
                    .unchecked_into::<web_sys::HtmlButtonElement>()
                    .set_disabled(self.busy);
            }
        }
        hide(
            &select(&self.root, "[data-inbox-empty]")?,
            self.data.is_none() || !self.rows.is_empty() || custom_empty,
        );
        Ok(())
    }

    fn markup(&self, item: &Item) -> Result<String, JsValue> {
        let t = |zh, en| text(self.english, zh, en);
        let at = self
            .stamp
            .call1(&JsValue::UNDEFINED, &item.created_at.as_str().into())?
            .as_string()
            .unwrap_or_default();
        let mut html = format!(
            r#"<article class="collaboration-inbox-item" data-inbox-item="{}"><div class="collaboration-meta"><span>{}</span><span>{}</span><time datetime="{}">{}</time>"#,
            escape(&item.id),
            escape(kind_label(self.english, &item.kind)),
            escape(&item.project_title),
            escape(&item.created_at),
            escape(&at),
        );
        if let Some(annotation) = item.annotation_action.as_deref() {
            let label = match annotation {
                "resolve" => t("已解决批注", "Comment resolved"),
                "reopen" => t("重新打开批注", "Comment reopened"),
                "reply" => t("有新回应", "New reply"),
                _ => t("有新批注", "New comment"),
            };
            let _ = write!(html, "<span>{label}</span>");
        }
        if let Some(issue) = item.issue_action.as_deref() {
            let label = if issue == "resolve" {
                t("议题已有决议", "Issue resolved")
            } else {
                t("议题重新讨论", "Issue reopened")
            };
            let _ = write!(html, "<span>{label}</span>");
        }
        if !item.read {
            let _ = write!(html, "<strong>{}</strong>", t("未读", "Unread"));
        }
        if item.processed || item.resolved {
            let _ = write!(html, "<span>{}</span>", t("已处理", "Processed"));
        }
        let _ = write!(
            html,
            r#"</div><div class="collaboration-inbox-copy"><div data-inbox-prose>{}</div>"#,
            escape(&item.title),
        );
        if item.review_reassignment == Some(true) {
            let _ = write!(
                html,
                "<p>{}</p>",
                t(
                    "原评审人已无权限，请重新指定评审人。",
                    "The previous reviewer no longer has permission. Assign a new reviewer."
                ),
            );
        }
        if let Some(description) = item
            .text
            .as_deref()
            .filter(|description| !description.is_empty())
        {
            let description = if item.kind == "claim" {
                match description {
                    "claimed" => t("已认领", "Claimed"),
                    "submitted" => t("已提交候选", "Candidate submitted"),
                    _ => t("已释放", "Released"),
                }
            } else {
                description
            };
            let _ = write!(html, "<div data-inbox-prose>{}</div>", escape(description));
        }
        html.push_str("</div>");
        if let Some(record) = item.record() {
            let status = match record.status.as_str() {
                "pending" => t("等待回应", "Awaiting a response"),
                "joined" => t("已通过其他方式加入", "Joined another way"),
                "accepted" => t("已接受", "Accepted"),
                "declined" => t("已拒绝", "Declined"),
                _ => t("已撤回", "Cancelled"),
            };
            let _ = write!(
                html,
                "<p>{} → {} · {status}",
                escape(&record.author.display_name),
                escape(&record.recipient.display_name)
            );
            if let Some(role) = record.role.as_deref() {
                let label = if record.status == "joined" {
                    t("原邀请角色：", "Original role: ")
                } else {
                    ""
                };
                let _ = write!(html, " · {label}{}", role_label(self.english, role));
            }
            html.push_str("</p>");
            if item.invitation.is_some() && record.status == "joined" {
                html.push_str("<p data-invitation-already-joined>");
                if let Some(role) = record.current_member_role.as_deref() {
                    let _ = write!(
                        html,
                        "{}<strong>{}</strong>{}",
                        t("当前角色：", "Current role: "),
                        role_label(self.english, role),
                        t("。", ". ")
                    );
                    if record.role.as_deref() != Some(role) {
                        html.push_str(t("如需调整角色，请联系发起者在成员列表中确认。", "Contact the project owner to confirm a role change in the member list."));
                    }
                } else {
                    html.push_str(t("这份邀请在加入项目后已关闭。当前访问权限请联系发起者确认。", "This invitation was closed after joining. Contact the project owner to confirm current access."));
                }
                html.push_str("</p>");
            }
        }
        html.push_str(r#"<div class="research-actions">"#);
        if !item.href.is_empty() {
            let href = self
                .route
                .call2(
                    &JsValue::UNDEFINED,
                    &item.href.as_str().into(),
                    &self.filter.as_str().into(),
                )?
                .as_string()
                .unwrap_or_default();
            let _ = write!(
                html,
                r#"<a class="button" data-inbox-action="open" href="{}">{}</a>"#,
                escape(&href),
                t("打开并继续", "Open and continue")
            );
        }
        if let Some(record) = item.record().filter(|record| record.status == "pending") {
            if record.recipient.id == self.self_id {
                let accept = if item.handoff.is_some() {
                    t("确认接手", "Accept handoff")
                } else {
                    t("接受", "Accept")
                };
                button(&mut html, "accept", "button", accept);
                button(&mut html, "decline", "text-button", t("拒绝", "Decline"));
            } else if record.author.id == self.self_id {
                button(
                    &mut html,
                    "cancel",
                    "text-button",
                    t("撤回请求", "Cancel request"),
                );
            }
        }
        let (operation, label) = if item.read {
            ("unread", t("标为未读", "Mark unread"))
        } else {
            ("read", t("标为已读", "Mark read"))
        };
        button(&mut html, operation, "text-button", label);
        if !item.resolved && item.category != "progress" {
            let (operation, label) = if item.processed {
                ("reopen", t("重新放回待办", "Reopen item"))
            } else {
                ("done", t("从我的待办收起", "Dismiss from my inbox"))
            };
            button(&mut html, operation, "text-button", label);
        }
        html.push_str("</div></article>");
        Ok(html)
    }
}

fn role_label(english: bool, role: &str) -> &'static str {
    if role == "reader" {
        text(english, "只读成员", "Reader")
    } else {
        text(english, "协作者", "Collaborator")
    }
}

fn kind_label<'a>(english: bool, kind: &'a str) -> &'a str {
    let t = |zh, en| text(english, zh, en);
    match kind {
        "invitation" => t("协作邀请", "Invitation"),
        "application" => t("加入申请", "Join request"),
        "handoff" => t("任务交接", "Handoff"),
        "claim" => t("我的认领", "My claim"),
        "review" => t("待我评审", "Needs my review"),
        "needs-info" => t("待我补充", "Needs my input"),
        "reply" => t("议题回复", "Issue reply"),
        "annotation" => t("片段批注", "Passage comment"),
        "update" => t("研究更新", "Research update"),
        _ => kind,
    }
}

fn filter_label(english: bool, filter: &str) -> &'static str {
    let t = |zh, en| text(english, zh, en);
    match filter {
        "pending" => t("待我处理", "Needs me"),
        "decision" => t("待决定", "Decisions"),
        "reply" => t("待回复", "Replies"),
        "progress" => t("研究进展", "Progress"),
        "unread" => t("未读", "Unread"),
        "claim" => t("我的认领", "My claims"),
        "processed" => t("已收起或完成", "Dismissed or completed"),
        _ => t("全部", "All"),
    }
}

fn button(markup: &mut String, operation: &str, class: &str, label: &str) {
    let _ = write!(
        markup,
        r#"<button type="button" class="{class}" data-inbox-action="{operation}">{label}</button>"#
    );
}

fn shell(english: bool, heading: bool) -> String {
    let t = |zh, en| text(english, zh, en);
    let mut html = String::from("<header>");
    if heading {
        let _ = write!(
            html,
            "<div><h2>{}</h2><p>{}</p></div>",
            t("个人处理中心", "Personal inbox"),
            t(
                "需要你决定或回应的事项，与研究进展分开查看。",
                "Find decisions and replies here, with research progress in its own view."
            ),
        );
    }
    let _ = write!(
        html,
        r#"<span data-inbox-count><span data-inbox-count-text></span><button type="button" class="text-button" data-inbox-read-all data-inbox-action="read-all">{}</button></span></header><div class="collaboration-filter" role="group" aria-label="{}">"#,
        t("全部标已读", "Mark all as read"),
        t("筛选消息", "Filter messages"),
    );
    for filter in MAIN_FILTERS {
        let _ = write!(
            html,
            r#"<button type="button" class="button" data-inbox-filter="{filter}">{}</button>"#,
            filter_label(english, filter)
        );
    }
    let _ = write!(
        html,
        r#"<label class="collaboration-more-filter"><span class="sr-only">{}</span><select data-inbox-other aria-label="{}"><option value="">{}</option>"#,
        t("其他范围", "Other views"),
        t("其他消息范围", "Other message views"),
        t("更多筛选", "More filters"),
    );
    for filter in OTHER_FILTERS {
        let _ = write!(
            html,
            r#"<option value="{filter}">{}</option>"#,
            filter_label(english, filter)
        );
    }
    let _ = write!(
        html,
        r#"</select></label></div><p class="research-error" role="alert" data-inbox-error hidden></p><button type="button" class="text-button" data-inbox-retry hidden>{}</button><p role="status" data-inbox-loading>{}</p><div data-inbox-rows></div><div data-inbox-custom-empty hidden></div><p class="research-empty" data-inbox-empty hidden>{}</p>"#,
        t("重新读取", "Try again"),
        t("正在读取协作事项…", "Loading collaboration items…"),
        t(
            "当前范围内没有协作事项。",
            "No collaboration items in this view."
        ),
    );
    html
}
