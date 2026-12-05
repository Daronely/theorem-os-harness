use crate::share_continuation::{self, Action, public_token, reading_id};
use crate::{
    archive_chrome::render_archive_icons,
    archive_page::prose::Prose,
    browser::Listener,
    workbench_messages::{english, localize, localize_text, translate},
    workbench_presentation::{Locale, localize_document},
};
use js_sys::Array;
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use theoremos_lean_source as lean_source;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Blob, BlobPropertyBag, Document, Element, FocusOptions, Headers, HtmlAnchorElement,
    HtmlElement, RequestCache, RequestCredentials, RequestInit, Response, ScrollBehavior,
    ScrollIntoViewOptions, ScrollLogicalPosition, Url, UrlSearchParams, Window,
};

mod facts;
mod reading;
mod receiver;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Share {
    title: String,
    task: String,
    source: String,
    proof: String,
    environment: String,
    model: String,
    effort: String,
    workers: u64,
    created_at: String,
    finished_at: Option<String>,
    shared_at: String,
    formalization: Option<Formalization>,
    checks: Vec<Check>,
    metrics: Vec<Fact>,
    identity: Vec<Fact>,
    reading: Option<reading::Reading>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Formalization {
    original: String,
    confirmation: Option<String>,
    review_mode: Option<String>,
    review: Option<Review>,
}

#[derive(Deserialize)]
struct Review {
    backtranslation: Option<Backtranslation>,
    correspondences: Vec<Correspondence>,
}

#[derive(Deserialize)]
struct Backtranslation {
    mathematics: String,
    assumptions: Vec<String>,
    definitions: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Correspondence {
    relation: String,
    original: String,
    lean_text: String,
    explanations: Vec<String>,
}

#[derive(Deserialize)]
struct Check {
    label: String,
    status: String,
    tone: String,
    method: Option<String>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    status: String,
    tone: String,
}

#[derive(Deserialize)]
struct Fact {
    label: String,
    value: String,
}

#[derive(Clone)]
enum Address {
    Public(String),
    Private(String),
}

fn address(hash: &str, query: &UrlSearchParams) -> Option<Address> {
    let token = hash.strip_prefix('#').unwrap_or(hash);
    if token.is_empty() {
        let reading = query.get("reading")?;
        if reading_id(&reading) {
            return Some(Address::Private(reading));
        }
    } else if public_token(token) {
        return Some(Address::Public(token.to_owned()));
    }
    None
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Source {
    #[default]
    Proof,
    Original,
}

impl Source {
    fn text(self, share: &Share) -> &str {
        match self {
            Self::Proof => &share.proof,
            Self::Original => &share.source,
        }
    }

    fn view(self) -> &'static str {
        match self {
            Self::Proof => "proof",
            Self::Original => "source",
        }
    }
}

#[wasm_bindgen]
pub struct SharePage {
    _click: Listener,
    _hash: Listener,
    _locale: Listener,
}

struct Page {
    window: Window,
    doc: Document,
    english: bool,
    prose: Rc<Prose>,
    snapshot: RefCell<Option<Rc<Share>>>,
    reading: RefCell<Option<reading::ReadingPage>>,
    receiver: RefCell<Option<receiver::ReceiverPage>>,
    source: Cell<Source>,
    toast_sequence: Cell<u32>,
}

enum LoadError {
    Network,
    Missing(Option<String>),
    BadAddress,
    Session,
    SignIn(String),
}

impl Page {
    fn el(&self, id: &str) -> HtmlElement {
        self.doc.get_element_by_id(id).unwrap().unchecked_into()
    }

    fn create<T: JsCast>(&self, tag: &str) -> T {
        self.doc.create_element(tag).unwrap().unchecked_into()
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translate(self.english, key, args)
    }

    fn label(&self, zh: &str, en: &str) -> String {
        if self.english { en } else { zh }.to_owned()
    }

    fn append<T: AsRef<web_sys::Node>>(&self, parent: &HtmlElement, item: &T) {
        let _ = parent.append_child(item.as_ref());
    }

