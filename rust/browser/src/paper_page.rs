use js_sys::{Array, Error, Function, Reflect, encode_uri_component};
use serde::Deserialize;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, AbortSignal, Blob, Document, Element, Event, EventTarget, Headers,
    HtmlAnchorElement, HtmlDialogElement, HtmlInputElement, HtmlSelectElement, RequestCache,
    RequestCredentials, RequestInit, Response, Url, UrlSearchParams, Window,
};

mod source;
mod view;

const OWNER_KEY: &str = "theorem-os.web-draft-owner.v1";
const API_KEY: &str = "theorem-os.web-api-key.v1";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    csrf_token: String,
    draft_owner: Option<String>,
    account: Option<Account>,
    providers: Vec<Address>,
}

#[derive(Deserialize)]
struct Account {
    username: Option<String>,
    email: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Address {
    id: String,
    base_url: String,
}

impl Session {
    fn owner(&self) -> String {
        self.draft_owner.clone().unwrap_or_else(|| {
            self.account
                .as_ref()
                .and_then(|account| account.username.as_deref().or(account.email.as_deref()))
                .map_or_else(
                    || self.csrf_token.clone(),
                    |login| format!("account:{login}"),
                )
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RememberedKey {
    provider_id: String,
    base_url: String,
    api_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Provider {
    id: String,
    name: String,
    default_model: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    title: String,
    targets: Vec<String>,
    target: String,
    language: String,
    providers: Vec<Provider>,
    default_provider_id: Option<String>,
    job: Option<Job>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Job {
    id: String,
    run_id: String,
    target: String,
    language: String,
    status: String,
    draft: Option<Draft>,
    error: Option<String>,
}

impl Job {
    fn active(&self) -> bool {
        matches!(self.status.as_str(), "writing" | "reviewing" | "revising")
    }
}

#[derive(Deserialize, PartialEq, Clone)]
struct Draft {
    main: String,
    template: String,
    review: String,
    findings: Vec<Finding>,
}

#[derive(Deserialize, PartialEq, Clone)]
struct Finding {
    message: String,
    line: Option<u32>,
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    overview: Option<Overview>,
    selection: String,
    reading: bool,
    submitting: bool,
    exporting: bool,
    provider_id: String,
    failure: String,
}

impl State {
    fn target(&self) -> &str {
        if self.selection.is_empty() {
            self.overview.as_ref().map_or("", |view| &view.target)
        } else {
            &self.selection
        }
    }

    fn job<'a>(&'a self, run: &str) -> Option<&'a Job> {
        let overview = self.overview.as_ref()?;
        let job = overview.job.as_ref()?;
        (!self.reading
            && overview.language == "en"
            && overview.target == self.target()
            && job.language == "en"
            && job.target == overview.target
            && job.run_id == run)
            .then_some(job)
    }

    fn provider(&self) -> Option<&Provider> {
        self.overview
            .as_ref()?
            .providers
            .iter()
            .find(|p| p.id == self.provider_id)
    }
}

struct Poll {
    controller: AbortController,
    timer: Option<i32>,
    active: bool,
}

struct Page {
    root: Element,
    doc: Document,
    window: Window,
    run: String,
    base: String,
    english: bool,
    localize: Function,
    lifetime: AbortController,
    poll: RefCell<Option<Poll>>,
    tick: RefCell<Option<Closure<dyn Fn()>>>,
    state: RefCell<State>,
    source: RefCell<source::State>,
}

impl Page {
    fn label<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn localize(&self, value: &str) -> String {
        self.localize
            .call1(&JsValue::UNDEFINED, &value.into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| value.to_owned())
    }

    fn read_error(&self) -> &str {
        self.label("无法读取论文初稿。", "Could not load the paper draft.")
    }

    fn pdf_error(&self) -> &str {
        self.label(
            "PDF 导出失败，请稍后重试。",
            "PDF export failed. Try again shortly.",
        )
    }

    async fn response(
        &self,
        path: &str,
        signal: &AbortSignal,
        body: Option<(&str, &str)>,
        timeout: u32,
        fallback: &str,
    ) -> Result<Response, String> {
        let options = RequestInit::new();
        options.set_cache(RequestCache::NoStore);
        options.set_credentials(RequestCredentials::SameOrigin);
        let signals = Array::new();
        signals.push(signal);
        signals.push(&AbortSignal::timeout_with_u32(timeout));
        options.set_signal(Some(&AbortSignal::any(&signals.into())));
        if let Some((body, csrf)) = body {
            let headers = Headers::new().map_err(|_| fallback.to_owned())?;
            headers
                .set("Content-Type", "application/json")
                .map_err(|_| fallback.to_owned())?;
            headers
                .set("X-CSRF-Token", csrf)
                .map_err(|_| fallback.to_owned())?;
            options.set_headers_headers(&headers);
            options.set_method("POST");
            options.set_body_opt_str(Some(body));
        }
        let response = JsFuture::from(self.window.fetch_with_str_and_init(path, &options))
            .await
            .map_err(|error| error_text(&error, fallback))?
            .dyn_into::<Response>()
            .map_err(|_| fallback.to_owned())?;
        if response.ok() {
            return Ok(response);
        }
        let body = response.json().ok().map(JsFuture::from);
        if let Some(body) = body
            && let Ok(body) = body.await
            && let Some(error) = Reflect::get(&body, &"error".into())
                .ok()
                .and_then(|value| value.as_string())
            && !error.is_empty()
        {
            return Err(self.localize(&error));
        }
        Err(fallback.to_owned())
    }

    async fn read_json<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        signal: &AbortSignal,
        body: Option<(&str, &str)>,
    ) -> Result<T, String> {
        let error = self.read_error();
        let reply = self.response(path, signal, body, 15_000, error).await?;
        let text = JsFuture::from(reply.text().map_err(|_| error.to_owned())?)
            .await
            .map_err(|error| error_text(&error, self.read_error()))?
            .as_string()
            .ok_or_else(|| error.to_owned())?;
        serde_json::from_str(&text).map_err(|_| error.to_owned())
    }

    fn query(&self) -> String {
        let query = UrlSearchParams::new().unwrap();
        let state = self.state.borrow();
        if !state.selection.is_empty() {
            query.set("target", &state.selection);
        }
        query.set("language", "en");
        String::from(query.to_string())
    }

    async fn bootstrap(self: Rc<Self>) {
        let signal = self.lifetime.signal();
        let session = self
            .read_json::<Session>("/api/session", &signal, None)
            .await;
        if signal.aborted() {
            return;
        }
        match session {
            Ok(session) => {
                self.state.borrow_mut().session = Some(session);
                self.show("boot", false);
                self.render();
                self.restart_poll();
            }
            Err(_) => self.boot_error(self.read_error()),
        }
    }

    fn stop_poll(&self) {
        if let Some(poll) = self.poll.take() {
            poll.controller.abort();
            if let Some(timer) = poll.timer {
                self.window.clear_timeout_with_handle(timer);
            }
        }
    }

    fn restart_poll(self: &Rc<Self>) {
        self.stop_poll();
        if let Ok(controller) = AbortController::new() {
            self.poll.replace(Some(Poll {
                controller,
                timer: None,
                active: false,
            }));
            self.read_overview();
        }
    }

    fn schedule_read(&self, millis: i32) {
        let Some(mut poll) = self
            .poll
            .borrow_mut()
            .as_mut()
            .map(|poll| poll.timer.take())
        else {
            return;
        };
        if let Some(timer) = poll.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        let tick = self.tick.borrow();
        if let Some(tick) = tick.as_ref() {
            let timer = self
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    tick.as_ref().unchecked_ref(),
                    millis,
                )
                .ok();
            if let Some(poll) = self.poll.borrow_mut().as_mut() {
                poll.timer = timer;
            }
        }
    }

    fn read_overview(self: &Rc<Self>) {
        let Some(signal) = self
            .poll
            .borrow()
            .as_ref()
            .map(|poll| poll.controller.signal())
        else {
            return;
        };
        let url = format!("{}?{}", self.base, self.query());
        let page = self.clone();
        spawn_local(async move {
            let result = page.read_json::<Overview>(&url, &signal, None).await;
            if signal.aborted() || page.lifetime.signal().aborted() {
                return;
            }
            let succeeded = result.is_ok();
            let active = {
                let mut state = page.state.borrow_mut();
                let mut poll = page.poll.borrow_mut();
                let Some(poll) = poll.as_mut() else { return };
                state.reading = false;
                match result {
                    Ok(overview) => {
                        state.overview = Some(overview);
                        state.failure.clear();
                        poll.active = state.job(&page.run).is_some_and(Job::active);
                    }
                    Err(error) => state.failure = error,
                }
                poll.active
            };
            page.render();
            if active {
                page.schedule_read(if succeeded { 2000 } else { 3000 });
            }
        });
    }

    fn select(self: &Rc<Self>, target: String) {
        if target.is_empty() {
            return;
        }
        if let Ok(href) = self.window.location().href()
            && let Ok(url) = Url::new(&href)
        {
            url.search_params().set("target", &target);
            if let Ok(history) = self.window.history()
                && let Ok(state) = history.state()
            {
                let _ = history.replace_state_with_url(&state, "", Some(&url.href()));
            }
        }
        {
            let mut state = self.state.borrow_mut();
            state.selection = target;
            state.reading = true;
            state.failure.clear();
        }
        self.render();
        self.restart_poll();
    }

    fn tab_key(&self, state: &State, provider: &Provider) -> Option<String> {
        if provider.key != "required" {
            return None;
        }
        let session = state.session.as_ref()?;
        let base_url = &session
            .providers
            .iter()
            .find(|item| item.id == provider.id)?
            .base_url;
        let storage = self.window.session_storage().ok()??;
        if storage.get_item(OWNER_KEY).ok()?? != session.owner() {
            return None;
        }
        let saved: RememberedKey = serde_json::from_str(&storage.get_item(API_KEY).ok()??).ok()?;
        (saved.provider_id == provider.id
            && saved.base_url == *base_url
            && !saved.api_key.is_empty())
        .then_some(saved.api_key)
    }

    fn generate(self: &Rc<Self>) {
        let (body, csrf) = {
            let state = self.state.borrow();
            let Some(provider) = state.provider() else {
                return;
            };
            let Some(session) = state.session.as_ref() else {
                return;
            };
            let model = self.field::<HtmlInputElement>("model").value();
            let target = state.target();
            if state.submitting || target.is_empty() || model.trim().is_empty() {
                return;
            }
            let api_key = self
                .api_key_input()
                .map(|input| input.value())
                .filter(|value| !value.is_empty())
                .or_else(|| self.tab_key(&state, provider))
                .unwrap_or_default();
            let body = json!({
                "target": target, "language": "en", "providerId": provider.id,
                "model": model.trim(), "apiKey": api_key,
            });
            (body.to_string(), session.csrf_token.clone())
        };
        {
            let mut state = self.state.borrow_mut();
            state.failure.clear();
            state.submitting = true;
        }
        self.render();
        let page = self.clone();
        spawn_local(async move {
            #[derive(Deserialize)]
            struct Started {
                job: Job,
            }
            let signal = page.lifetime.signal();
            let started = page
                .read_json::<Started>(&page.base, &signal, Some((&body, &csrf)))
                .await;
            if signal.aborted() {
                return;
            }
            let open_job = {
                let mut state = page.state.borrow_mut();
                state.submitting = false;
                match started {
                    Ok(Started { job }) => {
                        if let Some(overview) = state.overview.as_mut() {
                            overview.job = Some(job);
                        }
                        true
                    }
                    Err(error) => {
                        state.failure = error;
                        false
                    }
                }
            };
            if open_job {
                page.field::<HtmlDialogElement>("dialog").close();
                if let Some(input) = page.api_key_input() {
                    input.set_value("");
                }
                page.restart_poll();
            }
            page.render();
        });
    }

    fn export_pdf(self: &Rc<Self>) {
        {
            let mut state = self.state.borrow_mut();
            if state.exporting
                || !state
                    .job(&self.run)
                    .is_some_and(|job| !job.active() && job.draft.is_some())
            {
                return;
            }
            state.failure.clear();
            state.exporting = true;
        }
        self.render();
        let page = self.clone();
        let path = format!("{}/pdf?{}", self.base, self.query());
        spawn_local(async move {
            let signal = page.lifetime.signal();
            let result = async {
                let error = page.pdf_error();
                let response = page.response(&path, &signal, None, 135_000, error).await?;
                let blob = JsFuture::from(response.blob().map_err(|_| error.to_owned())?)
                    .await
                    .map_err(|_| error.to_owned())?
                    .dyn_into::<Blob>()
                    .map_err(|_| error.to_owned())?;
                if signal.aborted() {
                    return Ok(());
                }
                page.download_pdf(blob).map_err(|_| error.to_owned())
            }
            .await;
            if !signal.aborted() {
                let mut state = page.state.borrow_mut();
                if let Err(error) = result {
                    state.failure = error;
                }
                state.exporting = false;
                drop(state);
                page.render();
            }
        });
    }

    fn download_pdf(&self, blob: Blob) -> Result<(), JsValue> {
        let url = Url::create_object_url_with_blob(&blob)?;
        let link: HtmlAnchorElement = self.doc.create_element("a")?.unchecked_into();
        let prefix: String = self.run.chars().take(8).collect();
        link.set_href(&url);
        link.set_download(&format!("paper-{prefix}-en.pdf"));
        self.doc
            .body()
            .ok_or_else(|| Error::new("Paper document has no body"))?
            .append_child(&link)?;
        link.click();
        link.remove();
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&url);
        });
        self.window
            .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 0)?;
        Ok(())
    }

    fn action(self: &Rc<Self>, action: &str) {
        match action {
            "settings" => self.open_settings(),
            "close" => self.field::<HtmlDialogElement>("dialog").close(),
            "reload" => self.restart_poll(),
            "pdf" => self.export_pdf(),
            "main" => self.select_source(source::File::Main, None),
            "template" => self.select_source(source::File::Template, None),
            "copy" => self.copy_source(),
            _ => {}
        }
    }
}

