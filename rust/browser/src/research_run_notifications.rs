use crate::{
    browser::Listener, research_transport::ResearchTransport, workbench_messages::translate,
};
use js_sys::{Array, Date, Function, Object, Promise, Reflect, encode_uri_component};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Document, Event, Notification, NotificationOptions, RequestInit,
    UrlSearchParams, Window,
};

mod presentation;

const POLL_MS: i32 = 15_000;
const PREFERENCE: &str = "theorem-os.web-notify.v1";

#[derive(Clone, Copy)]
enum Kind {
    Finished,
    Waiting,
}

impl Kind {
    fn key(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Waiting => "waiting",
        }
    }
}

#[derive(Default)]
struct RunState {
    active: bool,
    waiting: bool,
}

struct Reminder {
    owner: String,
    id: String,
    key: String,
    revision: String,
    title: String,
    body: String,
}

enum Destination {
    Research(ResearchTransport),
    Workbench {
        activate: Function,
        toast: Function,
        describe: Function,
    },
}

struct Page {
    window: Window,
    document: Document,
    destination: Destination,
    owner: RefCell<String>,
    title: String,
    open: RefCell<String>,
    selected: RefCell<String>,
    active: Cell<bool>,
    english: bool,
    controller: AbortController,
    previous: RefCell<HashMap<String, RunState>>,
    unseen: RefCell<HashSet<String>>,
    shown: RefCell<HashMap<String, String>>,
    pending: Cell<bool>,
    retry_at: Cell<f64>,
    timer: Cell<Option<i32>>,
    wake: OnceCell<Closure<dyn Fn()>>,
}