    fn tagged(&self, tag: &str, class: &str, text: &str) -> HtmlElement {
        let node: HtmlElement = self.create(tag);
        if !class.is_empty() {
            node.set_class_name(class);
        }
        node.set_text_content(Some(text));
        node
    }

    fn prose(&self, node: &HtmlElement, text: &str) -> Result<(), JsValue> {
        self.prose.render_route(node, text, false)
    }

    fn show_code(&self, share: &Share) -> Result<(), JsValue> {
        let source = self.source.get();
        self.draw_code(source.text(share))?;
        let buttons = self.doc.query_selector_all("[data-share-view]")?;
        for index in 0..buttons.length() {
            let Some(button) = buttons
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            let active = button.get_attribute("data-share-view").as_deref() == Some(source.view());
            button.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
        }
        Ok(())
    }

    fn draw_code(&self, text: &str) -> Result<(), JsValue> {
        let fragment = self.doc.create_document_fragment();
        let mut line_count = 0;
        for line in lean_source::lines(text) {
            let row = self.tagged("span", "lean-line", "");
            for segment in line.segments {
                if let Some(kind) = segment.kind {
                    let span = self.tagged("span", &format!("lean-{}", kind.label()), segment.text);
                    row.append_child(&span)?;
                } else {
                    row.append_child(&self.doc.create_text_node(segment.text))?;
                }
            }
            fragment.append_child(&row)?;
            if line.terminated {
                fragment.append_child(&self.doc.create_text_node("\n"))?;
            }
            line_count += 1;
        }
        let code = self.el("share-code");
        code.set_text_content(None);
        code.append_child(&fragment)?;
        let numbers = (1..=line_count)
            .map(|line| line.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        self.el("share-line-numbers")
            .set_text_content(Some(&numbers));
        Ok(())
    }

    fn show(&self, raw: Value, address: &Address) -> Result<(), JsValue> {
        let share: Share = serde_json::from_value(raw).map_err(|_| JsValue::UNDEFINED)?;
        let share = Rc::new(share);
        self.doc.set_title(&format!("{} · TheoremOS", share.title));
        self.prose(&self.el("share-title"), &share.title)?;
        self.prose(
            &self.el("share-task"),
            share
                .formalization
                .as_ref()
                .map_or(&share.task, |record| &record.original),
        )?;
        self.el("share-verdict")
            .set_text_content(Some(&self.t("Lean 陈述证明通过", &[])));
        if let Some(form) = &share.formalization {
            self.el("share-task-heading")
                .set_text_content(Some(&self.t("自然语言原题", &[])));
            self.show_confirmation(form);
            if let Some(review) = form.review.as_ref()
                && let Some(back) = &review.backtranslation
            {
                self.show_review(review, back)?;
            }
        } else {
            self.el("share-confirmation").set_text_content(Some(&self.t(
                "此分享仅包含 Lean 陈述与证明，未提供自然语言原题的确认记录。",
                &[],
            )));
        }
        self.show_facts(&share)?;
        self.show_checks(&share);
        let identity = self.el("share-identity");
        for fact in &share.identity {
            let row = self.tagged("div", "", "");
            self.append(
                &row,
                &self.tagged("dt", "", &localize_text(self.english, &fact.label)),
            );
            self.append(&row, &self.tagged("dd", "mono", &fact.value));
            self.append(&identity, &row);
        }
        self.el("share-credentials")
            .set_hidden(share.identity.is_empty());
        *self.reading.borrow_mut() = Some(reading::mount(self, share.clone(), address)?);
        self.show_code(&share)?;
        *self.receiver.borrow_mut() = Some(receiver::mount(self, address, &share)?);
        *self.snapshot.borrow_mut() = Some(share);
        self.el("share-loading").set_hidden(true);
        self.el("share-content").set_hidden(false);
        Ok(())
    }

    fn show_review(&self, review: &Review, back: &Backtranslation) -> Result<(), JsValue> {
        self.el("share-review").set_hidden(false);
        let text = std::iter::once(&back.mathematics)
            .chain(&back.assumptions)
            .chain(&back.definitions)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n\n");
        self.prose(&self.el("share-backtranslation"), &text)?;
        let list = self.el("share-correspondences");
        for item in &review.correspondences {
            let row = self.tagged("article", "", "");
            let relation = match item.relation.as_str() {
                "direct" => self.t("直接对应", &[]),
                "equivalent" => self.t("等价表达", &[]),
                "unresolved" => self.t("待核对", &[]),
                "mismatch" => self.t("不一致", &[]),
                _ => String::new(),
            };
            self.append(&row, &self.tagged("strong", "", &relation));
            let original = self.tagged("blockquote", "", "");
            original.set_attribute("translate", "no")?;
            self.prose(&original, &item.original)?;
            self.append(&row, &original);
            let lean = self.tagged("pre", "", &item.lean_text);
            lean.set_attribute("translate", "no")?;
            self.append(&row, &lean);
            for text in &item.explanations {
                let explanation = self.tagged("p", "", "");
                explanation.set_attribute("translate", "no")?;
                self.prose(&explanation, text)?;
                self.append(&row, &explanation);
            }
            self.append(&list, &row);
        }
        Ok(())
    }

    fn show_checks(&self, share: &Share) {
        let list = self.el("share-checks");
        let localize = |text: &str| localize_text(self.english, text).into_owned();
        for check in &share.checks {
            let row = self.tagged("li", "", "");
            let heading = self.tagged("div", "share-check-heading", "");
            self.append(
                &heading,
                &self.tagged("strong", "", &localize(&check.label)),
            );
            self.append(
                &heading,
                &self.tagged(
                    "span",
                    &format!("badge {}", check.tone),
                    &localize(&check.status),
                ),
            );
            self.append(&row, &heading);
            if let Some(method) = check.method.as_ref().filter(|method| !method.is_empty()) {
                let label = self.t("方式：{0}", &[&localize(method)]);
                self.append(&row, &self.tagged("p", "share-check-method", &label));
            }
            if !check.targets.is_empty() {
                let targets = self.tagged("ul", "share-targets", "");
                for target in &check.targets {
                    let item = self.tagged("li", "", "");
                    self.append(&item, &self.tagged("code", "", &target.name));
                    self.append(
                        &item,
                        &self.tagged(
                            "span",
                            &format!("share-target-status {}", target.tone),
                            &localize(&target.status),
                        ),
                    );
                    self.append(&targets, &item);
                }
                self.append(&row, &targets);
            }
            self.append(&list, &row);
        }
    }

    async fn read(
        &self,
        path: &str,
        credentials: RequestCredentials,
    ) -> Result<(u16, Value), LoadError> {
        let options = RequestInit::new();
        let headers = Headers::new().map_err(|_| LoadError::Network)?;
        let _ = headers.set("Accept", "application/json");
        options.set_headers_headers(&headers);
        options.set_credentials(credentials);
        options.set_cache(RequestCache::NoStore);
        let response: Response =
            JsFuture::from(self.window.fetch_with_str_and_init(path, &options))
                .await
                .map_err(|_| LoadError::Network)?
                .dyn_into()
                .map_err(|_| LoadError::Network)?;
        let body = JsFuture::from(response.text().map_err(|_| LoadError::Network)?)
            .await
            .map_err(|_| LoadError::Network)?
            .as_string()
            .unwrap_or_default();
        Ok((
            response.status(),
            serde_json::from_str(&body).unwrap_or(Value::Null),
        ))
    }

    async fn load(&self) -> Result<(), LoadError> {
        let loc = self.window.location();
        let query = UrlSearchParams::new_with_str(&loc.search().unwrap_or_default())
            .map_err(|_| LoadError::BadAddress)?;
        let address =
            address(&loc.hash().unwrap_or_default(), &query).ok_or(LoadError::BadAddress)?;
        let payload = match &address {
            Address::Public(token) => {
                // Public capabilities never need an account or a session cookie.
                let (status, mut body) = self
                    .read(&format!("/api/share/{token}"), RequestCredentials::Omit)
                    .await?;
                if status == 404 {
                    return Err(LoadError::Missing(None));
                }
                if !(200..300).contains(&status) || body["share"].is_null() {
                    let text = body["error"]
                        .as_str()
                        .map(|error| localize(self.english, error).into_owned())
                        .unwrap_or_else(|| self.t("暂时无法读取分享内容，请稍后重试。", &[]));
                    return Err(LoadError::Missing(Some(text)));
                }
                body["share"].take()
            }
            Address::Private(reading) => {
                let (status, session) = self
                    .read("/api/session", RequestCredentials::SameOrigin)
                    .await?;
                if !(200..300).contains(&status) || session["auth"].is_null() {
                    return Err(LoadError::Session);
                }
                if session["auth"] == "email"
                    && (session["account"].is_null() || session["termsRequired"] == true)
                {
                    let action = query
                        .get("action")
                        .as_deref()
                        .and_then(Action::parse)
                        .unwrap_or(Action::Bookmark);
                    let link = share_continuation::login_link(
                        &self.window,
                        None,
                        Some(reading),
                        action,
                        if self.english { "en" } else { "zh" },
                    )
                    .map_err(|_| LoadError::Session)?;
                    return Err(LoadError::SignIn(link));
                }
                let (status, mut body) = self
                    .read(
                        &format!("/api/research/shared-proofs/{reading}"),
                        RequestCredentials::SameOrigin,
                    )
                    .await?;
                if !(200..300).contains(&status) || body["item"]["share"].is_null() {
                    return Err(LoadError::Missing(
                        body["error"]
                            .as_str()
                            .map(|error| localize(self.english, error).into_owned()),
                    ));
                }
                body["item"]["share"].take()
            }
        };
        self.show(payload, &address).map_err(|_| {
            LoadError::Missing(Some(self.t("暂时无法读取分享内容，请稍后重试。", &[])))
        })
    }

    fn missing(&self, error: LoadError) {
        let mut link = None;
        let message = match error {
            LoadError::Missing(text) => text,
            LoadError::Network => Some(self.t("暂时无法连接服务，请稍后重试。", &[])),
            LoadError::BadAddress => Some(self.t("链接不完整，请向分享者重新获取。", &[])),
            LoadError::Session => Some(self.label(
                "暂时无法读取登录状态，请稍后重试。",
                "Could not read your sign-in status. Please retry.",
            )),
            LoadError::SignIn(href) => {
                link = Some(href);
                Some(self.label(
                    "请登录收藏这份分享的账号后继续。",
                    "Sign in to the account that saved this proof.",
                ))
            }
        };
        self.el("share-loading").set_hidden(true);
        if let Some(message) = message {
            self.el("share-missing-text")
                .set_text_content(Some(&message));
        }
        let missing = self.el("share-missing");
        if let Some(href) = link {
            let anchor = self.tagged(
                "a",
                "button",
                &self.label("登录并继续", "Sign in and continue"),
            );
            let _ = anchor.set_attribute("data-share-private-signin", "");
            let _ = anchor.set_attribute("href", &href);
            self.append(&missing, &anchor);
        }
        missing.set_hidden(false);
    }

    fn jump(&self, id: &str) {
        if let Some(target) = self
            .doc
            .get_element_by_id(id)
            .and_then(|target| target.dyn_into::<HtmlElement>().ok())
        {
            let options = ScrollIntoViewOptions::new();
            options.set_block(ScrollLogicalPosition::Start);
            options.set_behavior(ScrollBehavior::Instant);
            target.scroll_into_view_with_scroll_into_view_options(&options);
            let focus = FocusOptions::new();
            focus.set_prevent_scroll(true);
            let _ = target.focus_with_options(&focus);
        }
    }

    async fn copy(self: Rc<Self>, text: String) {
        let clipboard = self.window.navigator().clipboard();
        let copied =
            !clipboard.is_undefined() && JsFuture::from(clipboard.write_text(&text)).await.is_ok();
        self.toast(&if copied {
            self.t("Lean 源码已复制", &[])
        } else {
            self.t("无法访问剪贴板", &[])
        });
    }

    fn toast(self: &Rc<Self>, text: &str) {
        let target = self.el("share-toast");
        target.set_text_content(Some(text));
        target.set_hidden(false);
        let seq = self.toast_sequence.get().wrapping_add(1);
        self.toast_sequence.set(seq);
        let weak = Rc::downgrade(self);
        let hide = Closure::once_into_js(move || {
            if let Some(page) = weak
                .upgrade()
                .filter(|page| page.toast_sequence.get() == seq)
            {
                page.el("share-toast").set_hidden(true);
            }
        });
        let _ = self
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(hide.unchecked_ref(), 3000);
    }

    fn download(&self, share: &Share) -> Result<(), JsValue> {
        let source = self.source.get();
        let text = Array::of1(&source.text(share).into());
        let properties = BlobPropertyBag::new();
        properties.set_type("text/plain;charset=utf-8");
        let blob = Blob::new_with_str_sequence_and_options(&text, &properties)?;
        let suffix = if source == Source::Original {
            "-problem"
        } else {
            ""
        };
        let name = lean_source::outline::file_name(&share.source, suffix);
        let url = Url::create_object_url_with_blob(&blob)?;
        let link: HtmlAnchorElement = self.create("a");
        link.set_href(&url);
        link.set_download(&name);
        if let Some(body) = self.doc.body() {
            self.append(&body, &link);
            link.click();
            link.remove();
        }
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&url);
        });
        self.window
            .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 1000)?;
        Ok(())
    }
}

