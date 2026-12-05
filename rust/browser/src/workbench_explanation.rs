use crate::{browser::Listener, workbench_messages::translate};
use js_sys::{Array, Error, Function, JSON, Object, Reflect};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Headers, RequestCache, RequestCredentials, RequestInit, Response, UrlSearchParams,
    Window,
};

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(value: &JsValue, name: &str) -> String {
    field(value, name).as_string().unwrap_or_default()
}

fn present(value: &JsValue) -> bool {
    !value.is_null() && !value.is_undefined()
}

fn fields(entries: &[(&str, JsValue)]) -> Object {
    let object = Object::new();
    for (name, value) in entries {
        Reflect::set(&object, &(*name).into(), value).expect("plain object");
    }
    object
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Selection {
    target: String,
    language: String,
}

impl Selection {
    fn from_record(value: &JsValue) -> Self {
        Self {
            target: text(value, "target"),
            language: text(value, "language"),
        }
    }

    fn query(&self) -> String {
        let params = UrlSearchParams::new().expect("valid empty query");
        params.set("target", &self.target);
        params.set("language", &self.language);
        String::from(params.to_string())
    }
}

struct RequestError {
    status: u16,
    message: String,
}

#[derive(Clone, Copy)]
enum Operation {
    Generate,
    Cancel,
    Delete,
}

impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Generate => "generate",
            Self::Cancel => "cancel",
            Self::Delete => "delete",
        }
    }

    fn notice(self) -> &'static str {
        match self {
            Self::Generate => "已开始生成讲解",
            Self::Cancel => "已停止生成",
            Self::Delete => "讲解已删除",
        }
    }
}

struct Page {
    window: Window,
    document: Document,
    run_id: String,
    base: String,
    locale: String,
    has_language: bool,
    csrf: RefCell<String>,
    render: Function,
    selection: RefCell<Selection>,
    records: RefCell<HashMap<Selection, JsValue>>,
    documents: RefCell<HashMap<String, JsValue>>,
    loading: RefCell<HashSet<String>>,
    document_error: RefCell<Option<String>>,
    busy: Cell<bool>,
    revision: Cell<u64>,
    polling: Cell<Option<u64>>,
    closed: Cell<bool>,
    poll_timer: Cell<Option<i32>>,
    tick_timer: Cell<Option<i32>>,
    poll_callback: OnceCell<Closure<dyn Fn()>>,
    tick_callback: OnceCell<Closure<dyn Fn()>>,
}

fn active(value: &JsValue) -> bool {
    matches!(text(value, "status").as_str(), "queued" | "running")
}

impl Page {
    fn t(&self, key: &str) -> String {
        translate(self.locale == "en", key, &[])
    }

    async fn request(
        &self,
        path: &str,
        method: &str,
        body: Option<&Object>,
    ) -> Result<JsValue, RequestError> {
        let network_error = || RequestError {
            status: 0,
            message: self.t("暂时无法连接服务，请稍后重试。"),
        };
        let options = RequestInit::new();
        options.set_method(method);
        options.set_credentials(RequestCredentials::SameOrigin);
        options.set_cache(RequestCache::NoStore);
        let headers = Headers::new().map_err(|_| network_error())?;
        headers
            .set("Accept", "application/json")
            .map_err(|_| network_error())?;
        if method != "GET" {
            headers
                .set("X-CSRF-Token", &self.csrf.borrow())
                .map_err(|_| network_error())?;
        }
        if let Some(body) = body {
            headers
                .set("Content-Type", "application/json")
                .map_err(|_| network_error())?;
            let json = JSON::stringify(body).map_err(|_| network_error())?;
            options.set_body(&json);
        }
        options.set_headers_headers(&headers);
        let response: Response =
            JsFuture::from(self.window.fetch_with_str_and_init(path, &options))
                .await
                .map_err(|_| network_error())?
                .dyn_into()
                .map_err(|_| network_error())?;
        let payload = match response.json() {
            Ok(json) => JsFuture::from(json).await.unwrap_or(JsValue::UNDEFINED),
            Err(_) => JsValue::UNDEFINED,
        };
        if response.ok() {
            return Ok(payload);
        }
        let status = response.status();
        let message = field(&payload, "error").as_string().unwrap_or_else(|| {
            translate(
                self.locale == "en",
                "请求失败 ({0})",
                &[&status.to_string()],
            )
        });
        Err(RequestError { status, message })
    }

