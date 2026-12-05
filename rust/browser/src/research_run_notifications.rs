use crate::{
    browser::Listener, research_transport::ResearchTransport, workbench_messages::translate,
};
use js_sys::{Array, Date, Function, Promise, Reflect, encode_uri_component};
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
    id: String,
    key: String,
    revision: String,
    title: String,
    body: String,
}

struct Page {
    window: Window,
    document: Document,
    transport: ResearchTransport,
    owner: String,
    title: String,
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
    fn draw_title(&self) {
        let runs = self.previous.borrow();
        let waiting = runs.values().filter(|state| state.waiting).count();
        let unseen = self.unseen.borrow().len();
        let active = runs.values().filter(|state| state.active).count();
        let (key, count) = if waiting > 0 {
            ("({0}) 等你批准计划 · {1}", waiting)
        } else if unseen > 0 {
            ("({0}) 研究已结束 · {1}", unseen)
        } else if active > 0 {
            ("{0} 项进行中 · {1}", active)
        } else {
            self.document.set_title(&self.title);
            return;
        };
        self.document.set_title(&translate(
            self.english,
            key,
            &[&count.to_string(), &self.title],
        ));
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
                self.notify(kind, id, &run);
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
        spawn_local(async move {
            let mut result = page.read().await;
            // A renewed binding for this owner can restore a read interrupted by its old session.
            if let Err(error) = &result
                && matches!(
                    string(error, "name").as_str(),
                    "AbortError" | "ResearchSessionChangedError"
                )
                && !page.controller.signal().aborted()
                && page.transport.is_bound_for(&page.owner)
            {
                result = page.read().await;
            }
            page.pending.set(false);
            if page.controller.signal().aborted() {
                return;
            }
            match result {
                Ok(payload) => {
                    page.retry_at.set(0.0);
                    if page.transport.is_bound_for(&page.owner)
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

    async fn read(&self) -> Result<JsValue, JsValue> {
        if !self.transport.is_bound_for(&self.owner) {
            return Ok(JsValue::UNDEFINED);
        }
        let init = RequestInit::new();
        init.set_signal(Some(&self.controller.signal()));
        self.transport
            .request("/api/runs".into(), init.unchecked_into())
            .await
    }

    fn can_notify(&self) -> bool {
        !self.controller.signal().aborted()
            && self.transport.is_bound_for(&self.owner)
            && self.document.hidden()
            && field(&field(self.window.as_ref(), "Notification"), "permission") == "granted"
            && self
                .window
                .local_storage()
                .ok()
                .flatten()
                .and_then(|storage| storage.get_item(PREFERENCE).ok().flatten())
                .as_deref()
                == Some("on")
    }

    fn notify(self: &Rc<Self>, kind: Kind, id: String, run: &JsValue) {
        if !self.can_notify() {
            return;
        }
        let key = format!(
            "theorem-os.web-run-notice.v1:{}:{id}:{}",
            String::from(encode_uri_component(&self.owner)),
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
        let (title, description) = presentation::message(self.english, kind, run);
        let reminder = Reminder {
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
        if !self.can_notify() || self.shown.borrow().get(&reminder.key) == Some(&reminder.revision)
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
        let click = Closure::<dyn Fn(JsValue)>::new(move |event: JsValue| {
            if let Ok(event) = event.dyn_into::<Event>()
                && let Some(target) = event.current_target()
            {
                target.unchecked_into::<Notification>().close();
            }
            if let Some(page) = page.upgrade()
                && !page.controller.signal().aborted()
                && page.transport.is_bound_for(&page.owner)
                && let Ok(query) = UrlSearchParams::new()
            {
                query.set("run", &id);
                query.set("tab", "overview");
                query.set("lang", if page.english { "en" } else { "zh" });
                let _ = page.window.focus();
                let _ = page
                    .window
                    .location()
                    .assign(&format!("problem.html?{}", String::from(query.to_string())));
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
        let window = web_sys::window().ok_or("Missing window")?;
        let document = window.document().ok_or("Missing document")?;
        let page = Rc::new(Page {
            window,
            document,
            transport: transport.clone(),
            owner,
            title,
            english,
            controller: AbortController::new()?,
            previous: RefCell::default(),
            unseen: RefCell::default(),
            shown: RefCell::default(),
            pending: Cell::default(),
            retry_at: Cell::default(),
            timer: Cell::default(),
            wake: OnceCell::new(),
        });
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