#[wasm_bindgen]
pub fn mount_share() -> Result<SharePage, JsValue> {
    let window = web_sys::window().ok_or("Missing share window")?;
    let _ = share_continuation::finish(&window);
    let doc = window.document().ok_or("Missing share document")?;
    let query = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &query);
    let in_english = locale == Locale::English;

    let html = doc.document_element().ok_or("Missing document root")?;
    html.set_attribute("lang", locale.html_lang())?;
    if in_english {
        localize_document(&doc, english)?;
    }
    locale.localize_site_links(&doc)?;
    render_archive_icons()?;
    let button: HtmlElement = doc
        .get_element_by_id("locale-switch")
        .ok_or("Missing locale switch")?
        .unchecked_into();
    locale.prepare_switch(&button)?;
    let locale_switch = Listener::new(button.into(), "click", {
        let window = window.clone();
        move |_| {
            let _ = locale.switch(&window);
        }
    })?;
    let prose = Prose::workbench(window.clone(), doc.clone())?;
    let page = Rc::new(Page {
        window: window.clone(),
        doc,
        english: in_english,
        prose,
        snapshot: RefCell::default(),
        reading: RefCell::default(),
        receiver: RefCell::default(),
        source: Cell::default(),
        toast_sequence: Cell::default(),
    });
    // The temporary download anchor lives under body, outside this listener.
    let click = Listener::new(page.el("share-content").into(), "click", {
        let page = page.clone();
        move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("button").ok().flatten())
            else {
                return;
            };
            let snapshot = page.snapshot.borrow();
            let Some(share) = snapshot.as_ref() else {
                return;
            };
            if let Some(id) = button.get_attribute("data-share-jump") {
                page.jump(&id);
            }
            if let Some(view) = button.get_attribute("data-share-view") {
                let source = match view.as_str() {
                    "proof" => Some(Source::Proof),
                    "source" => Some(Source::Original),
                    _ => None,
                };
                if let Some(source) = source {
                    page.source.set(source);
                    let _ = page.show_code(share);
                }
            }
            match button.id().as_str() {
                "share-copy" => {
                    spawn_local(page.clone().copy(page.source.get().text(share).to_owned()))
                }
                "share-download" => {
                    let _ = page.download(share);
                }
                _ => {}
            }
        }
    })?;
    let hash = Listener::new(window.clone().into(), "hashchange", move |_| {
        let _ = window.location().reload();
    })?;
    spawn_local(async move {
        if let Err(error) = page.load().await {
            page.missing(error);
        }
    });
    Ok(SharePage {
        _click: click,
        _hash: hash,
        _locale: locale_switch,
    })
}
