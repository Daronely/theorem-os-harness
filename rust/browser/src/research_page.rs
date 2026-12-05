use crate::{
    browser::Listener,
    browser_prose::Prose,
    research_chrome::{insert_research_header, prepare_chrome, workbench_context},
    research_run_notifications::ResearchRunNotifications,
    research_transport::ResearchTransport,
    workbench_presentation::Locale,
};
use js_sys::{Function, JSON, Reflect};
use serde_json::Value;
use std::{
    any::Any,
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, AbortSignal, Document, Element, RequestInit, UrlSearchParams, Window,
};

pub(crate) struct Mounted {
    _view: Box<dyn Any>,
}

impl Mounted {
    pub(crate) fn new(view: impl Any) -> Self {
        Self {
            _view: Box::new(view),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Context {
    pub(crate) window: Window,
    pub(crate) document: Document,
    pub(crate) owner: String,
    pub(crate) english: bool,
    pub(crate) own_id: String,
    pub(crate) authenticated: bool,
    pub(crate) transport: ResearchTransport,
    pub(crate) prose: Rc<Prose>,
}

impl Context {
    pub(crate) fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    pub(crate) fn search(&self) -> UrlSearchParams {
        let search = self.window.location().search().unwrap_or_default();
        UrlSearchParams::new_with_str(&search).expect("valid location query")
    }

    pub(crate) fn context_href(&self, path: &str) -> String {
        let values = workbench_context(&self.search());
        if values.iter().all(Option::is_none) {
            return path.to_owned();
        }
        let (address, fragment) = path
            .split_once('#')
            .map_or((path, ""), |(address, _)| (address, &path[address.len()..]));
        let (path, query) = address.split_once('?').unwrap_or((address, ""));
        let params = UrlSearchParams::new_with_str(query).expect("valid link query");
        for (name, value) in ["workbenchChat", "workbenchRun", "workbenchEdit"]
            .into_iter()
            .zip(values)
        {
            if let Some(value) = value {
                params.set(name, &value);
            }
        }
        format!("{path}?{}{fragment}", String::from(params.to_string()))
    }

    pub(crate) fn sign_in_href(&self, return_to: &str) -> String {
        let params = UrlSearchParams::new().expect("empty query");
        params.set(
            "returnTo",
            &format!("/{}", return_to.trim_start_matches('/')),
        );
        format!("/login.html?{}", String::from(params.to_string()))
    }

    pub(crate) async fn request(
        &self,
        url: &str,
        signal: Option<&AbortSignal>,
    ) -> Result<Value, JsValue> {
        let options = RequestInit::new();
        options.set_signal(signal);
        let data = self
            .transport
            .request(url.to_owned(), options.unchecked_into())
            .await?;
        let json = JSON::stringify(&data)?;
        serde_json::from_str(&String::from(json)).map_err(|cause| cause.to_string().into())
    }

    pub(crate) fn error(&self, error: &JsValue) -> String {
        field(error, "message")
            .as_string()
            .or_else(|| error.as_string())
            .unwrap_or_else(|| self.text("请求失败", "Request failed").to_owned())
    }
}

pub(crate) fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

pub(crate) fn element(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| format!("Missing research element {selector}").into())
}

struct Session {
    owner: String,
    authenticated: bool,
    research: JsValue,
}

enum MountView {
    Rust(fn(&Element, Context) -> Result<Mounted, JsValue>),
    Transitional(Function),
}

struct TransitionalView {
    content: Element,
    render: Function,
}

impl Drop for TransitionalView {
    fn drop(&mut self) {
        let _ = self.render.call1(&JsValue::UNDEFINED, &self.content);
    }
}

struct Page {
    mount: MountView,
    account_draft_page: bool,
    title: String,
    context: Context,
    document: Document,
    root: Element,
    content: Element,
    notice: Element,
    verification: RefCell<Option<AbortController>>,
    disposed: Cell<bool>,
    changed: OnceCell<Closure<dyn Fn()>>,
    session: RefCell<Option<Session>>,
    view: RefCell<Option<Mounted>>,
    notifications: RefCell<Option<ResearchRunNotifications>>,
    verify_again: Cell<bool>,
}

impl Page {
    fn clear(&self) {
        self.context.transport.clear();
        self.session.take();
        self.view.take();
        self.notifications.take();
        self.content.set_text_content(None);
        self.root.set_class_name("research-loading");
        self.draw_notice(None, false);
    }

    fn draw_notice(&self, error: Option<&str>, verifying_owner: bool) {
        let session = self.session.borrow();
        let sign_in = session
            .as_ref()
            .is_some_and(|session| self.account_draft_needs_login(session.authenticated))
            && !verifying_owner;
        let unavailable = error.is_some() || session.is_none() || sign_in || verifying_owner;
        if unavailable {
            self.notifications.take();
        }
        self.content.set_class_name(if unavailable {
            "research-session-pending"
        } else {
            ""
        });
        let _ = self
            .content
            .set_attribute("aria-hidden", if unavailable { "true" } else { "false" });
        let _ = self
            .content
            .toggle_attribute_with_force("inert", unavailable);
        let _ = self
            .notice
            .toggle_attribute_with_force("hidden", !unavailable);
        if let Some(error) = error {
            self.notice.set_inner_html(
                r#"<p class="research-error" role="alert"></p><div class="research-actions"><button class="button" type="button" data-research-page-reconnect></button><a class="button"></a></div>"#,
            );
            let context = &self.context;
            if let Ok(el) = element(&self.notice, "[role=alert]") {
                el.set_text_content(Some(error));
            }
            if let Ok(el) = element(&self.notice, "button") {
                el.set_text_content(Some(context.text("重新连接", "Reconnect")));
            }
            if let Ok(el) = element(&self.notice, "a") {
                el.set_text_content(Some(context.text("登录", "Sign in")));
                let _ = el.set_attribute("href", &self.login_href());
            }
        } else if sign_in {
            self.notice
                .set_inner_html(r#"<p></p><a class="button" data-account-draft-login></a>"#);
            if let Ok(p) = element(&self.notice, "p") {
                p.set_text_content(Some(self.context.text(
                    "登录后恢复这份账号草稿。",
                    "Sign in to restore this account draft.",
                )));
            }
            if let Ok(link) = element(&self.notice, "a") {
                link.set_text_content(Some(self.context.text("登录", "Sign in")));
                let _ = link.set_attribute("href", &self.login_href());
            }
        } else if unavailable {
            self.notice.set_inner_html(r#"<p role="status"></p>"#);
            if let Ok(el) = element(&self.notice, "p") {
                el.set_text_content(Some(
                    self.context
                        .text("正在读取研究空间…", "Loading the research space…"),
                ));
            }
        }
    }

    fn login_href(&self) -> String {
        let context = &self.context;
        let search = context.search();
        search.set("lang", context.text("zh", "en"));
        let location = context.window.location();
        context.sign_in_href(&format!(
            "{}?{}{}",
            location.pathname().unwrap_or_default(),
            String::from(search.to_string()),
            location.hash().unwrap_or_default()
        ))
    }

    fn account_draft_needs_login(&self, authenticated: bool) -> bool {
        self.account_draft_page && !authenticated && self.context.search().has("accountDraft")
    }

    fn invalidate(self: &Rc<Self>) {
        self.clear();
        let check = self.verification.borrow().clone();
        if let Some(check) = check {
            self.verify_again.set(true);
            check.abort();
        } else {
            self.verify();
        }
    }

    fn bind(&self, web: &JsValue) -> Result<(), JsValue> {
        self.context.transport.bind(
            web,
            self.changed
                .get()
                .expect("page change handler")
                .as_ref()
                .unchecked_ref::<Function>()
                .clone(),
        )
    }

    fn restore_notifications(&self) -> Result<(), JsValue> {
        if let Some(session) = self.session.borrow().as_ref()
            && session.authenticated
            && self.notifications.borrow().is_none()
        {
            self.notifications
                .replace(Some(ResearchRunNotifications::mount(
                    &self.context.transport,
                    session.owner.clone(),
                    self.title.clone(),
                    self.context.english,
                )?));
        }
        Ok(())
    }

    async fn read_session(&self, signal: AbortSignal) -> Result<(), JsValue> {
        let transport = &self.context.transport;
        for attempt in 0..2 {
            let web = transport.read_web(Some(signal.clone())).await?;
            let owner = transport.owner(&web)?;
            if signal.aborted() {
                return Ok(());
            }
            let same_owner = self.session.borrow().as_ref().and_then(|current| {
                (current.owner == owner).then(|| (current.authenticated, current.research.clone()))
            });
            if let Some((authenticated, research)) = same_owner {
                self.bind(&web)?;
                if let MountView::Transitional(render) = &self.mount {
                    if self.account_draft_needs_login(authenticated) {
                        self.view.take();
                    } else {
                        self.render_transitional(render, &web, &research)?;
                    }
                }
                self.draw_notice(None, false);
                return self.restore_notifications();
            }
            // A delayed anonymous bootstrap can arrive after the same account signs in again.
            // Keep the editor mounted and inert until the research response confirms the owner.
            self.draw_notice(None, true);
            let research = match transport
                .read_research(web.clone(), Some(signal.clone()))
                .await
            {
                Err(error)
                    if attempt == 0 && field(&error, "name") == "ResearchSessionChangedError" =>
                {
                    continue;
                }
                result => result?,
            };
            if signal.aborted() {
                return Ok(());
            }
            self.clear();
            self.bind(&web)?;
            let authenticated = field(&research, "authenticated") == JsValue::TRUE;
            let mut context = self.context.clone();
            context.owner = owner.clone();
            context.authenticated = authenticated;
            if authenticated {
                context.own_id = field(&research, "researcherId")
                    .as_string()
                    .unwrap_or_default();
            }
            self.root.set_class_name("research-shell");
            match &self.mount {
                MountView::Rust(mount) => {
                    self.view.replace(Some(mount(&self.content, context)?));
                }
                MountView::Transitional(render)
                    if !self.account_draft_needs_login(authenticated) =>
                {
                    self.render_transitional(render, &web, &research)?;
                }
                MountView::Transitional(_) => {}
            }
            self.session.replace(Some(Session {
                owner,
                authenticated,
                research,
            }));
            self.draw_notice(None, false);
            return self.restore_notifications();
        }
        Ok(())
    }

    fn render_transitional(
        &self,
        render: &Function,
        web: &JsValue,
        research: &JsValue,
    ) -> Result<(), JsValue> {
        if self.view.borrow().is_none() {
            self.view.replace(Some(Mounted::new(TransitionalView {
                content: self.content.clone(),
                render: render.clone(),
            })));
        }
        render.call3(&JsValue::UNDEFINED, &self.content, web, research)?;
        Ok(())
    }

    fn verify(self: &Rc<Self>) {
        if self.disposed.get() || self.verification.borrow().is_some() {
            return;
        }
        let Ok(check) = AbortController::new() else {
            return;
        };
        let signal = check.signal();
        self.verification.replace(Some(check));
        let _ = self.root.set_attribute("aria-busy", "true");
        let page = self.clone();
        spawn_local(async move {
            let result = page.read_session(signal.clone()).await;
            if page.disposed.get() {
                return;
            }
            if let Err(error) = result
                && !signal.aborted()
            {
                if field(&error, "name") == "AbortError" {
                    page.verify_again.set(true);
                } else {
                    page.draw_notice(Some(&page.context.error(&error)), false);
                }
            }
            page.verification.take();
            let _ = page.root.set_attribute("aria-busy", "false");
            if page.verify_again.replace(false) {
                page.verify();
            }
        });
    }
}

#[wasm_bindgen]
pub struct ResearchPage {
    page: Rc<Page>,
    _listeners: Vec<Listener>,
    timer: i32,
    _tick: Closure<dyn Fn()>,
}

impl Drop for ResearchPage {
    fn drop(&mut self) {
        self.page
            .context
            .window
            .clear_interval_with_handle(self.timer);
        self.page.disposed.set(true);
        if let Some(check) = self.page.verification.take() {
            check.abort();
        }
        self.page.clear();
    }
}

pub(crate) fn mount_page(
    title: (&str, &str),
    mount_view: fn(&Element, Context) -> Result<Mounted, JsValue>,
) -> Result<ResearchPage, JsValue> {
    mount(title, MountView::Rust(mount_view), None, false)
}

#[wasm_bindgen]
pub fn mount_research_content(
    page: &str,
    transport: &ResearchTransport,
    render: Function,
) -> Result<ResearchPage, JsValue> {
    let title = match page {
        "theorems" => ("定理", "Theorems"),
        "problem" => ("题目工作区", "Problem workspace"),
        "library" => ("数学库", "Library"),
        _ => return Err("Unknown research page".into()),
    };
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or("Missing document")?;
    insert_research_header(&document, page, title)?;
    mount(
        title,
        MountView::Transitional(render),
        Some(transport.clone()),
        page == "theorems",
    )
}

fn mount(
    title: (&str, &str),
    mount: MountView,
    transport: Option<ResearchTransport>,
    account_draft_page: bool,
) -> Result<ResearchPage, JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let root = document
        .get_element_by_id("main")
        .ok_or("Missing research page")?;
    let search = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &search);
    let english = locale == Locale::English;
    let mut listeners = prepare_chrome(&window, &document, &search, locale)?;
    let prose = Prose::workbench(window.clone(), document.clone())?;
    root.set_inner_html(
        r#"<div data-research-page-content></div><div class="research-session-notice"></div>"#,
    );
    let page = Rc::new(Page {
        mount,
        account_draft_page,
        title: format!("{} · TheoremOS", if english { title.1 } else { title.0 }),
        content: element(&root, "[data-research-page-content]")?,
        notice: element(&root, ".research-session-notice")?,
        root,
        document: document.clone(),
        context: Context {
            document,
            owner: String::new(),
            window,
            english,
            own_id: String::new(),
            authenticated: false,
            transport: transport.unwrap_or_else(|| ResearchTransport::rust(english)),
            prose,
        },
        verification: RefCell::default(),
        disposed: Cell::default(),
        changed: OnceCell::new(),
        session: RefCell::default(),
        view: RefCell::default(),
        notifications: RefCell::default(),
        verify_again: Cell::default(),
    });
    let weak = Rc::downgrade(&page);
    let _ = page.changed.set(Closure::new(move || {
        if let Some(page) = weak.upgrade() {
            page.invalidate();
        }
    }));
    page.document.set_title(&page.title);
    page.draw_notice(None, false);
    let target = page.clone();
    listeners.push(Listener::new(
        page.root.clone().into(),
        "click",
        move |event| {
            if let Some(el) = event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                if el.has_attribute("data-research-page-reconnect") {
                    target.verify();
                }
            }
        },
    )?);
    for (source, event) in [
        (page.context.window.clone().into(), "focus"),
        (page.context.window.clone().into(), "pageshow"),
        (page.document.clone().into(), "visibilitychange"),
    ] {
        let target = page.clone();
        listeners.push(Listener::new(source, event, move |event| {
            if !target.document.hidden()
                && (event.type_() != "pageshow" || field(&event, "persisted") == JsValue::TRUE)
            {
                target.verify();
            }
        })?);
    }
    let target = page.clone();
    listeners.push(Listener::new(
        page.context.window.clone().into(),
        "storage",
        move |event| {
            if field(&event, "key") == "theorem-os.web-account-left.v1"
                && let Some(owner) = field(&event, "newValue")
                    .as_string()
                    .and_then(|value| JSON::parse(&value).ok())
                    .and_then(|notice| field(&notice, "owner").as_string())
                && target
                    .session
                    .borrow()
                    .as_ref()
                    .is_none_or(|session| session.owner == owner)
            {
                target.invalidate();
            }
        },
    )?);
    let target = page.clone();
    let tick = Closure::<dyn Fn()>::new(move || {
        if !target.document.hidden() {
            target.verify();
        }
    });
    let timer = page
        .context
        .window
        .set_interval_with_callback_and_timeout_and_arguments_0(
            tick.as_ref().unchecked_ref(),
            60_000,
        )?;
    page.verify();
    Ok(ResearchPage {
        page,
        _listeners: listeners,
        timer,
        _tick: tick,
    })
}