fn field(value: &JsValue, property: &str) -> JsValue {
    Reflect::get(value, &property.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: &JsValue, property: &str) -> String {
    field(value, property).as_string().unwrap_or_default()
}

fn approval(run: &JsValue) -> JsValue {
    field(
        &field(&field(run, "observation"), "inspection"),
        "planApproval",
    )
}

impl Page {
    fn new(
        destination: Destination,
        owner: String,
        title: String,
        english: bool,
    ) -> Result<Rc<Self>, JsValue> {
        let window = web_sys::window().ok_or("Missing window")?;
        let document = window.document().ok_or("Missing document")?;
        Ok(Rc::new(Self {
            window,
            document,
            destination,
            owner: RefCell::new(owner),
            title,
            open: RefCell::default(),
            selected: RefCell::default(),
            active: Cell::new(true),
            english,
            controller: AbortController::new()?,
            previous: RefCell::default(),
            unseen: RefCell::default(),
            shown: RefCell::default(),
            pending: Cell::default(),
            retry_at: Cell::default(),
            timer: Cell::default(),
            wake: OnceCell::new(),
        }))
    }

    fn draw_title(&self) {
        let runs = self.previous.borrow();
        let waiting = runs.values().filter(|state| state.waiting).count();
        let unseen = self.unseen.borrow().len();
        let active = runs.values().filter(|state| state.active).count();
        let open = self.open.borrow();
        let title = if open.is_empty() { &self.title } else { &open };
        let (key, count) = if waiting > 0 {
            ("({0}) 等你批准计划 · {1}", waiting)
        } else if unseen > 0 {
            ("({0}) 研究已结束 · {1}", unseen)
        } else if active > 0 {
            ("{0} 项进行中 · {1}", active)
        } else {
            self.document.set_title(title);
            return;
        };
        self.document
            .set_title(&translate(self.english, key, &[&count.to_string(), title]));
    }

    fn update(self: &Rc<Self>, runs: &Array) {
        let mut current = HashMap::new();
        let mut completed = Vec::new();
        let mut waiting = Vec::new();
        let previous = self.previous.borrow();
        for run in runs.iter() {
            let Some(id) = field(&run, "id").as_string() else {
                continue;
            };
            let status = string(&run, "status");
            let approval = approval(&run);
            let active = matches!(status.as_str(), "queued" | "running");
            let waits = status == "running"
                && field(&approval, "status") == "pending"
                && !field(&approval, "leadRevising").is_truthy();
            if let Some(before) = previous.get(&id) {
                if before.active && !active {
                    completed.push((id.clone(), run));
                } else if !before.waiting && waits {
                    waiting.push((id.clone(), run));
                }
            }
            current.insert(
                id,
                RunState {
                    active,
                    waiting: waits,
                },
            );
        }
        drop(previous);
        self.previous.replace(current);
        for (kind, entries) in [(Kind::Finished, completed), (Kind::Waiting, waiting)] {
            for (id, run) in entries {
                if self.document.hidden() && matches!(kind, Kind::Finished) {
                    self.unseen.borrow_mut().insert(id.clone());
                }
                if self.document.hidden() {
                    self.notify(kind, id, &run);
                } else if matches!(kind, Kind::Waiting)
                    && *self.selected.borrow() != id
                    && let Destination::Workbench { toast, .. } = &self.destination
                {
                    let message = translate(
                        self.english,
                        "「{0}」的研究计划等你批准",
                        &[&string(&run, "title")],
                    );
                    let _ = toast.call1(&JsValue::UNDEFINED, &message.into());
                }
            }
        }
        self.draw_title();
    }

    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&self, delay: i32) {
        self.clear_timer();
        if let Some(wake) = self.wake.get()
            && let Ok(timer) = self
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    wake.as_ref().unchecked_ref(),
                    delay,
                )
        {
            self.timer.set(Some(timer));
        }
    }

    fn poll(self: &Rc<Self>) {
        let Destination::Research(transport) = &self.destination else {
            return;
        };
        if self.controller.signal().aborted() || self.pending.get() {
            return;
        }
        let backoff = self.retry_at.get() - Date::now();
        if backoff > 0.0 {
            self.schedule(backoff.ceil().min(f64::from(i32::MAX)) as i32);
            return;
        }
        self.clear_timer();
        self.pending.set(true);
        let page = Rc::clone(self);
        let transport = transport.clone();
        let owner = self.owner.borrow().clone();
        spawn_local(async move {
            let mut result = page.read(&transport, &owner).await;
            // A renewed binding for this owner can restore a read interrupted by its old session.
            if let Err(error) = &result
                && matches!(
                    string(error, "name").as_str(),
                    "AbortError" | "ResearchSessionChangedError"
                )
                && !page.controller.signal().aborted()
                && transport.is_bound_for(&owner)
            {
                result = page.read(&transport, &owner).await;
            }
            page.pending.set(false);
            if page.controller.signal().aborted() {
                return;
            }
            match result {
                Ok(payload) => {
                    page.retry_at.set(0.0);
                    if transport.is_bound_for(&owner)
                        && let Ok(runs) = field(&payload, "runs").dyn_into::<Array>()
                    {
                        page.update(&runs);
                    }
                }
                Err(error) => {
                    page.retry_at
                        .set(field(&error, "retryAt").as_f64().unwrap_or_default());
                    if matches!(
                        field(&error, "status").as_f64(),
                        Some(401.0 | 403.0 | 404.0)
                    ) {
                        page.previous.borrow_mut().clear();
                        page.unseen.borrow_mut().clear();
                        page.draw_title();
                    }
                }
            }
            if !page.document.hidden() || page.previous.borrow().values().any(|run| run.active) {
                let delay = (page.retry_at.get() - Date::now())
                    .ceil()
                    .max(f64::from(POLL_MS));
                page.schedule(delay.min(f64::from(i32::MAX)) as i32);
            }
        });
    }

    async fn read(&self, transport: &ResearchTransport, owner: &str) -> Result<JsValue, JsValue> {
        if !transport.is_bound_for(owner) {
            return Ok(JsValue::UNDEFINED);
        }
        let init = RequestInit::new();
        init.set_signal(Some(&self.controller.signal()));
        transport
            .request("/api/runs".into(), init.unchecked_into())
            .await
    }

    fn current_owner(&self, owner: &str) -> bool {
        self.active.get()
            && !self.controller.signal().aborted()
            && !owner.is_empty()
            && self.owner.borrow().as_str() == owner
            && match &self.destination {
                Destination::Research(transport) => transport.is_bound_for(owner),
                Destination::Workbench { .. } => true,
            }
    }

    fn can_notify(&self, owner: &str) -> bool {
        self.current_owner(owner) && self.document.hidden() && self.preference() == "on"
    }

    fn notify(self: &Rc<Self>, kind: Kind, id: String, run: &JsValue) {
        let owner = self.owner.borrow().clone();
        if !self.can_notify(&owner) {
            return;
        }
        let key = format!(
            "theorem-os.web-run-notice.v1:{}:{id}:{}",
            String::from(encode_uri_component(&owner)),
            kind.key()
        );
        let revision = match kind {
            Kind::Finished => format!(
                "{}:{}",
                string(run, "status"),
                field(run, "finishedAt")
                    .as_string()
                    .unwrap_or_else(|| string(run, "updatedAt")),
            ),
            Kind::Waiting => field(&approval(run), "planVersion")
                .as_string()
                .unwrap_or_else(|| string(run, "updatedAt")),
        };
        let (title, description) = match &self.destination {
            Destination::Workbench { describe, .. } if matches!(kind, Kind::Finished) => describe
                .call1(&JsValue::UNDEFINED, run)
                .ok()
                .and_then(|value| value.dyn_into::<Array>().ok())
                .and_then(|value| Some((value.get(0).as_string()?, value.get(1).as_string()?)))
                .unwrap_or_else(|| presentation::message(self.english, kind, run)),
            _ => presentation::message(self.english, kind, run),
        };
        let reminder = Reminder {
            owner,
            id,
            key,
            revision,
            title: format!("TheoremOS · {title}"),
            body: format!("{}\n{description}", string(run, "title")),
        };
        let locks = field(self.window.navigator().as_ref(), "locks");
        if let Ok(request) = field(&locks, "request").dyn_into::<Function>() {
            let key = reminder.key.clone();
            let page = Rc::downgrade(self);
            let deliver = Closure::<dyn Fn()>::new(move || {
                if let Some(page) = page.upgrade() {
                    page.deliver(&reminder);
                }
            });
            if let Ok(promise) = request.call2(&locks, &key.into(), deliver.as_ref()) {
                spawn_local(async move {
                    let _ = JsFuture::from(Promise::resolve(&promise)).await;
                    drop(deliver);
                });
            }
        } else {
            self.deliver(&reminder);
        }
    }

    fn deliver(self: &Rc<Self>, reminder: &Reminder) {
        if !self.can_notify(&reminder.owner)
            || self.shown.borrow().get(&reminder.key) == Some(&reminder.revision)
        {
            return;
        }
        let storage = self.window.local_storage().ok().flatten();
        if storage
            .as_ref()
            .and_then(|s| s.get_item(&reminder.key).ok().flatten())
            .as_ref()
            == Some(&reminder.revision)
        {
            return;
        }
        let options = NotificationOptions::new();
        options.set_body(&reminder.body);
        options.set_tag(&format!("{}:{}", reminder.key, reminder.revision));
        let Ok(notice) = Notification::new_with_options(&reminder.title, &options) else {
            return;
        };
        let page = Rc::downgrade(self);
        let id = reminder.id.clone();
        let owner = reminder.owner.clone();
        let click = Closure::<dyn Fn(JsValue)>::new(move |event: JsValue| {
            if let Ok(event) = event.dyn_into::<Event>()
                && let Some(target) = event.current_target()
            {
                target.unchecked_into::<Notification>().close();
            }
            if let Some(page) = page.upgrade()
                && page.current_owner(&owner)
            {
                let _ = page.window.focus();
                match &page.destination {
                    Destination::Research(_) => {
                        if let Ok(query) = UrlSearchParams::new() {
                            query.set("run", &id);
                            query.set("tab", "overview");
                            query.set("lang", if page.english { "en" } else { "zh" });
                            let _ = page.window.location().assign(&format!(
                                "problem.html?{}",
                                String::from(query.to_string())
                            ));
                        }
                    }
                    Destination::Workbench { activate, .. } => {
                        let _ = activate.call1(&JsValue::UNDEFINED, &id.clone().into());
                    }
                }
            }
        });
        notice.set_onclick(Some(click.into_js_value().unchecked_ref()));
        self.shown
            .borrow_mut()
            .insert(reminder.key.clone(), reminder.revision.clone());
        if let Some(storage) = storage {
            let _ = storage.set_item(&reminder.key, &reminder.revision);
        }
    }

    fn permission(&self) -> Option<String> {
        let api = field(self.window.as_ref(), "Notification");
        api.is_function().then(|| string(&api, "permission"))
    }

    fn preference(&self) -> &'static str {
        match self.permission().as_deref() {
            None => "unsupported",
            Some("denied") => "blocked",
            Some("granted")
                if self
                    .window
                    .local_storage()
                    .ok()
                    .flatten()
                    .and_then(|storage| storage.get_item(PREFERENCE).ok().flatten())
                    .as_deref()
                    == Some("on") =>
            {
                "on"
            }
            _ => "off",
        }
    }

    fn remember(&self, preference: &str) {
        if let Ok(Some(storage)) = self.window.local_storage() {
            let _ = storage.set_item(PREFERENCE, preference);
        }
    }
}

