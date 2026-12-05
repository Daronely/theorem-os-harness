use super::{Session, window};
use js_sys::{Function, Promise, Reflect};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, Event, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
};

mod steps;
mod view;
pub(super) use steps::{Steps, mount_steps};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Access {
    signed_in: bool,
    me: Option<Me>,
}

#[derive(Deserialize)]
struct Me {
    profile: Option<Profile>,
    admin: bool,
    submissions: Vec<Submission>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    handle: String,
    token: bool,
    token_created_at: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Submission {
    task_id: String,
    model: String,
    status: String,
    submitted_at: String,
    points: u64,
    reason: Option<String>,
}

#[derive(Clone, Copy)]
enum Spot {
    Handle,
    Token,
    Prompt,
    Publish,
}

impl Spot {
    fn selector(self) -> &'static str {
        match self {
            Self::Handle => "handle-note",
            Self::Token => "token-note",
            Self::Prompt => "prompt-note",
            Self::Publish => "publish-note",
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Save,
    Issue,
    Revoke,
    Publish,
}

struct Page {
    root: Element,
    english: bool,
    session: Rc<Session>,
    abort: AbortController,
    refresh_overview: Function,
    localize_message: Function,
    prompt: String,
    access: RefCell<Access>,
    token: RefCell<String>,
    busy: Cell<bool>,
}

impl Page {
    fn label<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        tr(self.english, zh, en)
    }

    fn localize(&self, text: &str) -> String {
        self.localize_message
            .call1(&JsValue::UNDEFINED, &text.into())
            .ok()
            .and_then(|result| result.as_string())
            .unwrap_or_else(|| text.to_owned())
    }

    fn error(&self, error: &JsValue) -> String {
        let message = Reflect::get(error, &"message".into())
            .ok()
            .and_then(|value| value.as_string())
            .or_else(|| error.as_string())
            .unwrap_or_else(|| {
                self.label(
                    "暂时无法连接服务，请稍后重试。",
                    "Could not connect. Please try again.",
                )
                .to_owned()
            });
        self.localize(&message)
    }

    fn handle_action(self: &Rc<Self>, action: &str) {
        match action {
            "save" => self.mutate(Action::Save),
            "issue" => self.mutate(Action::Issue),
            "revoke" => self.mutate(Action::Revoke),
            "publish" => self.mutate(Action::Publish),
            "copy-token" => self.copy(Spot::Token, self.token.borrow().clone()),
            "copy-prompt" => self.copy(Spot::Prompt, self.prompt.clone()),
            _ => {}
        }
    }

    fn copy(self: &Rc<Self>, spot: Spot, value: String) {
        if value.is_empty() {
            return;
        }
        let page = self.clone();
        spawn_local(async move {
            let result = copy_text(&value).await;
            if page.abort.signal().aborted() {
                return;
            }
            let note = if result {
                page.label("已复制。", "Copied.")
            } else {
                page.label(
                    "复制失败，请手动选中复制。",
                    "Copy failed; select it by hand.",
                )
            };
            page.say(spot, note);
        });
    }

    fn publish_body(&self) -> Value {
        let tags = self.field::<HtmlInputElement>("tags").value();
        let tags: Vec<&str> = tags
            .split([',', '，'])
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .collect();
        let points = self
            .field::<HtmlInputElement>("base-points")
            .value_as_number();
        let points = if !points.is_finite() || points == 0.0 {
            json!(10)
        } else if points.fract() == 0.0 && (i64::MIN as f64..i64::MAX as f64).contains(&points) {
            json!(points as i64)
        } else {
            json!(points)
        };
        json!({
            "title": self.field::<HtmlInputElement>("title").value(),
            "description": self.field::<HtmlTextAreaElement>("description").value(),
            "environment": self.field::<HtmlSelectElement>("environment").value(),
            "prelude": self.field::<HtmlTextAreaElement>("prelude").value(),
            "statement": self.field::<HtmlTextAreaElement>("statement").value(),
            "basePoints": points,
            "tags": tags,
        })
    }

