use super::{Session, window};
use js_sys::{Function, JSON, Reflect};
use serde::Deserialize;
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, Event, HtmlInputElement, HtmlTextAreaElement};

mod view;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    title: String,
    description: String,
    environment: String,
    module: String,
    file: String,
    source: String,
    status: String,
    current_points: u64,
    opened_at: String,
    submissions: u64,
}

#[derive(Deserialize)]
struct Claimant {
    who: Option<String>,
}

#[derive(Deserialize)]
struct Solution {
    who: Option<String>,
    source: String,
    model: String,
    harness: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submission {
    status: String,
    who: Option<String>,
    model: String,
    harness: String,
    submitted_at: String,
    points: u64,
    reason: Option<String>,
}

#[derive(Deserialize)]
struct Detail {
    task: Task,
    claimants: Vec<Claimant>,
    submissions: Vec<Submission>,
    solution: Option<Solution>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Access {
    signed_in: bool,
    checker: bool,
    read_only: bool,
    me: Option<Profile>,
}

#[derive(Deserialize)]
struct Profile {
    admin: bool,
    profile: Option<serde_json::Value>,
    claims: Vec<Claim>,
    limits: Limits,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Claim {
    task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    submissions_left: u64,
    points_interval_seconds: u64,
}

const MODEL: &str = "theoremos.community.model";
const HARNESS: &str = "theoremos.community.harness";

struct Page {
    root: Element,
    id: String,
    english: bool,
    focus: bool,
    session: Rc<Session>,
    abort: AbortController,
    refresh_overview: Function,
    localized_error: Function,
    back: Function,
    login_href: String,
    detail: RefCell<Option<Detail>>,
    access: RefCell<Access>,
    busy: Cell<bool>,
    reads: Cell<u32>,
}

impl Page {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn localize(&self, text: &str) -> String {
        self.localized_error
            .call1(&JsValue::UNDEFINED, &text.into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| text.to_owned())
    }

    fn error(&self, error: &JsValue) -> String {
        let message = Reflect::get(error, &"message".into())
            .ok()
            .and_then(|value| value.as_string())
            .or_else(|| error.as_string())
            .unwrap_or_else(|| {
                self.text(
                    "暂时无法连接服务，请稍后重试。",
                    "Could not connect. Please try again.",
                )
                .to_owned()
            });
        self.localize(&message)
    }

    fn storage(&self, key: &str) -> String {
        window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|storage| storage.get_item(key).ok().flatten())
            .unwrap_or_default()
    }

    fn claimed(&self) -> bool {
        self.access
            .borrow()
            .me
            .as_ref()
            .is_some_and(|me| me.claims.iter().any(|claim| claim.task_id == self.id))
    }

    async fn load(&self) {
        let read = self.reads.get().wrapping_add(1);
        self.reads.set(read);
        let route = format!("/api/community/tasks/{}", self.id);
        let signal = self.abort.signal();
        let detail = self
            .session
            .request(&route, None, Some(&signal))
            .await
            .and_then(|value| {
                let source = String::from(JSON::stringify(&value)?);
                serde_json::from_str::<Detail>(&source)
                    .map_err(|error| js_sys::Error::new(&error.to_string()).into())
            });
        if signal.aborted() || self.reads.get() != read {
            return;
        }
        match detail {
            Ok(detail) => {
                let first = self.detail.borrow().is_none();
                self.detail.replace(Some(detail));
                if first {
                    self.show_task();
                }
                self.render();
                if first && self.focus {
                    self.focus_if_needed("title");
                }
            }
            Err(error) => self.message(&self.error(&error)),
        }
    }

    fn submit_body(&self) -> Option<String> {
        let source = self.field::<HtmlTextAreaElement>("proof").value();
        if source.trim().is_empty() || !self.access.borrow().checker {
            return None;
        }
        let model = self.field::<HtmlInputElement>("model").value();
        let harness = self.field::<HtmlInputElement>("harness").value();
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(MODEL, &model);
            let _ = storage.set_item(HARNESS, &harness);
        }
        Some(
            json!({ "taskId": self.id, "source": source, "model": model, "harness": harness })
                .to_string(),
        )
    }