#[wasm_bindgen]
pub struct ResearchRunNotifications {
    page: Rc<Page>,
    _visible: Listener,
}

impl Drop for ResearchRunNotifications {
    fn drop(&mut self) {
        self.page.controller.abort();
        self.page.clear_timer();
        self.page.document.set_title(&self.page.title);
    }
}

#[wasm_bindgen]
impl ResearchRunNotifications {
    #[wasm_bindgen(constructor)]
    pub fn mount(
        transport: &ResearchTransport,
        owner: String,
        title: String,
        english: bool,
    ) -> Result<ResearchRunNotifications, JsValue> {
        let page = Page::new(
            Destination::Research(transport.clone()),
            owner,
            title,
            english,
        )?;
        let weak = Rc::downgrade(&page);
        let _ = page.wake.set(Closure::new(move || {
            if let Some(page) = weak.upgrade() {
                page.timer.set(None);
                page.poll();
            }
        }));
        let weak = Rc::downgrade(&page);
        let visible = Listener::new(
            page.document.clone().into(),
            "visibilitychange",
            move |_| {
                if let Some(page) = weak.upgrade()
                    && !page.document.hidden()
                {
                    page.unseen.borrow_mut().clear();
                    page.draw_title();
                    page.poll();
                }
            },
        )?;
        page.poll();
        Ok(ResearchRunNotifications {
            page,
            _visible: visible,
        })
    }
}