    fn current(&self) -> JsValue {
        self.records
            .borrow()
            .get(&self.selection.borrow())
            .cloned()
            .unwrap_or(JsValue::UNDEFINED)
    }

    fn store(&self, selection: Selection, record: JsValue) {
        let document = field(&record, "document");
        if present(&document) {
            self.documents
                .borrow_mut()
                .insert(text(&record, "id"), document);
        }
        let mut records = self.records.borrow_mut();
        if present(&record) {
            records.insert(selection, record);
        } else if let Some(removed) = records.remove(&selection) {
            self.documents.borrow_mut().remove(&text(&removed, "id"));
        }
    }

    fn update(&self, result: JsValue) {
        if self.closed.get() {
            return;
        }
        let record = self.current();
        let document = if field(&record, "status") == "approved" {
            self.documents
                .borrow()
                .get(&text(&record, "id"))
                .cloned()
                .unwrap_or(JsValue::UNDEFINED)
        } else {
            JsValue::UNDEFINED
        };
        let snapshot = fields(&[
            ("explanation", record),
            ("document", document),
            (
                "documentError",
                self.document_error.borrow().as_deref().into(),
            ),
            ("busy", self.busy.get().into()),
            ("result", result),
        ]);
        if let Err(cause) = self.render.call1(&JsValue::UNDEFINED, &snapshot) {
            wasm_bindgen::throw_val(cause);
        }
    }

    fn clear_poll(&self) {
        if let Some(timer) = self.poll_timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn clear_tick(&self) {
        if let Some(timer) = self.tick_timer.take() {
            self.window.clear_interval_with_handle(timer);
        }
    }

    fn schedule(&self) {
        self.clear_poll();
        if self.closed.get() || !active(&self.current()) {
            self.clear_tick();
            return;
        }
        if self.tick_timer.get().is_none()
            && let Some(tick) = self.tick_callback.get()
        {
            self.tick_timer.set(
                self.window
                    .set_interval_with_callback_and_timeout_and_arguments_0(
                        tick.as_ref().unchecked_ref(),
                        1_000,
                    )
                    .ok(),
            );
        }
        if !self.busy.get()
            && self.polling.get() != Some(self.revision.get())
            && let Some(poll) = self.poll_callback.get()
        {
            let delay = if self.document.hidden() {
                30_000
            } else {
                5_000
            };
            self.poll_timer.set(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        poll.as_ref().unchecked_ref(),
                        delay,
                    )
                    .ok(),
            );
        }
    }

    fn poll(self: &Rc<Self>) {
        let revision = self.revision.get();
        if self.closed.get()
            || self.busy.get()
            || self.polling.get() == Some(revision)
            || !active(&self.current())
        {
            return;
        }
        self.clear_poll();
        self.polling.set(Some(revision));
        let page = self.clone();
        let selection = self.selection.borrow().clone();
        spawn_local(async move {
            let path = format!("{}/item?{}", page.base, selection.query());
            let result = page.request(&path, "GET", None).await;
            if page.polling.get() == Some(revision) {
                page.polling.set(None);
            }
            if page.closed.get() || page.revision.get() != revision {
                return;
            }
            match result {
                Ok(payload) => page.store(selection, field(&payload, "explanation")),
                Err(error) if error.status == 404 => page.store(selection, JsValue::UNDEFINED),
                Err(_) => {}
            }
            page.update(JsValue::UNDEFINED);
            page.load_document();
            page.schedule();
        });
    }