    fn handle_action(self: &Rc<Self>, action: &str) {
        if action == "back" {
            let _ = self.back.call0(&JsValue::UNDEFINED);
            return;
        }
        if self.busy.get() {
            return;
        }
        let route = |action| format!("/api/community/tasks/{}/{action}", self.id);
        let (route, body, done) = match action {
            "claim" => (
                route("claim"),
                "{}".into(),
                if self.claimed() {
                    self.text("已续期认领。", "Claim renewed.")
                } else {
                    self.text("已认领。", "Claimed.")
                },
            ),
            "release" => (
                route("release"),
                "{}".into(),
                self.text("已放弃认领。", "Claim released."),
            ),
            "withdraw" => {
                if !window()
                    .confirm_with_message(self.text("撤下这道题？", "Withdraw this problem?"))
                    .unwrap_or(false)
                {
                    return;
                }
                (
                    route("withdraw"),
                    "{}".into(),
                    self.text("已撤下。", "Withdrawn."),
                )
            }
            "submit" => {
                let Some(body) = self.submit_body() else {
                    return;
                };
                (
                    "/api/community/submissions".into(),
                    body,
                    self.text(
                        "已提交，正在排队校验。结果会显示在下方。",
                        "Submitted. It is queued for checking; the result appears below.",
                    ),
                )
            }
            _ => return,
        };

        self.busy.set(true);
        self.update_buttons();
        self.message("");
        let page = self.clone();
        let withdraw = action == "withdraw";
        spawn_local(async move {
            let signal = page.abort.signal();
            let result = page
                .session
                .request(&route, Some(&body), Some(&signal))
                .await;
            if signal.aborted() {
                return;
            }
            match result {
                Ok(_) => {
                    page.message(done);
                    if withdraw {
                        let _ = page.back.call0(&JsValue::UNDEFINED);
                    }
                    let refresh = page.refresh_overview.call0(&JsValue::UNDEFINED);
                    page.load().await;
                    if let Ok(refresh) = refresh {
                        let _ = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(
                            &refresh,
                        ))
                        .await;
                    }
                }
                Err(error) => page.message(&page.error(&error)),
            }
            page.busy.set(false);
            if !signal.aborted() {
                page.update_buttons();
            }
        });
    }
}

#[wasm_bindgen]
pub struct CommunityTask {
    page: Rc<Page>,
    timer: i32,
    _poll: Closure<dyn Fn()>,
    click: Closure<dyn Fn(Event)>,
    input: Closure<dyn Fn(Event)>,
}

#[wasm_bindgen]
impl CommunityTask {
    pub fn update_access(&self, serialized: &str) -> Result<(), JsValue> {
        let access = serde_json::from_str(serialized)
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.page.access.replace(access);
        if self.page.detail.borrow().is_some() {
            self.page.update_access();
        }
        Ok(())
    }
}

impl Drop for CommunityTask {
    fn drop(&mut self) {
        self.page.abort.abort();
        window().clear_interval_with_handle(self.timer);
        let _ = self
            .page
            .root
            .remove_event_listener_with_callback("click", self.click.as_ref().unchecked_ref());
        let _ = self
            .page
            .root
            .remove_event_listener_with_callback("input", self.input.as_ref().unchecked_ref());
    }
}

pub(super) fn mount(
    root: Element,
    id: String,
    english: bool,
    focus: bool,
    session: Rc<Session>,
    adapters: JsValue,
) -> Result<CommunityTask, JsValue> {
    let function = |key: &str| Reflect::get(&adapters, &key.into())?.dyn_into::<Function>();
    let page = Rc::new(Page {
        root,
        id,
        english,
        focus,
        session,
        abort: AbortController::new()?,
        refresh_overview: function("refreshOverview")?,
        localized_error: function("localizeMessage")?,
        back: function("back")?,
        login_href: Reflect::get(&adapters, &"loginHref".into())?
            .as_string()
            .unwrap_or_default(),
        detail: RefCell::default(),
        access: RefCell::default(),
        busy: Cell::new(false),
        reads: Cell::new(0),
    });
    page.show_loading();
    let start_read = |page: Rc<Page>| {
        spawn_local(async move {
            page.load().await;
        })
    };
    let poll = Closure::<dyn Fn()>::new({
        let page = page.clone();
        move || {
            if !page.root.owner_document().is_some_and(|doc| doc.hidden()) {
                start_read(page.clone());
            }
        }
    });
    let click = Closure::<dyn Fn(Event)>::new({
        let page = page.clone();
        move |event: Event| {
            let Some(element) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
            else {
                return;
            };
            if let Some(action) = element.get_attribute("data-action") {
                page.handle_action(&action);
            }
        }
    });
    let input = Closure::<dyn Fn(Event)>::new({
        let page = page.clone();
        move |event: Event| {
            if event
                .target()
                .and_then(|target| target.dyn_into::<HtmlTextAreaElement>().ok())
                .is_some()
            {
                page.update_buttons();
            }
        }
    });
    page.root
        .add_event_listener_with_callback("click", click.as_ref().unchecked_ref())?;
    page.root
        .add_event_listener_with_callback("input", input.as_ref().unchecked_ref())?;
    let timer = window().set_interval_with_callback_and_timeout_and_arguments_0(
        poll.as_ref().unchecked_ref(),
        8_000,
    )?;
    start_read(page.clone());
    Ok(CommunityTask {
        page,
        timer,
        _poll: poll,
        click,
        input,
    })
}