/// The standard workbench supplies its own run list, so reminders share its reads.
#[wasm_bindgen]
pub struct WorkbenchRunNotifications {
    page: Rc<Page>,
    last_runs: JsValue,
}

#[wasm_bindgen]
impl WorkbenchRunNotifications {
    #[wasm_bindgen(constructor)]
    pub fn mount(
        title: String,
        english: bool,
        activate: Function,
        toast: Function,
        describe: Function,
    ) -> Result<Self, JsValue> {
        Ok(Self {
            page: Page::new(
                Destination::Workbench {
                    activate,
                    toast,
                    describe,
                },
                String::new(),
                title,
                english,
            )?,
            last_runs: JsValue::UNDEFINED,
        })
    }

    pub fn sync(&mut self, owner: String, runs: Array, selected: String, open: String) {
        if *self.page.owner.borrow() != owner {
            self.page.owner.replace(owner);
            self.page.previous.borrow_mut().clear();
            self.page.unseen.borrow_mut().clear();
            self.page.shown.borrow_mut().clear();
            self.last_runs = JsValue::UNDEFINED;
        }
        self.page.selected.replace(selected);
        self.page.open.replace(presentation::open_title(&open));
        if !Object::is(&self.last_runs, runs.as_ref()) {
            self.page.update(&runs);
            self.last_runs = runs.into();
        } else {
            self.page.draw_title();
        }
    }

    pub fn mark_seen(&self) {
        self.page.unseen.borrow_mut().clear();
    }

    pub fn set_active(&self, active: bool) {
        self.page.active.set(active);
    }

    pub fn preference(&self) -> String {
        self.page.preference().into()
    }

    pub fn toggle(&self) -> Promise {
        let page = self.page.clone();
        // Open the browser permission dialog inside the button's activation handler.
        let text = match page.preference() {
            "unsupported" => Some("这个浏览器不支持桌面通知"),
            "blocked" => Some("浏览器已阻止本站通知，请在地址栏的网站设置中允许"),
            "on" => {
                page.remember("off");
                Some("已关闭完成通知")
            }
            _ => None,
        };
        if let Some(text) = text {
            return Promise::resolve(&JsValue::from_str(&translate(page.english, text, &[])));
        }
        let request = if page.permission().as_deref() == Some("granted") {
            Ok(Promise::resolve(&JsValue::from_str("granted")))
        } else {
            Notification::request_permission()
        };
        wasm_bindgen_futures::future_to_promise(async move {
            let granted = if let Ok(request) = request {
                JsFuture::from(request)
                    .await
                    .ok()
                    .and_then(|value| value.as_string())
                    .as_deref()
                    == Some("granted")
            } else {
                false
            };
            let text = if granted {
                page.remember("on");
                "研究结束或计划等你批准时会发送桌面通知"
            } else {
                "没有获得通知权限，结束时只会在标签页标题上提示"
            };
            Ok(translate(page.english, text, &[]).into())
        })
    }
}
