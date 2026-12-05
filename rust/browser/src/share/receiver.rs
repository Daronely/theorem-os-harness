use super::{Address, Page, Share};
use crate::{
    browser::{Listener, translated},
    share_continuation::{self, Action, query},
};
use js_sys::Uint8Array;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, Headers, HtmlAnchorElement, HtmlButtonElement, HtmlElement,
    HtmlInputElement, HtmlOptionElement, HtmlSelectElement, HtmlTemplateElement,
    HtmlTextAreaElement, RequestCache, RequestCredentials, RequestInit, Response, UrlSearchParams,
    Window,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    auth: String,
    account: Option<Value>,
    terms_required: Option<bool>,
    csrf_token: String,
}

impl Session {
    fn needs_login(&self) -> bool {
        self.auth == "email" && (self.account.is_none() || self.terms_required == Some(true))
    }
}

#[derive(Deserialize)]
struct Reading {
    id: String,
    digest: String,
}

#[derive(Deserialize)]
struct Collections {
    items: Vec<Collection>,
}

#[derive(Deserialize)]
struct Collection {
    id: String,
    title: String,
    revision: u64,
    items: Vec<Bookmark>,
}

impl Collection {
    fn note(&self, id: &str) -> Option<&str> {
        self.items.iter().find_map(|item| {
            (item.target.kind == "share" && item.target.share_id.as_deref() == Some(id))
                .then_some(item.note.as_str())
        })
    }
}

#[derive(Deserialize)]
struct Bookmark {
    note: String,
    target: Target,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    kind: String,
    share_id: Option<String>,
}

#[derive(Deserialize)]
struct Item<T> {
    item: T,
}

#[derive(Deserialize)]
struct Preparation {
    id: String,
}

#[derive(Default)]
struct Pending {
    signature: Option<Value>,
    body: Value,
}

impl Pending {
    fn retry_body(&mut self, window: &Window, scope: &str, value: Value) -> Result<Value, Failure> {
        let signature = json!([scope, value]);
        if self.signature.as_ref() != Some(&signature) {
            self.body = value;
            self.body["requestId"] = window.crypto()?.random_uuid().into();
            self.signature = Some(signature);
        }
        Ok(self.body.clone())
    }
}

#[derive(Default)]
struct State {
    busy: bool,
    mode: Option<Action>,
    session: Option<Session>,
    login: Option<String>,
    error: Option<String>,
    collections: Vec<Collection>,
    selected: String,
    drafts: HashMap<String, String>,
    saved: Option<String>,
    reading: Option<Reading>,
    register_id: Option<String>,
    prepare_id: Option<String>,
    create: Pending,
    save: Pending,
}

enum Failure {
    Network,
    Message(String),
    Unexpected,
}

impl From<JsValue> for Failure {
    fn from(_: JsValue) -> Self {
        Self::Unexpected
    }
}

fn escape(value: &str) -> String {
    String::from(js_sys::encode_uri_component(value))
}

#[derive(Clone)]
struct View {
    window: Window,
    doc: Document,
    english: bool,
    localize_error: js_sys::Function,
}

struct Receiver {
    view: View,
    address: Address,
    state: RefCell<State>,
}

pub(super) struct ReceiverPage {
    _click: Listener,
    _submit: Listener,
    _change: Listener,
    _input: Listener,
}

impl Receiver {
    fn el<T: JsCast>(&self, selector: &str) -> T {
        self.view
            .doc
            .query_selector(selector)
            .unwrap()
            .unwrap()
            .unchecked_into()
    }

    fn text(&self, selector: &str, text: &str) {
        self.el::<HtmlElement>(selector)
            .set_text_content(Some(text));
    }

    fn visible(&self, selector: &str, visible: bool) {
        self.el::<HtmlElement>(selector).set_hidden(!visible);
    }

    fn disable(&self, selector: &str, disabled: bool) {
        self.el::<HtmlButtonElement>(selector)
            .set_disabled(disabled);
    }