    fn load_document(self: &Rc<Self>) {
        let record = self.current();
        let id = text(&record, "id");
        if field(&record, "status") != "approved"
            || self.documents.borrow().contains_key(&id)
            || !self.loading.borrow_mut().insert(id.clone())
        {
            return;
        }
        self.document_error.borrow_mut().take();
        let page = self.clone();
        let selection = Selection::from_record(&record);
        spawn_local(async move {
            let path = format!("{}/item?{}", page.base, selection.query());
            let result = page.request(&path, "GET", None).await;
            page.loading.borrow_mut().remove(&id);
            if page.closed.get() {
                return;
            }
            let visible = text(&page.current(), "id") == id;
            match result {
                Ok(payload) => {
                    let record = field(&payload, "explanation");
                    let document = field(&record, "document");
                    if present(&document) {
                        page.documents
                            .borrow_mut()
                            .insert(text(&record, "id"), document);
                    } else if visible {
                        let note = if present(&field(&record, "reason")) {
                            "已保存的讲解没有通过完整性检查，无法显示。可以删除后重新生成。"
                        } else {
                            "这份讲解没有可显示的内容。"
                        };
                        page.document_error.replace(Some(page.t(note)));
                    }
                }
                Err(error) if visible => {
                    page.document_error.replace(Some(error.message));
                }
                Err(_) => {}
            }
            page.update(JsValue::UNDEFINED);
        });
    }

    async fn mutation(
        &self,
        operation: Operation,
        selection: &Selection,
        api_key: &str,
    ) -> Result<JsValue, RequestError> {
        let (path, method, body) = match operation {
            Operation::Generate => {
                let body = fields(&[
                    ("target", selection.target.as_str().into()),
                    ("language", selection.language.as_str().into()),
                ]);
                if !api_key.is_empty() {
                    Reflect::set(&body, &"apiKey".into(), &api_key.into()).expect("plain object");
                }
                (self.base.clone(), "POST", Some(body))
            }
            Operation::Cancel => (
                format!("{}/cancel?{}", self.base, selection.query()),
                "POST",
                None,
            ),
            Operation::Delete => (
                format!("{}/item?{}", self.base, selection.query()),
                "DELETE",
                None,
            ),
        };
        let payload = self.request(&path, method, body.as_ref()).await?;
        Ok(field(&payload, "explanation"))
    }

    fn act(self: &Rc<Self>, operation: Operation, api_key: String) {
        if self.closed.get() || self.busy.replace(true) {
            return;
        }
        self.revision.set(self.revision.get() + 1);
        self.clear_poll();
        self.update(JsValue::UNDEFINED);
        let page = self.clone();
        let selection = self.selection.borrow().clone();
        spawn_local(async move {
            let result = page.mutation(operation, &selection, &api_key).await;
            if page.closed.get() {
                return;
            }
            let visible = *page.selection.borrow() == selection;
            let notice = match result {
                Ok(record) => {
                    page.store(selection, record);
                    if visible {
                        page.document_error.borrow_mut().take();
                    }
                    fields(&[
                        ("operation", operation.name().into()),
                        ("notice", page.t(operation.notice()).into()),
                        ("visible", visible.into()),
                    ])
                }
                Err(error) => {
                    fields(&[("error", error.message.into()), ("visible", visible.into())])
                }
            };
            page.busy.set(false);
            page.update(notice.into());
            page.load_document();
            page.schedule();
        });
    }
}

#[wasm_bindgen]
pub struct HostedExplanation {
    page: Rc<Page>,
    _visibility: Listener,
}