    fn mutate(self: &Rc<Self>, action: Action) {
        if self.busy.get() || !self.access.borrow().signed_in {
            return;
        }
        let (spot, url, body, done) = match action {
            Action::Save => {
                let handle = self.field::<HtmlInputElement>("handle").value();
                let handle = handle.trim();
                if handle.is_empty() {
                    return;
                }
                (
                    Spot::Handle,
                    "/api/community/profile",
                    json!({ "handle": handle }),
                    self.label("名称已保存。", "Handle saved."),
                )
            }
            Action::Issue => (
                Spot::Token,
                "/api/community/token",
                json!({}),
                self.label(
                    "新令牌已生成，请现在复制。",
                    "New token issued; copy it now.",
                ),
            ),
            Action::Revoke => (
                Spot::Token,
                "/api/community/token/revoke",
                json!({}),
                self.label("令牌已撤销。", "Token revoked."),
            ),
            Action::Publish => {
                if !self.can_publish() {
                    return;
                }
                (
                    Spot::Publish,
                    "/api/community/tasks",
                    self.publish_body(),
                    self.label("已编译并发布。", "Compiled and published."),
                )
            }
        };
        self.busy.set(true);
        self.clear_notes();
        self.update_buttons();

        let page = self.clone();
        spawn_local(async move {
            let signal = page.abort.signal();
            let result = page
                .session
                .request(url, Some(&body.to_string()), Some(&signal))
                .await;
            if signal.aborted() || !page.access.borrow().signed_in {
                page.busy.set(false);
                return;
            }
            match result.and_then(|data| page.finish_action(action, &data)) {
                Ok(()) => {
                    page.say(spot, done);
                    if let Ok(refresh) = page.refresh_overview.call0(&JsValue::UNDEFINED) {
                        let _ = JsFuture::from(Promise::resolve(&refresh)).await;
                    }
                }
                Err(error) => page.say(spot, &page.error(&error)),
            }
            page.busy.set(false);
            if !signal.aborted() {
                page.update_buttons();
            }
        });
    }

    fn finish_action(&self, action: Action, data: &JsValue) -> Result<(), JsValue> {
        match action {
            Action::Save => {}
            Action::Issue => {
                let token = Reflect::get(data, &"token".into())?
                    .as_string()
                    .ok_or_else(|| js_sys::Error::new("Missing community token"))?;
                self.token.replace(token);
                self.render_token()?;
            }
            Action::Revoke => {
                self.token.borrow_mut().clear();
                self.render_token()?;
            }
            Action::Publish => {
                let task = Reflect::get(data, &"task".into())?;
                let id = Reflect::get(&task, &"id".into())?
                    .as_string()
                    .ok_or_else(|| js_sys::Error::new("Missing community task ID"))?;
                window().location().set_hash(&format!("task-{id}"))?;
            }
        }
        Ok(())
    }
}

fn tr<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

async fn copy_text(text: &str) -> bool {
    let clipboard = window().navigator().clipboard();
    !clipboard.is_undefined() && JsFuture::from(clipboard.write_text(text)).await.is_ok()
}

pub(super) struct Join {
    page: Rc<Page>,
    click: Closure<dyn Fn(Event)>,
    input: Closure<dyn Fn(Event)>,
}

impl Join {
    pub(super) fn update_access(&self, raw: &str) -> Result<(), JsValue> {
        let next: Access =
            serde_json::from_str(raw).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        let previous = self.page.access.replace(next);
        self.page.render_access(&previous)
    }
}

impl Drop for Join {
    fn drop(&mut self) {
        self.page.abort.abort();
        self.page.token.borrow_mut().clear();
        let _ = self.page.render_token();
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
    english: bool,
    session: Rc<Session>,
    adapters: JsValue,
) -> Result<Join, JsValue> {
    let function = |key: &str| Reflect::get(&adapters, &key.into())?.dyn_into::<Function>();
    let login_href = Reflect::get(&adapters, &"loginHref".into())?
        .as_string()
        .unwrap_or_default();
    let page = Rc::new(Page {
        root,
        english,
        session,
        abort: AbortController::new()?,
        refresh_overview: function("refreshOverview")?,
        localize_message: function("localizeMessage")?,
        prompt: steps::agent_prompt(&window().location().origin()?, english),
        access: RefCell::default(),
        token: RefCell::default(),
        busy: Cell::new(false),
    });
    page.mount_view(&login_href);
    let click = Closure::<dyn Fn(Event)>::new({
        let page = page.clone();
        move |event: Event| {
            if let Some(action) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.get_attribute("data-join-action"))
            {
                page.handle_action(&action);
            }
        }
    });
    let input = Closure::<dyn Fn(Event)>::new({
        let page = page.clone();
        move |_| page.update_buttons()
    });
    page.root
        .add_event_listener_with_callback("click", click.as_ref().unchecked_ref())?;
    page.root
        .add_event_listener_with_callback("input", input.as_ref().unchecked_ref())?;
    Ok(Join { page, click, input })
}
