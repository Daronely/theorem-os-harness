use crate::{
    browser::Listener,
    markup_text::escape_html as escape,
    research_mutation::ResearchMutation,
    research_page::{Context, Mounted, element, field},
};
use js_sys::{Date, JSON, Object, encode_uri_component};
use serde::Deserialize;
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, HtmlButtonElement, HtmlElement, RequestInit};

const ENDPOINT: &str = "/api/research/asset-follows";
const POLL_MS: f64 = 15_000.0;

#[derive(Deserialize, PartialEq)]
struct Follows {
    items: Vec<Follow>,
    updates: Vec<Update>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Follow {
    asset_id: String,
    available: bool,
    title: Option<String>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Update {
    asset_id: String,
    title: String,
    from_version: String,
    to_version: String,
    release_notes: Option<String>,
}

struct Panel {
    context: Context,
    section: Element,
    updates: Element,
    management: HtmlElement,
    follows: Element,
    error: HtmlElement,
    retry: HtmlElement,
    status: HtmlElement,
    data: RefCell<Option<Follows>>,
    read: RefCell<Option<AbortController>>,
    write: AbortController,
    mutation: RefCell<ResearchMutation>,
    busy: Cell<bool>,
    timer: Cell<Option<i32>>,
    resume_at: Cell<f64>,
    paused: Cell<bool>,
    tick: Closure<dyn FnMut()>,
}

pub(super) fn mount(root: &Element, context: Context) -> Result<Mounted, JsValue> {
    let section = context.document.create_element("section")?;
    section.set_id("asset-updates");
    section.set_class_name("research-panel");
    section.set_inner_html(&format!(
        r#"<div class="research-section-head"><div><h2>{title}</h2></div></div>
<p class="research-error" role="alert" data-asset-update-error hidden></p>
<button class="text-button" type="button" data-asset-update-retry hidden>{retry}</button>
<div data-asset-update-list></div>
<p class="research-status" data-asset-update-status hidden></p>
<details data-asset-update-manage hidden><summary>{manage}</summary><div data-asset-update-follows></div></details>"#,
        title = context.text("关注成果的新版本", "New releases you follow"),
        retry = context.text("重新读取", "Try again"),
        manage = context.text("管理关注", "Manage followed assets"),
    ));
    let updates = element(&section, "[data-asset-update-list]")?;
    let management = element(&section, "[data-asset-update-manage]")?.dyn_into()?;
    let follows = element(&section, "[data-asset-update-follows]")?;
    let error = element(&section, "[data-asset-update-error]")?.dyn_into()?;
    let retry = element(&section, "[data-asset-update-retry]")?.dyn_into()?;
    let status = element(&section, "[data-asset-update-status]")?.dyn_into()?;
    let write = AbortController::new()?;
    let state = Rc::new_cyclic(|weak: &std::rc::Weak<Panel>| {
        let weak = weak.clone();
        Panel {
            context,
            section,
            updates,
            management,
            follows,
            error,
            retry,
            status,
            data: RefCell::default(),
            read: RefCell::default(),
            write,
            mutation: RefCell::default(),
            busy: Cell::default(),
            timer: Cell::default(),
            resume_at: Cell::default(),
            paused: Cell::default(),
            tick: Closure::new(move || {
                if let Some(state) = weak.upgrade() {
                    state.timer.take();
                    if state.context.document.hidden() {
                        state.paused.set(true);
                    } else {
                        state.refresh();
                    }
                }
            }),
        }
    });
    let weak = Rc::downgrade(&state);
    let click = Listener::new(state.section.clone().into(), "click", move |event| {
        let Some(state) = weak.upgrade() else { return };
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|target| target.closest("button").ok().flatten())
        else {
            return;
        };
        if button.has_attribute("data-asset-update-retry") {
            state.refresh();
        } else if let Some(asset) = button.get_attribute("data-asset-id") {
            state.update_follow(asset, button.get_attribute("data-read-version"));
        }
    })?;
    let weak = Rc::downgrade(&state);
    let visible = Listener::new(
        state.context.document.clone().into(),
        "visibilitychange",
        move |_| {
            if let Some(state) = weak.upgrade()
                && state.paused.get()
                && !state.context.document.hidden()
            {
                state.schedule();
            }
        },
    )?;
    root.append_child(&state.section)?;
    state.refresh();
    Ok(Mounted::new((state, click, visible)))
}

impl Panel {
    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.context.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&self) {
        self.clear_timer();
        self.paused.set(self.context.document.hidden());
        if !self.paused.get() {
            let delay = (self.resume_at.get() - Date::now()).max(0.0).ceil() as i32;
            self.timer.set(
                self.context
                    .window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        self.tick.as_ref().unchecked_ref(),
                        delay,
                    )
                    .ok(),
            );
        }
    }

    fn refresh(self: &Rc<Self>) {
        self.clear_timer();
        self.paused.set(false);
        if let Some(previous) = self.read.take() {
            previous.abort();
        }
        let controller = match AbortController::new() {
            Ok(controller) => controller,
            Err(error) => {
                self.show_read_error(Some(&error));
                return;
            }
        };
        let signal = controller.signal();
        self.read.replace(Some(controller));
        let context = self.context.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = context
                .request(ENDPOINT, Some(&signal))
                .await
                .and_then(|value| {
                    serde_json::from_value::<Follows>(value)
                        .map_err(|error| JsValue::from_str(&error.to_string()))
                });
            let Some(state) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            state.read.take();
            let mut retry_at = 0.0;
            match result {
                Ok(data) => {
                    let changed = state.data.borrow().as_ref() != Some(&data);
                    let rendered = if changed { state.render(&data) } else { Ok(()) };
                    match rendered {
                        Ok(()) => {
                            state.data.replace(Some(data));
                            state.show_read_error(None);
                        }
                        Err(error) => state.show_read_error(Some(&error)),
                    }
                }
                Err(error) => {
                    retry_at = field(&error, "retryAt").as_f64().unwrap_or_default();
                    if retry_at <= Date::now()
                        && matches!(
                            field(&error, "name").as_string().as_deref(),
                            Some("AbortError" | "ResearchSessionChangedError")
                        )
                        && context.transport.is_bound()
                    {
                        state.refresh();
                        return;
                    }
                    if matches!(error_status(&error), Some(401 | 403 | 404)) {
                        state.data.take();
                        state.updates.set_text_content(None);
                        state.follows.set_text_content(None);
                        state.management.set_hidden(true);
                    }
                    state.show_read_error(Some(&error));
                }
            }
            state.resume_at.set(if context.document.hidden() {
                retry_at
            } else {
                (Date::now() + POLL_MS).max(retry_at)
            });
            state.schedule();
        });
    }

    fn show_read_error(&self, error: Option<&JsValue>) {
        let message = error.map(|cause| self.error_message(cause));
        self.error.set_text_content(message.as_deref());
        self.error.set_hidden(error.is_none());
        self.retry.set_hidden(error.is_none());
    }

    fn error_message(&self, error: &JsValue) -> String {
        if field(error, "name") == "AbortError" {
            return self
                .context
                .text(
                    "登录状态已更新，请重试。当前输入已保留。",
                    "Your sign-in was renewed. Please retry. Your input is preserved.",
                )
                .into();
        }
        field(error, "message")
            .as_string()
            .or_else(|| error.as_string())
            .unwrap_or_else(|| {
                self.context
                    .text("请求失败，请重试。", "Request failed. Please retry.")
                    .into()
            })
    }

    fn update_follow(self: &Rc<Self>, asset: String, read_version: Option<String>) {
        let value = match read_version {
            Some(version) => json!({ "following": true, "readVersion": version }),
            None => json!({ "following": false }),
        };
        let url = format!("{ENDPOINT}/{}", encode(&asset));
        let request = JSON::parse(&value.to_string()).and_then(|value| {
            self.mutation.borrow_mut().begin(
                "POST".to_owned(),
                url,
                value.unchecked_ref::<Object>(),
            )
        });
        let packet = match request {
            Ok(Some(packet)) => packet,
            Ok(None) => return,
            Err(error) => {
                self.show_write_status(Some(&error));
                return;
            }
        };

        self.busy.set(true);
        self.status.set_hidden(true);
        let _ = self.sync_buttons();
        let transport = self.context.transport.clone();
        let signal = self.write.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let init = RequestInit::new();
            init.set_method(&packet.method);
            init.set_body(&packet.body.into());
            init.set_signal(Some(&signal));
            let result = transport.request(packet.url, init.unchecked_into()).await;
            let Some(state) = weak.upgrade() else { return };
            let error = result.as_ref().err();
            state
                .mutation
                .borrow_mut()
                .finish(result.is_ok(), error.and_then(error_status));
            state.busy.set(false);
            let _ = state.sync_buttons();
            state.show_write_status(error);
            if result.is_ok() {
                state.refresh();
            }
        });
    }

    fn show_write_status(&self, error: Option<&JsValue>) {
        let (class, role, text) = match error {
            Some(error) => ("research-error", "alert", self.error_message(error)),
            None => (
                "research-status",
                "status",
                self.context.text("已保存。", "Saved.").to_owned(),
            ),
        };
        self.status.set_class_name(class);
        let _ = self.status.set_attribute("role", role);
        self.status.set_text_content(Some(&text));
        self.status.set_hidden(false);
    }

    fn sync_buttons(&self) -> Result<(), JsValue> {
        let nodes = self.section.query_selector_all("button[data-asset-id]")?;
        for index in 0..nodes.length() {
            if let Some(button) = nodes
                .item(index)
                .and_then(|node| node.dyn_into::<HtmlButtonElement>().ok())
            {
                button.set_disabled(self.busy.get());
            }
        }
        Ok(())
    }

    fn render(&self, data: &Follows) -> Result<(), JsValue> {
        let ctx = &self.context;
        let mut html = String::new();
        for (index, update) in data.updates.iter().enumerate() {
            let href = ctx.context_href(&format!(
                "library.html?entry={}&version={}&compareFrom={}&compareTo={}#release-comparison",
                encode(&update.asset_id),
                encode(&update.to_version),
                encode(&update.from_version),
                encode(&update.to_version),
            ));
            let notes = if update
                .release_notes
                .as_deref()
                .is_some_and(|notes| !notes.is_empty())
            {
                format!(r#"<div data-update-notes="{index}"></div>"#)
            } else {
                String::new()
            };
            write!(
                html,
                r#"<article class="research-event">
<a href="{href}"><span data-update-title="{index}"></span> · {from} → {to}</a>
{notes}<div class="research-actions">
<a class="text-button" href="{href}">{compare}</a>
<button class="text-button" type="button" data-asset-id="{id}" data-read-version="{to}">{mark}</button>
</div></article>"#,
                href = escape(&href),
                from = escape(&update.from_version),
                to = escape(&update.to_version),
                id = escape(&update.asset_id),
                compare = ctx.text("查看版本差异", "Compare releases"),
                mark = ctx.text("标为已读", "Mark as read"),
            ).unwrap();
        }
        if data.updates.is_empty() {
            let empty = if data.items.is_empty() {
                ctx.text(
                    "在数学库版本页关注成果，新版本会显示在这里。",
                    "Follow an asset in Library to see new releases here.",
                )
            } else {
                ctx.text(
                    "关注成果暂时没有未读更新。",
                    "No unread releases from the assets you follow.",
                )
            };
            write!(html, r#"<p class="research-empty">{empty}</p>"#).unwrap();
        }
        self.updates.set_inner_html(&html);
        for (index, update) in data.updates.iter().enumerate() {
            let title = element(&self.updates, &format!("[data-update-title='{index}']"))?;
            ctx.prose.render_route(&title, &update.title, false)?;
            if let Some(notes) = self
                .updates
                .query_selector(&format!("[data-update-notes='{index}']"))?
            {
                ctx.prose.render_route(
                    &notes,
                    update.release_notes.as_deref().unwrap_or_default(),
                    true,
                )?;
            }
        }

        html.clear();
        for (index, item) in data.items.iter().enumerate() {
            let link = if item.available {
                let href =
                    ctx.context_href(&format!("library.html?entry={}", encode(&item.asset_id)));
                format!(
                    r#"<a href="{}" data-followed-title="{index}"></a>"#,
                    escape(&href)
                )
            } else {
                format!(
                    "<span>{}</span>",
                    ctx.text("成果已不可访问", "Asset is unavailable")
                )
            };
            write!(
                html,
                r#"<div class="research-actions">{link}
<button class="text-button" type="button" data-asset-id="{id}">{unfollow}</button></div>"#,
                id = escape(&item.asset_id),
                unfollow = ctx.text("取消关注", "Unfollow"),
            )
            .unwrap();
        }
        self.follows.set_inner_html(&html);
        self.management.set_hidden(data.items.is_empty());
        for (index, item) in data
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.available)
        {
            let node = element(&self.follows, &format!("[data-followed-title='{index}']"))?;
            ctx.prose
                .render_route(&node, item.title.as_deref().unwrap_or_default(), false)?;
        }
        self.sync_buttons()
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        self.clear_timer();
        if let Some(read) = self.read.take() {
            read.abort();
        }
        self.write.abort();
        self.section.remove();
    }
}

fn error_status(error: &JsValue) -> Option<u16> {
    field(error, "status").as_f64().map(|status| status as u16)
}

fn encode(value: &str) -> String {
    String::from(encode_uri_component(value))
}
