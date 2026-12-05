use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::text,
    research_library_release::render_library_preview,
    research_mutation::{ResearchMutation, ResearchMutationRequest},
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Function, JSON, Object, encode_uri_component};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, AbortSignal, Element, HtmlButtonElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, HtmlTextAreaElement, RequestInit,
};

pub(crate) fn asset_endpoint(id: &str) -> String {
    format!(
        "/api/research/library/{}",
        String::from(encode_uri_component(id))
    )
}

pub(crate) fn error_text(english: bool, cause: &JsValue) -> String {
    if field(cause, "name") == "AbortError" {
        return text(
            english,
            "登录状态已更新，请重试。当前输入已保留。",
            "Your sign-in was renewed. Please retry. Your input is preserved.",
        )
        .into();
    }
    field(cause, "message").as_string().unwrap_or_else(|| {
        text(
            english,
            "请求失败，请重试。",
            "Request failed. Please retry.",
        )
        .into()
    })
}

pub(crate) fn notice(node: &HtmlElement, message: Option<&str>) {
    node.set_text_content(message);
    node.set_hidden(message.is_none());
}

pub(crate) async fn send(
    transport: ResearchTransport,
    packet: ResearchMutationRequest,
    signal: &AbortSignal,
) -> Result<JsValue, JsValue> {
    let options = RequestInit::new();
    options.set_method(&packet.method);
    options.set_body_opt_str(Some(&packet.body));
    options.set_signal(Some(signal));
    transport
        .request(packet.url, options.unchecked_into())
        .await
}

pub(crate) fn http_status(cause: &JsValue) -> Option<u16> {
    field(cause, "status").as_f64().map(|status| status as u16)
}

#[derive(Clone, PartialEq, Eq)]
struct Preview {
    revision: u32,
    digest: String,
}

#[derive(PartialEq, Eq)]
struct Reviewed {
    preview: Preview,
    version: String,
    license: String,
    visibility: String,
    notes: String,
}

struct PublishView {
    english: bool,
    endpoint: String,
    revision: Cell<u32>,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    lifetime: AbortController,
    completion: Function,
    mutation: RefCell<ResearchMutation>,
    sending: Cell<bool>,
    reading: Cell<bool>,
    preview: RefCell<Option<Preview>>,
    reviewed: RefCell<Option<Reviewed>>,
    version: HtmlInputElement,
    license: HtmlInputElement,
    visibility: HtmlSelectElement,
    notes: HtmlTextAreaElement,
    check: HtmlInputElement,
    preview_button: HtmlButtonElement,
    preview_busy: HtmlElement,
    preview_error: HtmlElement,
    preview_host: Element,
    submit: HtmlButtonElement,
    retry: HtmlButtonElement,
    error: HtmlElement,
    saved: HtmlElement,
}

impl PublishView {
    fn current(&self) -> Option<Reviewed> {
        if self.reading.get() {
            return None;
        }
        let preview = self
            .preview
            .borrow()
            .clone()
            .filter(|preview| preview.revision == self.revision.get())?;
        Some(Reviewed {
            preview,
            version: self.version.value(),
            license: self.license.value(),
            visibility: self.visibility.value(),
            notes: self.notes.value(),
        })
    }

    fn controls(&self) {
        let current = self.current();
        let confirmed = current.is_some() && current == *self.reviewed.borrow();
        let sending = self.sending.get();
        self.check.set_checked(confirmed);
        self.check.set_disabled(sending || current.is_none());
        self.preview_button
            .set_disabled(sending || self.reading.get());
        self.preview_busy.set_hidden(!self.reading.get());
        self.retry.set_hidden(!self.mutation.borrow().can_retry());
        self.submit.set_disabled(sending || !confirmed);
        self.submit.set_text_content(Some(if sending {
            text(self.english, "正在提交…", "Submitting…")
        } else {
            text(self.english, "发布并检查", "Publish and validate")
        }));
    }