fn error_text(error: &JsValue, fallback: &str) -> String {
    Reflect::get(error, &"message".into())
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_else(|| fallback.to_owned())
}

struct Listener {
    target: EventTarget,
    name: &'static str,
    callback: Closure<dyn Fn(Event)>,
}

impl Listener {
    fn new(
        target: &EventTarget,
        name: &'static str,
        callback: impl Fn(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let callback = Closure::<dyn Fn(Event)>::new(callback);
        target.add_event_listener_with_callback(name, callback.as_ref().unchecked_ref())?;
        Ok(Self {
            target: target.clone(),
            name,
            callback,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self
            .target
            .remove_event_listener_with_callback(self.name, self.callback.as_ref().unchecked_ref());
    }
}

#[wasm_bindgen]
pub struct PaperPage {
    page: Rc<Page>,
    _listeners: Vec<Listener>,
}

impl Drop for PaperPage {
    fn drop(&mut self) {
        self.page.lifetime.abort();
        self.page.stop_poll();
        if let Some(input) = self.page.api_key_input() {
            input.set_value("");
        }
    }
}

#[wasm_bindgen]
pub fn mount_paper(root: Element, english: bool, localize: Function) -> Result<PaperPage, JsValue> {
    let window = web_sys::window().ok_or_else(|| Error::new("Paper window is unavailable"))?;
    let doc = root
        .owner_document()
        .ok_or_else(|| Error::new("Paper document is unavailable"))?;
    let query = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let run = query.get("run").unwrap_or_default();
    let chat = query.get("chat").filter(|chat| !chat.is_empty());
    let back_query = UrlSearchParams::new()?;
    if let Some(chat) = &chat {
        back_query.set("chat", chat);
    } else if !run.is_empty() {
        back_query.set("run", &run);
    }
    if query.has("lang") {
        back_query.set("lang", if english { "en" } else { "zh" });
    }
    let back = String::from(back_query.to_string());
    let back = if back.is_empty() {
        "./".into()
    } else {
        format!("./?{back}")
    };
    let page = Rc::new(Page {
        root,
        doc,
        window,
        base: format!(
            "/api/runs/{}/paper",
            String::from(encode_uri_component(&run))
        ),
        run,
        english,
        localize,
        lifetime: AbortController::new()?,
        poll: RefCell::default(),
        tick: RefCell::default(),
        state: RefCell::new(State {
            reading: true,
            selection: query.get("target").unwrap_or_default(),
            ..State::default()
        }),
        source: RefCell::default(),
    });
    page.mount_view(&back, chat.is_some());
    let mut listeners = vec![];
    let element = |name: &str| page.field::<Element>(name);
    let root: &EventTarget = page.root.as_ref();
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(root, "click", move |event| {
        let Some(page) = weak.upgrade() else { return };
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        if let Ok(Some(button)) = target.closest("[data-paper-action], [data-paper-line]") {
            if let Some(action) = button.get_attribute("data-paper-action") {
                page.action(&action);
            } else if let Some(line) = button
                .get_attribute("data-paper-line")
                .and_then(|line| line.parse::<u32>().ok())
            {
                page.select_source(source::File::Main, Some(line));
            }
        }
    })?);
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(
        element("target-select").as_ref(),
        "change",
        move |event| {
            if let (Some(page), Some(target)) = (
                weak.upgrade(),
                event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok()),
            ) {
                page.select(target.value());
            }
        },
    )?);
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(
        element("provider").as_ref(),
        "change",
        move |event| {
            if let (Some(page), Some(target)) = (
                weak.upgrade(),
                event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok()),
            ) {
                page.select_provider(target.value());
            }
        },
    )?);
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(
        element("model").as_ref(),
        "input",
        move |_| {
            if let Some(page) = weak.upgrade() {
                page.render_model();
            }
        },
    )?);
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(
        element("form").as_ref(),
        "submit",
        move |event| {
            event.prevent_default();
            if let Some(page) = weak.upgrade() {
                page.generate();
            }
        },
    )?);
    let weak = Rc::downgrade(&page);
    listeners.push(Listener::new(
        element("dialog").as_ref(),
        "close",
        move |_| {
            if let Some(page) = weak.upgrade() {
                page.state.borrow_mut().failure.clear();
                if let Some(input) = page.api_key_input() {
                    input.set_value("");
                }
                page.render();
            }
        },
    )?);
    let weak = Rc::downgrade(&page);
    page.tick.replace(Some(Closure::<dyn Fn()>::new(move || {
        if let Some(page) = weak.upgrade() {
            page.read_overview();
        }
    })));
    if page.run.is_empty() {
        page.boot_error(page.label(
            "请从已验收的证明打开论文初稿。",
            "Open a paper draft from an accepted proof.",
        ));
    } else {
        spawn_local(page.clone().bootstrap());
    }
    Ok(PaperPage {
        page,
        _listeners: listeners,
    })
}