    fn label<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.view.english { en } else { zh }
    }

    fn language(&self) -> &'static str {
        self.label("zh", "en")
    }

    fn initialize(&self, page: &Page, share: &Share) -> Result<(), JsValue> {
        let labels = [
            (
                "#share-receiver-heading",
                "接着做什么",
                "Continue from this proof",
            ),
            (
                "[data-share-bookmark]",
                "收藏到我的资料夹",
                "Save to my collection",
            ),
            (
                "[data-share-prepare]",
                "从原题准备我的研究",
                "Prepare my research from the problem",
            ),
            ("#share-receiver-loading", "正在读取…", "Loading…"),
            (
                "#share-receiver-login-note",
                "登录后会回到这份分享，再由你确认保存或准备草稿。",
                "Sign in to return to this proof and confirm saving or preparing a draft.",
            ),
            ("[data-share-signin]", "登录并继续", "Sign in and continue"),
            (
                "#share-bookmark-help",
                "收藏保存的是原分享的链接。分享者停止分享后，资料夹会标记为不可访问，你的私人备注仍保留。",
                "A bookmark keeps a link to the original share. If sharing stops, it becomes unavailable; your private note remains.",
            ),
            ("#share-collection-label", "资料夹", "Collection"),
            (
                "#share-collection-name-label",
                "资料夹名称",
                "Collection name",
            ),
            (
                "[data-share-existing-bookmark]",
                "已收藏在这个资料夹中。",
                "Already saved in this collection.",
            ),
            (
                "#share-bookmark-note-label",
                "私人备注（可选）",
                "Private note (optional)",
            ),
            (
                "#share-refresh-collections",
                "刷新资料夹",
                "Refresh collections",
            ),
            (
                "[data-share-saved-collection]",
                "打开我的资料夹",
                "Open my collection",
            ),
            (
                "#share-original-summary",
                "查看将复制的原题源码",
                "Preview the original source to copy",
            ),
            (
                "#share-original-help",
                "只复制公开的原题、研究任务和环境；模型、预算由你设置。新尝试需要重新检查与验收。",
                "Copy the public problem, task and environment. Choose your own model and budget. Your new attempt needs its own checks and acceptance.",
            ),
            (
                "#share-confirm-copy-label",
                "将原题复制为我的私人草稿；原分享停止后，这份副本仍保留。",
                "Keep a private copy of the original problem, even if the original share is later revoked.",
            ),
            (
                "[data-share-confirm-prepare]",
                "准备草稿，前往工作台",
                "Prepare draft and open workbench",
            ),
        ];
        for (selector, zh, en) in labels {
            self.text(selector, self.label(zh, en));
        }
        let environment = if share.environment == "mathlib" {
            "Mathlib"
        } else {
            self.label("Lean 标准库", "Lean standard library")
        };
        self.text(
            "#share-original-environment",
            &format!(
                "{}{environment}",
                self.label("证明环境：", "Proof environment: ")
            ),
        );
        self.text("#share-original-source", &share.source);
        page.prose(&self.el("#share-original-title"), &share.title)
    }

    fn draw(&self, state: &State) {
        let authorized = state.session.as_ref().is_some_and(|web| !web.needs_login());
        let bookmark = authorized && matches!(state.mode, Some(Action::Bookmark));
        let prepare = authorized && matches!(state.mode, Some(Action::Prepare));
        self.visible("#share-bookmark-form", bookmark);
        self.visible("[data-share-preparation-preview]", prepare);
        self.visible("#share-receiver-loading", state.busy);
        self.visible("#share-receiver-error", state.error.is_some());
        self.text(
            "#share-receiver-error",
            state.error.as_deref().unwrap_or_default(),
        );
        self.visible("#share-receiver-login", state.login.is_some());
        if let Some(link) = &state.login {
            self.el::<HtmlAnchorElement>("[data-share-signin]")
                .set_href(link);
        }
        for selector in [
            "[data-share-bookmark]",
            "[data-share-prepare]",
            "#share-refresh-collections",
        ] {
            self.disable(selector, state.busy);
        }
        let confirmed = self
            .el::<HtmlInputElement>("[data-share-confirm-copy]")
            .checked();
        self.disable("[data-share-confirm-prepare]", state.busy || !confirmed);
        let saved = state.saved.is_some();
        self.disable("[data-share-save-bookmark]", state.busy || saved);
        self.text(
            "[data-share-save-bookmark]",
            if saved {
                self.label("已收藏", "Saved")
            } else {
                self.label("保存收藏", "Save bookmark")
            },
        );
        self.el::<HtmlSelectElement>("[data-share-collection]")
            .set_disabled(state.busy);
        self.el::<HtmlInputElement>("[data-share-collection-title]")
            .set_disabled(state.busy);
        self.el::<HtmlTextAreaElement>("[data-share-bookmark-note]")
            .set_disabled(state.busy);
        self.visible("[data-share-saved-collection]", saved);
        if let Some(id) = &state.saved {
            self.el::<HtmlAnchorElement>("[data-share-saved-collection]")
                .set_href(&format!(
                    "workspace.html?tab=collections&collection={}",
                    escape(id)
                ));
        }
    }

    fn existing_note<'a>(&self, state: &'a State) -> Option<&'a str> {
        let reading = match &self.address {
            Address::Private(id) => id.as_str(),
            Address::Public(_) => state.reading.as_ref()?.id.as_str(),
        };
        state
            .collections
            .iter()
            .find(|item| item.id == state.selected)?
            .note(reading)
    }

    fn draw_selection(&self, state: &State) {
        let create = state.selected == "new" || state.collections.is_empty();
        self.visible("#share-collection-name", create);
        self.el::<HtmlInputElement>("[data-share-collection-title]")
            .set_required(create);
        let existing = self.existing_note(state);
        self.visible("[data-share-existing-bookmark]", existing.is_some());
        let note = state
            .drafts
            .get(&state.selected)
            .map(String::as_str)
            .or(existing);
        self.el::<HtmlTextAreaElement>("[data-share-bookmark-note]")
            .set_value(note.unwrap_or_default());
    }

    fn draw_collections(&self, state: &State) {
        let select: HtmlSelectElement = self.el("[data-share-collection]");
        select.set_text_content(None);
        let new_label = self.label("新建资料夹", "New collection");
        for (id, title) in state
            .collections
            .iter()
            .map(|item| (&*item.id, &*item.title))
            .chain(std::iter::once(("new", new_label)))
        {
            let option: HtmlOptionElement = self
                .view
                .doc
                .create_element("option")
                .unwrap()
                .unchecked_into();
            option.set_value(id);
            option.set_text(title);
            let _ = select.append_child(&option);
        }
        select.set_value(&state.selected);
        self.visible("#share-collection-choice", !state.collections.is_empty());
        self.draw_selection(state);
    }

    fn start(&self) -> bool {
        let mut state = self.state.borrow_mut();
        if state.busy {
            return false;
        }
        state.busy = true;
        state.error = None;
        self.draw(&state);
        true
    }

    fn finish(&self, result: Result<(), Failure>) {
        let mut state = self.state.borrow_mut();
        state.busy = false;
        state.error = result.err().map(|failure| match failure {
            Failure::Network => self
                .label(
                    "暂时无法连接服务，请重试。",
                    "Could not connect to the service. Please retry.",
                )
                .to_owned(),
            Failure::Message(message) => translated(&self.view.localize_error, &message, &[]),
            Failure::Unexpected => self
                .label(
                    "操作未完成，请重试。",
                    "The action did not finish. Please retry.",
                )
                .to_owned(),
        });
        self.draw(&state);
    }

    async fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        write: Option<(&str, &Value)>,
    ) -> Result<T, Failure> {
        let options = RequestInit::new();
        let headers = Headers::new()?;
        headers.set("Accept", "application/json")?;
        if let Some((csrf, body)) = write {
            options.set_method("POST");
            options.set_body(&JsValue::from_str(&body.to_string()));
            headers.set("Content-Type", "application/json")?;
            headers.set("X-CSRF-Token", csrf)?;
        }
        options.set_headers_headers(&headers);
        options.set_credentials(RequestCredentials::SameOrigin);
        options.set_cache(RequestCache::NoStore);
        let response: Response =
            JsFuture::from(self.view.window.fetch_with_str_and_init(path, &options))
                .await
                .map_err(|_| Failure::Network)?
                .dyn_into()?;
        let text = JsFuture::from(response.text()?)
            .await
            .map_err(|_| Failure::Network)?
            .as_string()
            .ok_or(Failure::Unexpected)?;
        if response.ok() {
            serde_json::from_str(&text).map_err(|_| Failure::Unexpected)
        } else {
            let body = serde_json::from_str::<Value>(&text).unwrap_or_default();
            Err(body["error"]
                .as_str()
                .filter(|text| !text.is_empty())
                .map_or(Failure::Unexpected, |message| {
                    Failure::Message(message.to_owned())
                }))
        }
    }

    async fn begin(&self, action: Action) {
        if !self.start() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            state.mode = Some(action);
            state.login = None;
            state.saved = None;
            self.draw(&state);
        }
        let result = self.read_action(action).await;
        self.finish(result);
    }

    async fn read_action(&self, action: Action) -> Result<(), Failure> {
        let session: Session = self.request("/api/session", None).await?;
        let (token, reading) = match &self.address {
            Address::Public(token) => (Some(token.as_str()), None),
            Address::Private(reading) => (None, Some(reading.as_str())),
        };
        if session.needs_login() {
            let link = share_continuation::login_link(
                &self.view.window,
                token,
                reading,
                action,
                self.language(),
            )?;
            let mut state = self.state.borrow_mut();
            state.login = Some(link);
            state.session = Some(session);
            return Ok(());
        }
        self.state.borrow_mut().session = Some(session);
        if matches!(action, Action::Prepare) {
            return Ok(());
        }
        let result: Collections = self.request("/api/research/collections", None).await?;
        let lookup = self.state.borrow().reading.is_none()
            && result.items.iter().any(|collection| {
                collection
                    .items
                    .iter()
                    .any(|item| item.target.kind == "share")
            });
        if let Some(token) = token.filter(|_| lookup) {
            let crypto = self.view.window.crypto()?;
            let digest = JsFuture::from(
                crypto
                    .subtle()
                    .digest_with_str_and_u8_array("SHA-256", token.as_bytes())?,
            )
            .await?;
            let hex = Uint8Array::new(&digest)
                .to_vec()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            let item: Item<Option<Reading>> = self
                .request(
                    &format!("/api/research/shared-proofs?tokenDigest={hex}"),
                    None,
                )
                .await?;
            self.state.borrow_mut().reading = item.item;
        }
        let mut state = self.state.borrow_mut();
        let id = reading.or_else(|| state.reading.as_ref().map(|reading| reading.id.as_str()));
        if state.selected != "new" {
            state.selected = result
                .items
                .iter()
                .find(|item| item.id == state.selected)
                .or_else(|| {
                    result
                        .items
                        .iter()
                        .find(|item| id.is_some_and(|id| item.note(id).is_some()))
                })
                .or_else(|| result.items.first())
                .map_or_else(|| "new".to_owned(), |item| item.id.clone());
        }
        state.collections = result.items;
        self.draw_collections(&state);
        Ok(())
    }

    async fn reference(&self, csrf: &str) -> Result<(String, String), Failure> {
        if let Some(reading) = self.state.borrow().reading.as_ref() {
            return Ok((reading.id.clone(), reading.digest.clone()));
        }
        let item: Item<Reading> = match &self.address {
            Address::Private(id) => {
                self.request(&format!("/api/research/shared-proofs/{}", escape(id)), None)
                    .await?
            }
            Address::Public(token) => {
                let request_id = {
                    let mut state = self.state.borrow_mut();
                    if state.register_id.is_none() {
                        state.register_id = Some(self.view.window.crypto()?.random_uuid());
                    }
                    state.register_id.clone()
                };
                let body = json!({"token": token, "requestId": request_id});
                self.request("/api/research/shared-proofs", Some((csrf, &body)))
                    .await?
            }
        };
        let identity = (item.item.id.clone(), item.item.digest.clone());
        self.state.borrow_mut().reading = Some(item.item);
        Ok(identity)
    }

    fn authorized_csrf(&self) -> Option<String> {
        self.state
            .borrow()
            .session
            .as_ref()
            .filter(|web| !web.needs_login())
            .map(|web| web.csrf_token.clone())
    }

    async fn save(&self) {
        let Some(csrf) = self.authorized_csrf() else {
            return;
        };
        if self.start() {
            let result = self.save_bookmark(&csrf).await;
            self.finish(result);
        }
    }

    async fn save_bookmark(&self, csrf: &str) -> Result<(), Failure> {
        let (reading, _) = self.reference(csrf).await?;
        let create = {
            let mut state = self.state.borrow_mut();
            if state.selected == "new" || state.collections.is_empty() {
                let title = self
                    .el::<HtmlInputElement>("[data-share-collection-title]")
                    .value();
                Some(state.create.retry_body(
                    &self.view.window,
                    "",
                    json!({"title": title.trim()}),
                )?)
            } else {
                None
            }
        };
        if let Some(body) = create {
            let result: Item<Collection> = self
                .request("/api/research/collections", Some((csrf, &body)))
                .await?;
            let mut state = self.state.borrow_mut();
            let id = result.item.id.clone();
            state.collections.retain(|item| item.id != id);
            state.collections.push(result.item);
            if let Some(note) = state.drafts.remove("new") {
                state.drafts.insert(id.clone(), note);
            }
            state.selected = id;
            self.draw_collections(&state);
        }
        let (id, body) = {
            let mut state = self.state.borrow_mut();
            let id = state.selected.clone();
            let collection = state
                .collections
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| {
                    Failure::Message(
                        self.label(
                            "请重新读取资料夹后选择。",
                            "Reload and choose a collection.",
                        )
                        .to_owned(),
                    )
                })?;
            let mut value = json!({
                "expectedRevision": collection.revision,
                "target": { "kind": "share", "shareId": reading },
            });
            if let Some(note) = state.drafts.get(&id) {
                value["note"] = note.as_str().into();
            }
            let body = state.save.retry_body(&self.view.window, &id, value)?;
            (id, body)
        };
        let result: Item<Collection> = self
            .request(
                &format!("/api/research/collections/{}/items", escape(&id)),
                Some((csrf, &body)),
            )
            .await?;
        let mut state = self.state.borrow_mut();
        state.drafts.remove(&id);
        state.saved = Some(id.clone());
        if let Some(entry) = state.collections.iter_mut().find(|item| item.id == id) {
            *entry = result.item;
        }
        self.draw_selection(&state);
        Ok(())
    }

    async fn prepare(&self) {
        if !self
            .el::<HtmlInputElement>("[data-share-confirm-copy]")
            .checked()
        {
            return;
        }
        let Some(csrf) = self.authorized_csrf() else {
            return;
        };
        if self.start() {
            let result = self.prepare_draft(&csrf).await;
            if result.is_err() {
                self.finish(result);
            }
        }
    }

    async fn prepare_draft(&self, csrf: &str) -> Result<(), Failure> {
        let (id, digest) = self.reference(csrf).await?;
        let request_id = {
            let mut state = self.state.borrow_mut();
            if state.prepare_id.is_none() {
                state.prepare_id = Some(self.view.window.crypto()?.random_uuid());
            }
            state.prepare_id.clone()
        };
        let body = json!({ "requestId": request_id, "expectedDigest": digest, "confirmed": true });
        let result: Item<Preparation> = self
            .request(
                &format!("/api/research/shared-proofs/{}/prepare", escape(&id)),
                Some((csrf, &body)),
            )
            .await?;
        let params = UrlSearchParams::new()?;
        params.set("sharedDraft", &result.item.id);
        params.set("lang", self.language());
        self.view
            .window
            .location()
            .assign(&format!("./?{}", query(&params)))?;
        Ok(())
    }
}