    fn read(self: &Rc<Self>) {
        if self.sending.get() || self.reading.replace(true) {
            return;
        }
        self.reviewed.take();
        self.preview.take();
        self.preview_host.set_inner_html("");
        notice(&self.preview_error, None);
        self.controls();
        let url = format!("{}/preview?revision={}", self.endpoint, self.revision.get());
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = transport.request(url, options.unchecked_into()).await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.reading.set(false);
            let result = result.and_then(|response| {
                let item = field(&response, "item");
                render_library_preview(&view.preview_host, &view.prose, view.english, &item)?;
                if let Some(digest) = field(&item, "previewDigest")
                    .as_string()
                    .filter(|digest| !digest.is_empty())
                    && let Some(revision) = field(&item, "revision").as_f64()
                {
                    view.preview.replace(Some(Preview {
                        revision: revision as u32,
                        digest,
                    }));
                }
                Ok(())
            });
            if let Err(cause) = result {
                notice(&view.preview_error, Some(&error_text(view.english, &cause)));
            }
            view.controls();
        });
    }

    fn publish(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.sending.get() {
            return Ok(());
        }
        let Some(input) = self.current() else {
            return Ok(());
        };
        if self.reviewed.borrow().as_ref() != Some(&input) {
            return Ok(());
        }
        self.reviewed.take();
        let body: Object = JSON::parse(
            &json!({
                "expectedRevision": input.preview.revision,
                "previewDigest": input.preview.digest,
                "version": input.version,
                "license": input.license.trim(),
                "visibility": input.visibility,
                "releaseNotes": input.notes,
            })
            .to_string(),
        )?
        .unchecked_into();
        let packet = self.mutation.borrow_mut().begin(
            "POST".into(),
            format!("{}/publish", self.endpoint),
            &body,
        )?;
        if let Some(packet) = packet {
            self.send(packet);
        }
        Ok(())
    }

    fn retry(self: &Rc<Self>) {
        let packet = self.mutation.borrow_mut().retry();
        if let Some(packet) = packet {
            self.send(packet);
        }
    }

    fn send(self: &Rc<Self>, packet: ResearchMutationRequest) {
        self.sending.set(true);
        notice(&self.error, None);
        notice(&self.saved, None);
        self.controls();
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = send(transport, packet, &signal).await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.sending.set(false);
            view.mutation
                .borrow_mut()
                .finish(result.is_ok(), result.as_ref().err().and_then(http_status));
            match result {
                Ok(response) => {
                    notice(&view.saved, Some(text(view.english, "已保存。", "Saved.")));
                    let _ = view
                        .completion
                        .call1(&JsValue::UNDEFINED, &field(&response, "item"));
                }
                Err(cause) => notice(&view.error, Some(&error_text(view.english, &cause))),
            }
            view.controls();
        });
    }
}