#[wasm_bindgen]
impl HostedExplanation {
    #[wasm_bindgen(constructor)]
    pub fn new(locale: String, render: Function) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing document")?;
        let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let run_id = params.get("run").unwrap_or_default();
        if run_id.len() != 36
            || !run_id
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'f' | b'0'..=b'9' | b'-'))
        {
            return Err(Error::new(&translate(
                locale == "en",
                "链接不完整，请从工作台的验收报告重新打开证明讲解。",
                &[],
            ))
            .into());
        }
        let language = params
            .get("language")
            .filter(|language| matches!(language.as_str(), "zh" | "en"))
            .unwrap_or_else(|| locale.clone());
        let page = Rc::new(Page {
            window,
            document,
            base: format!("/api/runs/{run_id}/explanations"),
            run_id,
            locale,
            has_language: params.has("language"),
            csrf: RefCell::default(),
            render,
            selection: RefCell::new(Selection {
                target: params.get("target").unwrap_or_default(),
                language,
            }),
            records: RefCell::default(),
            documents: RefCell::default(),
            loading: RefCell::default(),
            document_error: RefCell::default(),
            busy: Cell::default(),
            revision: Cell::default(),
            polling: Cell::default(),
            closed: Cell::default(),
            poll_timer: Cell::default(),
            tick_timer: Cell::default(),
            poll_callback: OnceCell::new(),
            tick_callback: OnceCell::new(),
        });
        let weak = Rc::downgrade(&page);
        let _ = page.poll_callback.set(Closure::new(move || {
            if let Some(page) = weak.upgrade() {
                page.poll();
            }
        }));
        let weak = Rc::downgrade(&page);
        let _ = page.tick_callback.set(Closure::new(move || {
            if let Some(page) = weak.upgrade()
                && !page.document.hidden()
            {
                page.update(JsValue::UNDEFINED);
            }
        }));
        let weak = Rc::downgrade(&page);
        let visibility = Listener::new(
            page.document.clone().into(),
            "visibilitychange",
            move |_| {
                if let Some(page) = weak.upgrade()
                    && !page.document.hidden()
                {
                    page.poll();
                }
            },
        )?;
        Ok(Self {
            page,
            _visibility: visibility,
        })
    }

    pub async fn start(&self) -> Result<JsValue, JsValue> {
        let page = &self.page;
        let session = page
            .request("/api/session", "GET", None)
            .await
            .map_err(|error| Error::new(&error.message))?;
        if field(&session, "auth") == "email" && !present(&field(&session, "account")) {
            page.window.location().replace("login.html")?;
            return Ok(JsValue::UNDEFINED);
        }
        let back = if field(&field(&session, "sample"), "id") == page.run_id {
            "./?sample".to_owned()
        } else {
            format!("./?run={}", page.run_id)
        };
        page.csrf.replace(text(&session, "csrfToken"));
        let overview = page
            .request(&page.base, "GET", None)
            .await
            .map_err(|error| {
                Error::new(&if error.status == 404 {
                    page.t("运行不存在，或不属于当前账号。")
                } else {
                    error.message
                })
            })?;
        let targets = Array::from(&field(&overview, "targets"));
        if targets.length() == 0 {
            return Err(Error::new(&page.t("证明中没有找到原题的目标定理，无法生成讲解。")).into());
        }
        let records = Array::from(&field(&overview, "explanations"));
        let selection = {
            let mut selection = page.selection.borrow_mut();
            if !targets
                .iter()
                .any(|target| field(&target, "name") == selection.target)
            {
                selection.target = text(&targets.get(0), "name");
            }
            if !page.has_language
                && let Some(record) = records
                    .iter()
                    .filter(|record| field(record, "target") == selection.target)
                    .min_by_key(|record| {
                        let status = match text(record, "status").as_str() {
                            "approved" => 0,
                            "queued" | "running" => 2,
                            _ => 4,
                        };
                        status + usize::from(field(record, "language") != page.locale)
                    })
            {
                selection.language = text(&record, "language");
            }
            selection.clone()
        };
        for record in records.iter() {
            page.store(Selection::from_record(&record), record);
        }
        Ok(fields(&[
            ("overview", overview),
            ("target", selection.target.into()),
            ("language", selection.language.into()),
            ("back", back.into()),
            ("runId", page.run_id.as_str().into()),
        ])
        .into())
    }

    pub fn select(&self, target: String, language: String) {
        let page = &self.page;
        let selection = Selection { target, language };
        if *page.selection.borrow() != selection {
            page.revision.set(page.revision.get() + 1);
            page.selection.replace(selection);
        }
        page.document_error.borrow_mut().take();
        page.update(JsValue::UNDEFINED);
        page.load_document();
        page.schedule();
    }

    pub fn generate(&self, key: String) {
        self.page.act(Operation::Generate, key);
    }

    pub fn cancel(&self) {
        self.page.act(Operation::Cancel, String::new());
    }

    pub fn remove(&self) {
        self.page.act(Operation::Delete, String::new());
    }
}

impl Drop for HostedExplanation {
    fn drop(&mut self) {
        self.page.closed.set(true);
        self.page.clear_poll();
        self.page.clear_tick();
    }
}