pub(super) fn mount(
    parent: &Page,
    address: &Address,
    share: &Share,
) -> Result<ReceiverPage, JsValue> {
    let template = parent
        .el("share-receiver-template")
        .unchecked_into::<HtmlTemplateElement>();
    let host = parent.el("share-receiver-host");
    host.append_child(&template.content().clone_node_with_deep(true)?)?;
    let receiver = Rc::new(Receiver {
        view: View {
            window: parent.window.clone(),
            doc: parent.doc.clone(),
            english: parent.english,
            localize_error: parent.localize_error.clone(),
        },
        address: address.clone(),
        state: RefCell::default(),
    });
    receiver.initialize(parent, share)?;
    receiver.draw(&receiver.state.borrow());
    receiver.draw_collections(&receiver.state.borrow());
    let click = Listener::new(host.clone().into(), "click", {
        let receiver = receiver.clone();
        move |event| {
            let Some(button) = event
                .target()
                .and_then(|item| item.dyn_into::<Element>().ok())
                .and_then(|item| item.closest("button").ok().flatten())
            else {
                return;
            };
            let receiver = receiver.clone();
            if button.has_attribute("data-share-bookmark")
                || button.id() == "share-refresh-collections"
            {
                spawn_local(async move { receiver.begin(Action::Bookmark).await });
            } else if button.has_attribute("data-share-prepare") {
                spawn_local(async move { receiver.begin(Action::Prepare).await });
            } else if button.has_attribute("data-share-confirm-prepare") {
                spawn_local(async move { receiver.prepare().await });
            }
        }
    })?;
    let submit = Listener::new(
        receiver.el::<HtmlElement>("#share-bookmark-form").into(),
        "submit",
        {
            let receiver = receiver.clone();
            move |event| {
                event.prevent_default();
                let receiver = receiver.clone();
                spawn_local(async move { receiver.save().await });
            }
        },
    )?;
    let change = Listener::new(host.into(), "change", {
        let receiver = receiver.clone();
        move |event| {
            let Some(field) = event
                .target()
                .and_then(|item| item.dyn_into::<Element>().ok())
            else {
                return;
            };
            let mut state = receiver.state.borrow_mut();
            if field.has_attribute("data-share-collection") {
                state.selected = field.unchecked_into::<HtmlSelectElement>().value();
                state.saved = None;
                receiver.draw_selection(&state);
            }
            receiver.draw(&state);
        }
    })?;
    let input = Listener::new(
        receiver
            .el::<HtmlTextAreaElement>("[data-share-bookmark-note]")
            .into(),
        "input",
        {
            let receiver = receiver.clone();
            move |event| {
                let Some(note) = event
                    .target()
                    .and_then(|item| item.dyn_into::<HtmlTextAreaElement>().ok())
                else {
                    return;
                };
                let mut state = receiver.state.borrow_mut();
                let selected = state.selected.clone();
                state.drafts.insert(selected, note.value());
                state.saved = None;
                receiver.draw(&state);
            }
        },
    )?;
    if let Some(action) = UrlSearchParams::new_with_str(&parent.window.location().search()?)?
        .get("action")
        .as_deref()
        .and_then(Action::parse)
    {
        spawn_local(async move { receiver.begin(action).await });
    }
    Ok(ReceiverPage {
        _click: click,
        _submit: submit,
        _change: change,
        _input: input,
    })
}