#[wasm_bindgen]
pub struct ResearchLibraryPublish {
    view: Rc<PublishView>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchLibraryPublish {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        id: &str,
        revision: u32,
        next_version: String,
        completion: Function,
    ) -> Result<Self, JsValue> {
        let label = |zh: &'static str, en: &'static str| text(english, zh, en);
        root.set_inner_html(&format!(
            r#"<form class="research-form">
            <button type="button" class="button" data-preview>{}</button>
            <p class="research-error" role="alert" data-preview-error hidden></p>
            <p class="research-status" role="status" data-preview-busy hidden>{}</p>
            <div data-preview-content style="display:contents"></div>
            <div class="research-form-row">
                <label class="research-field"><span>{}</span><input name="version" required placeholder="v1"></label>
                <label class="research-field"><span>{}</span><input name="license" required placeholder="MIT / Apache-2.0 / CC-BY-4.0"></label>
            </div>
            <label class="research-field"><span>{}</span><textarea name="releaseNotes" rows="3" maxlength="4000"></textarea></label>
            <label>{}<select name="visibility"><option value="private">{}</option><option value="public">{}</option></select></label>
            <label class="research-check"><input type="checkbox">{}</label>
            <p class="research-error" role="alert" data-error hidden></p>
            <p class="research-status" role="status" data-saved hidden></p>
            <button class="button" type="button" data-retry hidden>{}</button>
            <button class="button" type="submit"></button>
            </form>"#,
            label("预览将公开的内容", "Preview release contents"),
            label("正在准备完整内容与依赖…", "Preparing contents and dependencies…"),
            label("版本号", "Version"),
            label("许可证", "License"),
            label("此版本的更新说明（可选）", "Release notes (optional)"),
            label("发布范围", "Release visibility"),
            label("仅自己使用", "Private"),
            label("公开分享", "Public"),
            label("我已审阅保存的草稿及发布范围", "I reviewed the saved draft and release visibility"),
            label("恢复上次已审阅的发布", "Recover the previously reviewed publication"),
        ));
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = root.owner_document().ok_or("Missing document")?;
        let view = Rc::new(PublishView {
            english,
            endpoint: asset_endpoint(id),
            revision: Cell::new(revision),
            transport: transport.clone(),
            prose: Prose::workbench(window, document)?,
            lifetime: AbortController::new()?,
            completion,
            mutation: RefCell::default(),
            sending: Cell::new(false),
            reading: Cell::new(false),
            preview: RefCell::default(),
            reviewed: RefCell::default(),
            version: element(&root, "[name=version]")?.unchecked_into(),
            license: element(&root, "[name=license]")?.unchecked_into(),
            visibility: element(&root, "[name=visibility]")?.unchecked_into(),
            notes: element(&root, "[name=releaseNotes]")?.unchecked_into(),
            check: element(&root, "[type=checkbox]")?.unchecked_into(),
            preview_button: element(&root, "[data-preview]")?.unchecked_into(),
            preview_busy: element(&root, "[data-preview-busy]")?.unchecked_into(),
            preview_error: element(&root, "[data-preview-error]")?.unchecked_into(),
            preview_host: element(&root, "[data-preview-content]")?,
            submit: element(&root, "[type=submit]")?.unchecked_into(),
            retry: element(&root, "[data-retry]")?.unchecked_into(),
            error: element(&root, "[data-error]")?.unchecked_into(),
            saved: element(&root, "[data-saved]")?.unchecked_into(),
        });
        view.version.set_value(&next_version);
        view.controls();
        let form = element(&root, "form")?;
        let read = view.clone();
        let retry = view.clone();
        let publish = view.clone();
        let confirm = view.clone();
        let changed = view.clone();
        let listeners = vec![
            Listener::new(
                view.preview_button.clone().unchecked_into(),
                "click",
                move |_| read.read(),
            )?,
            Listener::new(view.retry.clone().unchecked_into(), "click", move |_| {
                retry.retry()
            })?,
            Listener::new(view.check.clone().unchecked_into(), "change", move |_| {
                confirm
                    .reviewed
                    .replace(confirm.check.checked().then(|| confirm.current()).flatten());
                confirm.controls();
            })?,
            Listener::new(form.clone().unchecked_into(), "input", move |event| {
                if event.target().as_ref() != Some(changed.check.unchecked_ref()) {
                    changed.controls();
                }
            })?,
            Listener::new(view.visibility.clone().unchecked_into(), "change", {
                let view = view.clone();
                move |_| view.controls()
            })?,
            Listener::new(form.unchecked_into(), "submit", move |event| {
                event.prevent_default();
                if let Err(cause) = publish.publish() {
                    notice(&publish.error, Some(&error_text(publish.english, &cause)));
                    publish.controls();
                }
            })?,
        ];
        Ok(Self {
            view,
            _listeners: listeners,
        })
    }

    pub fn update(&self, revision: u32) {
        self.view.revision.set(revision);
        self.view.controls();
    }
}

impl Drop for ResearchLibraryPublish {
    fn drop(&mut self) {
        self.view.lifetime.abort();
    }
}

