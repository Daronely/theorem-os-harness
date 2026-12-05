use crate::{
    archive_chrome::render_archive_icons,
    browser::Listener,
    browser_prose::Prose,
    research_mutation::ResearchMutation,
    research_run_notifications::ResearchRunNotifications,
    research_transport::ResearchTransport,
    workbench_messages::english,
    workbench_presentation::{Locale, localize_document},
};
use js_sys::{Error, Function, JSON, Object, Reflect, encode_uri_component};
use serde::Deserialize;
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Document, Element, Event, HtmlDetailsElement, HtmlElement, HtmlInputElement,
    KeyboardEvent, Node, RequestInit, UrlSearchParams, Window,
};

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Preview {
    available: bool,
    status: String,
    can_accept: bool,
    member: bool,
    revision: Option<u64>,
    project: Option<Project>,
    author: Option<Author>,
    role: Option<String>,
    note: Option<String>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Project {
    id: String,
    title: String,
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Author {
    display_name: String,
}

struct Session {
    owner: String,
    authenticated: bool,
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    preview: Option<Preview>,
    confirmed: bool,
    load_error: String,
    action_error: String,
    saved: bool,
    retry_at: f64,
}

struct Page {
    window: Window,
    document: Document,
    root: HtmlElement,
    english: bool,
    endpoint: Option<String>,
    login: String,
    transport: ResearchTransport,
    mutation: RefCell<ResearchMutation>,
    prose: Rc<Prose>,
    notifications: RefCell<Option<ResearchRunNotifications>>,
    changed: OnceCell<Closure<dyn Fn()>>,
    controller: AbortController,
    state: RefCell<State>,
    reading: Cell<bool>,
    writing: Cell<bool>,
    verify_again: Cell<bool>,
    generation: Cell<u64>,
}

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn element(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| Error::new(&format!("Missing invitation element {selector}")).into())
}

fn int_field(value: &JsValue, name: &str) -> Option<u16> {
    field(value, name).as_f64().map(|value| value as u16)
}

fn changed(cause: &JsValue) -> bool {
    field(cause, "name") == "ResearchSessionChangedError"
}

fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

impl Page {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn label(&self, selector: &str, value: &str) -> Result<(), JsValue> {
        element(&self.root, selector)?.set_text_content(Some(value));
        Ok(())
    }

    fn cause(&self, error: &JsValue) -> String {
        if field(error, "name") == "AbortError" {
            self.text(
                "登录状态已更新，请重试。当前输入已保留。",
                "Your sign-in was renewed. Please retry. Your input is preserved.",
            )
            .to_owned()
        } else {
            field(error, "message").as_string().unwrap_or_else(|| {
                self.text("请求失败，请重试。", "Request failed. Please retry.")
                    .to_owned()
            })
        }
    }

    fn title(&self) -> &str {
        self.text("研究邀请 · TheoremOS", "Research invitation · TheoremOS")
    }

    fn clear_notifications(&self) {
        self.notifications.take();
    }

    fn draw_session_notice(&self, error: Option<&str>) {
        self.root.set_class_name("research-loading");
        self.root
            .set_attribute("aria-busy", if error.is_some() { "false" } else { "true" })
            .ok();
        if let Some(error) = error {
            self.root.set_inner_html(
                r#"<div class="research-session-notice"><p class="research-error" role="alert"></p><div class="research-actions"><button class="button" type="button" data-invite-reconnect></button><a class="button" data-invite-sign-in></a></div></div>"#,
            );
            let _ = self.label(".research-error", error);
            let _ = self.label(
                "[data-invite-reconnect]",
                self.text("重新连接", "Reconnect"),
            );
            let _ = self.label("[data-invite-sign-in]", self.text("登录", "Sign in"));
            if let Ok(link) = element(&self.root, "[data-invite-sign-in]") {
                let _ = link.set_attribute("href", &self.login);
            }
        } else {
            self.root.set_inner_html(
                r#"<div class="research-session-notice"><p role="status"></p></div>"#,
            );
            let _ = self.label(
                "[role=status]",
                self.text("正在读取研究空间…", "Loading the research space…"),
            );
        }
    }

    fn mount_panel(&self) -> Result<(), JsValue> {
        self.root.set_class_name("research-shell");
        self.root.set_attribute("aria-busy", "false")?;
        self.root.set_inner_html(
            r#"<div class="research-invite-page" data-research-invite>
            <header class="research-heading"><div><p class="research-eyebrow">TheoremOS</p><h1></h1></div></header>
            <section class="research-panel"><div class="research-section-head"><div><h2></h2></div></div>
            <p data-invite-loading role="status" hidden></p><p data-invite-error class="research-error" role="alert" hidden></p>
            <button class="button" type="button" data-invite-reload hidden></button><div data-invite-preview></div>
            </section></div>"#,
        );
        self.label(
            "h1",
            self.text("共同研究的邀请", "An invitation to research together"),
        )?;
        self.label(
            "h2",
            if self.endpoint.is_some() {
                self.text("项目邀请", "Project invitation")
            } else {
                self.text("邀请地址不完整", "The invitation address is incomplete")
            },
        )?;
        self.label(
            "[data-invite-loading]",
            self.text("正在读取邀请…", "Loading the invitation…"),
        )?;
        self.label(
            "[data-invite-reload]",
            self.text("重新读取邀请", "Reload invitation"),
        )?;
        if self.endpoint.is_none() {
            let preview = element(&self.root, "[data-invite-preview]")?;
            preview.set_inner_html("<p></p>");
            self.label(
                "[data-invite-preview] p",
                self.text(
                    "请向邀请人获取完整链接。",
                    "Ask the inviter for the complete link.",
                ),
            )?;
        }
        Ok(())
    }

    fn notices(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let loading = element(&self.root, "[data-invite-loading]")?;
        loading.unchecked_ref::<HtmlElement>().set_hidden(
            self.endpoint.is_none()
                || state.preview.is_some()
                || !state.load_error.is_empty()
                || !self.reading.get(),
        );
        let error = element(&self.root, "[data-invite-error]")?;
        error.set_text_content(Some(&state.load_error));
        error
            .unchecked_ref::<HtmlElement>()
            .set_hidden(state.load_error.is_empty());
        element(&self.root, "[data-invite-reload]")?
            .unchecked_ref::<HtmlElement>()
            .set_hidden(state.load_error.is_empty());
        Ok(())
    }

    fn draw_preview(&self) -> Result<(), JsValue> {
        let (preview, authenticated) = {
            let state = self.state.borrow();
            (
                state.preview.clone(),
                state
                    .session
                    .as_ref()
                    .is_some_and(|session| session.authenticated),
            )
        };
        let root = element(&self.root, "[data-invite-preview]")?;
        if self.endpoint.is_none() {
            return Ok(());
        }
        root.set_text_content(None);
        let Some(preview) = preview else {
            return Ok(());
        };
        if !preview.available {
            root.set_inner_html("<p data-invitation-unavailable></p>");
            return self.label(
                "[data-invitation-unavailable]",
                if preview.status == "revoked" {
                    self.text(
                        "邀请人已撤销这个链接。请联系对方获取新的邀请。",
                        "The inviter revoked this link. Contact them for a new invitation.",
                    )
                } else {
                    self.text(
                        "这个单人链接已经被接受。请联系邀请人获取自己的邀请。",
                        "This single-person link has already been accepted. Ask the inviter for your own invitation.",
                    )
                },
            );
        }
        root.set_inner_html(
            r#"<h3 data-invite-title hidden></h3><p data-invite-author></p><p><span data-invite-role-label></span><strong data-invite-role></strong></p><div data-invite-note hidden></div><div data-invite-actions></div>"#,
        );
        if let Some(project) = &preview.project {
            let title = element(&root, "[data-invite-title]")?;
            title.unchecked_ref::<HtmlElement>().set_hidden(false);
            self.prose.render_route(&title, &project.title, false)?;
        }
        let inviter = self.text("邀请人：", "Invited by: ");
        let author = preview
            .author
            .as_ref()
            .map_or("", |author| author.display_name.as_str());
        self.label("[data-invite-author]", &format!("{inviter}{author}"))?;
        self.label(
            "[data-invite-role-label]",
            self.text("加入角色：", "Your role: "),
        )?;
        let reader = preview.role.as_deref() == Some("reader");
        self.label(
            "[data-invite-role]",
            if reader {
                self.text("只读成员", "Reader")
            } else {
                self.text("协作者", "Collaborator")
            },
        )?;
        if let Some(note) = preview.note.as_deref().filter(|note| !note.is_empty()) {
            let target = element(&root, "[data-invite-note]")?;
            target.unchecked_ref::<HtmlElement>().set_hidden(false);
            self.prose.render_route(&target, note, true)?;
        }
        let actions = element(&root, "[data-invite-actions]")?;
        if preview.member {
            actions.set_class_name("research-actions");
            actions.set_inner_html(
                r#"<p role="status" data-invitation-member></p><a class="button button-primary" data-open-invited-project></a>"#,
            );
            self.label(
                "[data-invitation-member]",
                self.text(
                    "你已是这个项目的成员。",
                    "You are a member of this project.",
                ),
            )?;
            if let Some(project) = preview.project {
                element(&actions, "[data-open-invited-project]")?.set_attribute(
                    "href",
                    &format!(
                        "theorems.html?id={}",
                        String::from(encode_uri_component(&project.id))
                    ),
                )?;
                self.label(
                    "[data-open-invited-project]",
                    self.text("打开共同研究", "Open the project"),
                )?;
            }
            return Ok(());
        }
        actions
            .set_inner_html(r#"<p data-invite-permissions></p><div data-invite-response></div>"#);
        self.label(
            "[data-invite-permissions]",
            if reader {
                self.text(
                    "可阅读项目内容和已向成员共享的研究；运行操作仍按单独授权开放。",
                    "Read the project and research shared with its members. Runtime actions still require their separate permissions.",
                )
            } else {
                self.text(
                    "可编辑项目并参与讨论；运行操作仍按单独授权开放。",
                    "Edit the project and join its discussions. Runtime actions still require their separate permissions.",
                )
            },
        )?;
        let response = element(&actions, "[data-invite-response]")?;
        if !authenticated {
            response
                .set_inner_html(r#"<a class="button button-primary" data-invitation-login></a>"#);
            element(&response, "[data-invitation-login]")?.set_attribute("href", &self.login)?;
            self.label(
                "[data-invitation-login]",
                self.text(
                    "登录 / 注册后核对并接受",
                    "Sign in or register to review and accept",
                ),
            )?;
        } else if preview.can_accept {
            response.set_inner_html(
                r#"<form data-invite-accept-form><label class="research-check"><input type="checkbox" data-confirm-invitation-accept><span></span></label>
                <button class="button button-primary" type="submit" data-accept-invitation-link disabled></button>
                <p class="research-error" role="alert" data-invite-action-error hidden></p>
                <p class="research-status" role="status" data-invite-saved hidden></p>
                <button class="text-button" type="button" data-invite-recheck hidden></button></form>"#,
            );
            self.label(
                "[data-invite-accept-form] label span",
                self.text(
                    "我已核对项目、邀请人和角色，愿意加入。",
                    "I reviewed the project, inviter and role, and want to join.",
                ),
            )?;
            self.label(
                "[data-accept-invitation-link]",
                self.text("接受邀请并加入", "Accept and join"),
            )?;
            self.label("[data-invite-saved]", self.text("已保存。", "Saved."))?;
            self.label(
                "[data-invite-recheck]",
                self.text("重新核对邀请状态", "Check invitation status again"),
            )?;
            self.controls()?;
        }
        Ok(())
    }

    fn controls(&self) -> Result<(), JsValue> {
        let Some(form) = self.root.query_selector("[data-invite-accept-form]")? else {
            return Ok(());
        };
        let state = self.state.borrow();
        element(&form, "[data-confirm-invitation-accept]")?
            .unchecked_ref::<HtmlInputElement>()
            .set_checked(state.confirmed);
        element(&form, "[data-accept-invitation-link]")?
            .unchecked_ref::<web_sys::HtmlButtonElement>()
            .set_disabled(
                !state.confirmed || self.reading.get() || self.writing.get() || state.saved,
            );
        let error = element(&form, "[data-invite-action-error]")?;
        error.set_text_content(Some(&state.action_error));
        for (entry, hidden) in [
            (error, state.action_error.is_empty()),
            (
                element(&form, "[data-invite-recheck]")?,
                state.action_error.is_empty(),
            ),
            (element(&form, "[data-invite-saved]")?, !state.saved),
        ] {
            entry.unchecked_ref::<HtmlElement>().set_hidden(hidden);
        }
        Ok(())
    }

    fn invalidate(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.transport.clear();
        self.mutation.borrow_mut().reset();
        self.state.replace(State::default());
        self.clear_notifications();
        self.draw_session_notice(None);
    }

    async fn read_session(&self) -> Result<(), JsValue> {
        let signal = self.controller.signal();
        let generation = self.generation.get();
        for attempt in 0..2 {
            let web = self.transport.read_web(Some(signal.clone())).await?;
            let owner = self.transport.owner(&web)?;
            if generation != self.generation.get() || signal.aborted() {
                return Ok(());
            }
            if self
                .state
                .borrow()
                .session
                .as_ref()
                .is_some_and(|session| session.owner == owner)
            {
                self.bind(&web)?;
                return Ok(());
            }
            // Remove the old owner's preview while verifying the new owner.
            self.state.replace(State::default());
            self.transport.clear();
            self.mutation.borrow_mut().reset();
            self.clear_notifications();
            self.draw_session_notice(None);
            let research = match self
                .transport
                .read_research(web.clone(), Some(signal.clone()))
                .await
            {
                Err(cause) if attempt == 0 && changed(&cause) => continue,
                other => other?,
            };
            if generation != self.generation.get() || signal.aborted() {
                return Ok(());
            }
            self.bind(&web)?;
            let authenticated = field(&research, "authenticated") == JsValue::TRUE;
            self.state.borrow_mut().session = Some(Session {
                owner: owner.clone(),
                authenticated,
            });
            self.mount_panel()?;
            if authenticated {
                let notifications = ResearchRunNotifications::mount(
                    &self.transport,
                    owner,
                    self.title().to_owned(),
                    self.english,
                )?;
                self.notifications.replace(Some(notifications));
            }
            break;
        }
        Ok(())
    }

    fn bind(&self, web: &JsValue) -> Result<(), JsValue> {
        self.transport.bind(
            web,
            self.changed
                .get()
                .expect("invitation change handler")
                .as_ref()
                .unchecked_ref::<Function>()
                .clone(),
        )
    }

    fn update_preview(
        &self,
        preview: Option<Preview>,
        error: Option<&JsValue>,
    ) -> Result<(), JsValue> {
        let redraw = {
            let mut state = self.state.borrow_mut();
            let same_decision =
                state
                    .preview
                    .as_ref()
                    .zip(preview.as_ref())
                    .is_some_and(|(old, new)| {
                        old.revision == new.revision
                            && old.status == new.status
                            && old.can_accept == new.can_accept
                    });
            if !same_decision {
                state.confirmed = false;
                state.saved = false;
            }
            let redraw = state.preview != preview;
            state.preview = preview;
            state.load_error = error.map_or_else(String::new, |cause| self.cause(cause));
            state.retry_at = error
                .and_then(|cause| field(cause, "retryAt").as_f64())
                .unwrap_or_default();
            redraw
        };
        if redraw {
            self.draw_preview()?;
        }
        self.notices()
    }

    async fn read_preview(&self, endpoint: &str) -> Result<(), JsValue> {
        let generation = self.generation.get();
        let options = RequestInit::new();
        options.set_signal(Some(&self.controller.signal()));
        let result = self
            .transport
            .request(endpoint.to_owned(), options.unchecked_into())
            .await;
        if generation != self.generation.get() || self.controller.signal().aborted() {
            return Ok(());
        }
        match result {
            Ok(data) => match parse_preview(&data) {
                Ok(preview) => self.update_preview(Some(preview), None),
                Err(cause) => self.update_preview(None, Some(&cause)),
            },
            Err(cause) => {
                let preview = if matches!(int_field(&cause, "status"), Some(401 | 403 | 404)) {
                    None
                } else {
                    self.state.borrow().preview.clone()
                };
                self.update_preview(preview, Some(&cause))
            }
        }
    }

    fn verify(self: &Rc<Self>) {
        self.refresh(true);
    }

    fn refresh(self: &Rc<Self>, verify_session: bool) {
        if self.controller.signal().aborted() {
            return;
        }
        if self.reading.get() || self.writing.get() {
            if verify_session {
                self.verify_again.set(true);
            }
            return;
        }
        let needs_session = verify_session || !self.transport.is_bound();
        if !needs_session && self.endpoint.is_none() {
            return;
        }
        self.reading.set(true);
        let _ = self.controls();
        let page = self.clone();
        spawn_local(async move {
            let generation = page.generation.get();
            if needs_session && let Err(cause) = page.read_session().await {
                if generation == page.generation.get() && !page.controller.signal().aborted() {
                    page.invalidate();
                    page.draw_session_notice(Some(&page.cause(&cause)));
                }
                page.end_read();
                return;
            }
            if generation == page.generation.get()
                && page.transport.is_bound()
                && let Some(endpoint) = &page.endpoint
            {
                let _ = page.notices();
                if let Err(cause) = page.read_preview(endpoint).await {
                    let _ = page.update_preview(None, Some(&cause));
                }
            }
            page.end_read();
        });
    }

    fn end_read(self: &Rc<Self>) {
        self.reading.set(false);
        let _ = self.controls();
        let _ = self.notices();
        if self.verify_again.replace(false) {
            self.verify();
        }
    }

    fn accept(self: &Rc<Self>) {
        let revision = {
            let state = self.state.borrow();
            if !state.confirmed
                || state.saved
                || self.reading.get()
                || self.writing.get()
                || !state
                    .session
                    .as_ref()
                    .is_some_and(|session| session.authenticated)
            {
                return;
            }
            state
                .preview
                .as_ref()
                .filter(|preview| preview.can_accept)
                .and_then(|preview| preview.revision)
        };
        let (Some(revision), Some(endpoint)) = (revision, &self.endpoint) else {
            return;
        };
        let input = Object::new();
        let request = (|| {
            Reflect::set(&input, &"confirmed".into(), &JsValue::TRUE)?;
            Reflect::set(
                &input,
                &"expectedRevision".into(),
                &(revision as f64).into(),
            )?;
            self.mutation
                .borrow_mut()
                .begin("POST".into(), format!("{endpoint}/accept"), &input)
        })();
        let request = match request {
            Ok(Some(request)) => request,
            Ok(None) => return,
            Err(cause) => {
                self.state.borrow_mut().action_error = self.cause(&cause);
                let _ = self.controls();
                return;
            }
        };
        self.writing.set(true);
        self.state.borrow_mut().action_error.clear();
        let _ = self.controls();
        let page = self.clone();
        spawn_local(async move {
            let generation = page.generation.get();
            let options = RequestInit::new();
            options.set_method(&request.method);
            options.set_body(&request.body.into());
            options.set_signal(Some(&page.controller.signal()));
            let result = page
                .transport
                .request(request.url, options.unchecked_into())
                .await;
            page.mutation.borrow_mut().finish(
                result.is_ok(),
                result
                    .as_ref()
                    .err()
                    .and_then(|cause| int_field(cause, "status")),
            );
            page.writing.set(false);
            if page.controller.signal().aborted() {
                return;
            }
            if generation == page.generation.get() {
                match result {
                    Ok(_) => {
                        {
                            let mut state = page.state.borrow_mut();
                            state.saved = true;
                            state.confirmed = false;
                        }
                        page.refresh(page.verify_again.replace(false));
                    }
                    Err(cause) => page.state.borrow_mut().action_error = page.cause(&cause),
                }
                let _ = page.controls();
            }
            if page.verify_again.replace(false) {
                page.verify();
            }
        });
    }
}

fn parse_preview(data: &JsValue) -> Result<Preview, JsValue> {
    let text = String::from(JSON::stringify(&field(data, "item"))?);
    serde_json::from_str(&text).map_err(|error| Error::new(&error.to_string()).into())
}

#[wasm_bindgen]
pub struct ResearchInvitePage {
    page: Rc<Page>,
    listeners: Vec<Listener>,
    timer: i32,
    _tick: Closure<dyn Fn()>,
}

impl Drop for ResearchInvitePage {
    fn drop(&mut self) {
        self.listeners.clear();
        self.page.window.clear_interval_with_handle(self.timer);
        self.page.controller.abort();
        self.page.transport.clear();
        self.page.clear_notifications();
    }
}

#[wasm_bindgen]
pub fn mount_research_invite() -> Result<ResearchInvitePage, JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let root = document
        .get_element_by_id("main")
        .ok_or("Missing invitation page")?;
    let search = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &search);
    let english = locale == Locale::English;
    let mut listeners = prepare_chrome(&window, &document, &search, locale)?;
    let token = search.get("invite").unwrap_or_default();
    let endpoint = valid_token(&token).then(|| format!("/api/research/invitation-links/{token}"));
    let login = UrlSearchParams::new()?;
    login.set("returnTo", "invite");
    login.set("invite", &token);
    login.set("lang", locale.code());
    let page = Rc::new(Page {
        prose: Prose::workbench(window.clone(), document.clone())?,
        window,
        document,
        root: root.unchecked_into(),
        english,
        endpoint,
        login: format!("login.html?{}", String::from(login.to_string())),
        transport: ResearchTransport::rust(english),
        mutation: RefCell::new(ResearchMutation::new()),
        notifications: RefCell::default(),
        changed: OnceCell::new(),
        controller: AbortController::new()?,
        state: RefCell::default(),
        reading: Cell::default(),
        writing: Cell::default(),
        verify_again: Cell::default(),
        generation: Cell::default(),
    });
    let weak = Rc::downgrade(&page);
    let _ = page.changed.set(Closure::new(move || {
        if let Some(page) = weak.upgrade() {
            page.invalidate();
            page.verify();
        }
    }));
    page.document.set_title(page.title());
    page.draw_session_notice(None);
    let target = page.clone();
    listeners.push(Listener::new(
        page.root.clone().into(),
        "change",
        move |event| {
            if let Some(input) = event
                .target()
                .and_then(|node| node.dyn_into::<HtmlInputElement>().ok())
                && input.has_attribute("data-confirm-invitation-accept")
            {
                target.state.borrow_mut().confirmed = input.checked();
                let _ = target.controls();
            }
        },
    )?);
    let target = page.clone();
    listeners.push(Listener::new(
        page.root.clone().into(),
        "submit",
        move |event| {
            if event_target(&event)
                .is_some_and(|element| element.has_attribute("data-invite-accept-form"))
            {
                event.prevent_default();
                target.accept();
            }
        },
    )?);
    let target = page.clone();
    listeners.push(Listener::new(
        page.root.clone().into(),
        "click",
        move |event| {
            if let Some(button) = event_target(&event) {
                if button.has_attribute("data-invite-reconnect") {
                    target.verify();
                } else if button.has_attribute("data-invite-reload")
                    || button.has_attribute("data-invite-recheck")
                {
                    target.refresh(false);
                }
            }
        },
    )?);
    for (source, event) in [
        (page.window.clone().into(), "focus"),
        (page.window.clone().into(), "pageshow"),
        (page.document.clone().into(), "visibilitychange"),
    ] {
        let target = page.clone();
        listeners.push(Listener::new(source, event, move |event| {
            let restored =
                event.type_() != "pageshow" || field(&event, "persisted") == JsValue::TRUE;
            if restored && !target.document.hidden() {
                target.verify();
            }
        })?);
    }
    let target = page.clone();
    listeners.push(Listener::new(
        page.window.clone().into(),
        "storage",
        move |event| {
            if field(&event, "key") == "theorem-os.web-account-left.v1"
                && let Some(value) = field(&event, "newValue")
                    .as_string()
                    .and_then(|value| JSON::parse(&value).ok())
                && let Some(owner) = field(&value, "owner").as_string()
                && target
                    .state
                    .borrow()
                    .session
                    .as_ref()
                    .is_none_or(|session| session.owner == owner)
            {
                target.invalidate();
                target.verify();
            }
        },
    )?);
    listeners.extend(navigation(&page.document)?);
    let target = page.clone();
    let ticks = Cell::new(0);
    let tick = Closure::<dyn Fn()>::new(move || {
        let count = (ticks.get() + 1) % 4;
        ticks.set(count);
        if !target.document.hidden()
            && (count == 0 || target.state.borrow().retry_at <= js_sys::Date::now())
        {
            target.refresh(count == 0);
        }
    });
    let timer = page
        .window
        .set_interval_with_callback_and_timeout_and_arguments_0(
            tick.as_ref().unchecked_ref(),
            15_000,
        )?;
    page.verify();
    Ok(ResearchInvitePage {
        page,
        listeners,
        timer,
        _tick: tick,
    })
}

fn event_target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn prepare_chrome(
    window: &Window,
    document: &Document,
    search: &UrlSearchParams,
    locale: Locale,
) -> Result<Vec<Listener>, JsValue> {
    document
        .document_element()
        .ok_or("Missing document root")?
        .set_attribute("lang", locale.html_lang())?;
    if locale == Locale::English {
        localize_document(document, english)?;
        let labels = document.query_selector_all("[data-invite-en], [data-invite-label-en]")?;
        for index in 0..labels.length() {
            let Some(element) = labels
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            if let Some(text) = element.get_attribute("data-invite-en") {
                element.set_text_content(Some(&text));
            }
            if let Some(label) = element.get_attribute("data-invite-label-en") {
                element.set_attribute("aria-label", &label)?;
            }
        }
    }
    navigation_links(document, search)?;
    render_archive_icons()?;
    let button: HtmlElement = document
        .get_element_by_id("invite-locale")
        .ok_or("Missing invitation locale switch")?
        .unchecked_into();
    locale.prepare_switch(&button)?;
    let window = window.clone();
    Ok(vec![Listener::new(button.into(), "click", move |_| {
        let _ = locale.switch(&window);
    })?])
}

fn navigation_links(document: &Document, search: &UrlSearchParams) -> Result<(), JsValue> {
    let hex_id = |byte: u8| matches!(byte, b'a'..=b'f' | b'0'..=b'9' | b'-');
    let chat = search
        .get("workbenchChat")
        .filter(|value| value.len() == 36 && value.bytes().all(hex_id));
    let run = search
        .get("workbenchRun")
        .filter(|value| (1..=36).contains(&value.len()) && value.bytes().all(hex_id));
    let edit = search.get("workbenchEdit").filter(|value| {
        (1..=128).contains(&value.len())
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    });
    for (name, page) in [
        ("workbench", "./"),
        ("workspace", "workspace.html"),
        ("theorems", "theorems.html"),
        ("people", "people.html"),
        ("library", "library.html"),
        ("help", "workspace.html"),
    ] {
        let params = UrlSearchParams::new()?;
        if name == "workbench" {
            // A chat is the most specific return, followed by an edited problem and a run.
            if let Some((key, value)) = chat
                .as_ref()
                .map(|value| ("chat", value))
                .or_else(|| edit.as_ref().map(|value| ("editProblem", value)))
                .or_else(|| run.as_ref().map(|value| ("run", value)))
            {
                params.set(key, value);
            }
        } else {
            if name == "help" {
                params.set("tab", "help");
            }
            for (key, value) in [
                ("workbenchChat", &chat),
                ("workbenchRun", &run),
                ("workbenchEdit", &edit),
            ] {
                if let Some(value) = value {
                    params.set(key, value);
                }
            }
        }
        let query = String::from(params.to_string());
        let href = if query.is_empty() {
            page.to_owned()
        } else {
            format!("{page}?{query}")
        };
        let links = document.query_selector_all(&format!(r#"[data-invite-nav="{name}"]"#))?;
        for index in 0..links.length() {
            if let Some(link) = links
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                link.set_attribute("href", &href)?;
            }
        }
    }
    Ok(())
}

fn navigation(document: &Document) -> Result<Vec<Listener>, JsValue> {
    let menu: HtmlDetailsElement = document
        .query_selector("[data-navigation-menu]")?
        .ok_or("Missing research navigation menu")?
        .unchecked_into();
    let summary: HtmlElement = element(&menu, "summary")?.unchecked_into();
    let pointer_menu = menu.clone();
    let pointer = Listener::new(document.clone().into(), "pointerdown", move |event| {
        let node = event
            .target()
            .and_then(|target| target.dyn_into::<Node>().ok());
        if pointer_menu.open() && !pointer_menu.contains(node.as_ref()) {
            pointer_menu.set_open(false);
        }
    })?;
    let focus_menu = menu.clone();
    let focus = Listener::new(menu.clone().into(), "focusout", move |event| {
        let node = field(&event, "relatedTarget").dyn_into::<Node>().ok();
        if !focus_menu.contains(node.as_ref()) {
            focus_menu.set_open(false);
        }
    })?;
    let key_menu = menu.clone();
    let key = Listener::new(menu.clone().into(), "keydown", move |event| {
        let event = event.unchecked_into::<KeyboardEvent>();
        if event.key() == "Escape" && key_menu.open() {
            event.prevent_default();
            event.stop_propagation();
            key_menu.set_open(false);
            let _ = summary.focus();
        }
    })?;
    let click_menu = menu.clone();
    let click = Listener::new(menu.into(), "click", move |event| {
        if event_target(&event).is_some_and(|target| {
            target
                .closest("[data-navigation-panel] a, #invite-locale")
                .ok()
                .flatten()
                .is_some()
        }) {
            click_menu.set_open(false);
        }
    })?;
    Ok(vec![pointer, focus, key, click])
}