struct WithdrawView {
    english: bool,
    endpoint: String,
    revision: Cell<u32>,
    withdrawn: Cell<bool>,
    sending: Cell<bool>,
    transport: ResearchTransport,
    lifetime: AbortController,
    mutation: RefCell<ResearchMutation>,
    refresh: Function,
    button: HtmlButtonElement,
    error: HtmlElement,
    saved: HtmlElement,
}

impl WithdrawView {
    fn controls(&self) {
        self.button
            .set_disabled(self.sending.get() || self.withdrawn.get());
    }

    fn withdraw(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.sending.get() || self.withdrawn.get() {
            return Ok(());
        }
        let body: Object = JSON::parse(
            &json!({
                "expectedRevision": self.revision.get()
            })
            .to_string(),
        )?
        .unchecked_into();
        let Some(packet) =
            self.mutation
                .borrow_mut()
                .begin("POST".into(), self.endpoint.clone(), &body)?
        else {
            return Ok(());
        };
        self.sending.set(true);
        notice(&self.saved, None);
        notice(&self.error, None);
        self.controls();
        let signal = self.lifetime.signal();
        let transport = self.transport.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = send(transport, packet, &signal).await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.sending.set(false);
            view.mutation
                .borrow_mut()
                .finish(result.is_ok(), result.as_ref().err().and_then(http_status));
            match result {
                Ok(_) => {
                    view.withdrawn.set(true);
                    notice(&view.saved, Some(text(view.english, "已保存。", "Saved.")));
                    let _ = view.refresh.call0(&JsValue::UNDEFINED);
                }
                Err(cause) => notice(&view.error, Some(&error_text(view.english, &cause))),
            }
            view.controls();
        });
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchLibraryWithdraw {
    view: Rc<WithdrawView>,
    _listener: Listener,
}

#[wasm_bindgen]
impl ResearchLibraryWithdraw {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        id: &str,
        version: &str,
        revision: u32,
        withdrawn: bool,
        refresh: Function,
    ) -> Result<Self, JsValue> {
        let label = |zh: &'static str, en: &'static str| text(english, zh, en);
        root.set_inner_html(&format!(
            r#"<summary>{}</summary>
            <p class="research-field-note">{}</p>
            <p class="research-error" role="alert" hidden></p>
            <p class="research-status" role="status" hidden></p>
            <button type="button" class="button button-danger">{}</button>"#,
            label("撤回此版本", "Withdraw this version"),
            label(
                "撤回后停止新的公开发现和下载；已经固定到其他研究的副本仍保留。",
                "Withdrawal stops new public discovery and downloads. Copies already frozen into research remain available there.",
            ),
            label("撤回版本", "Withdraw release"),
        ));
        let view = Rc::new(WithdrawView {
            english,
            endpoint: format!(
                "{}/releases/{}/withdraw",
                asset_endpoint(id),
                String::from(encode_uri_component(version))
            ),
            revision: Cell::new(revision),
            withdrawn: Cell::new(withdrawn),
            sending: Cell::new(false),
            transport: transport.clone(),
            lifetime: AbortController::new()?,
            mutation: RefCell::default(),
            refresh,
            button: element(&root, "button")?.unchecked_into(),
            error: element(&root, "[role=alert]")?.unchecked_into(),
            saved: element(&root, "[role=status]")?.unchecked_into(),
        });
        view.controls();
        let on_click = view.clone();
        let listener = Listener::new(view.button.clone().unchecked_into(), "click", move |_| {
            if let Err(cause) = on_click.withdraw() {
                notice(&on_click.error, Some(&error_text(on_click.english, &cause)));
            }
        })?;
        Ok(Self {
            view,
            _listener: listener,
        })
    }

    pub fn update(&self, revision: u32, withdrawn: bool) {
        self.view.revision.set(revision);
        self.view
            .withdrawn
            .set(self.view.withdrawn.get() || withdrawn);
        self.view.controls();
    }
}

impl Drop for ResearchLibraryWithdraw {
    fn drop(&mut self) {
        self.view.lifetime.abort();
    }
}
