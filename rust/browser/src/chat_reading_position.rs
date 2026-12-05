//! Preserve a message anchor while the conversation redraws and its content resizes.
use crate::browser::Listener;
use js_sys::Reflect;
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    AddEventListenerOptions, Element, Event, EventTarget, HtmlButtonElement, HtmlElement,
    ResizeObserver, Window,
};

const REVEAL_EVENT: &str = "chat-reading-reveal";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Position {
    #[serde(
        default,
        deserialize_with = "message_id",
        skip_serializing_if = "Option::is_none"
    )]
    message_id: Option<String>,
    offset: f64,
    at_bottom: bool,
}

fn message_id<'de, D: Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    String::deserialize(de).map(Some)
}

impl Position {
    fn bottom() -> Self {
        Self {
            message_id: None,
            offset: 0.0,
            at_bottom: true,
        }
    }
}

struct Reading {
    window: Window,
    thread: HtmlElement,
    latest: HtmlButtonElement,
    scope: RefCell<String>,
    id: RefCell<String>,
    position: RefCell<Position>,
    applying: Cell<bool>,
    frame: Cell<Option<i32>>,
    save_timer: Cell<Option<i32>>,
    settle: Closure<dyn FnMut()>,
    persist: Closure<dyn FnMut()>,
}

impl Reading {
    fn key(&self) -> String {
        format!(
            "theorem-os.chat-reading.{}.{}",
            self.scope.borrow(),
            self.id.borrow()
        )
    }

    fn saved_position(&self) -> Option<Position> {
        let storage = self.window.session_storage().ok()??;
        let saved = storage.get_item(&self.key()).ok()??;
        let position: Position = serde_json::from_str(&saved).ok()?;
        position.offset.is_finite().then_some(position)
    }

    fn cancel_save(&self) {
        if let Some(timer) = self.save_timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule_save(&self) {
        self.cancel_save();
        self.save_timer.set(
            self.window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    self.persist.as_ref().unchecked_ref(),
                    200,
                )
                .ok(),
        );
    }

    fn save(&self) {
        self.cancel_save();
        if self.id.borrow().is_empty() {
            return;
        }
        if let Ok(Some(storage)) = self.window.session_storage()
            && let Ok(saved) = serde_json::to_string(&*self.position.borrow())
        {
            let _ = storage.set_item(&self.key(), &saved);
        }
    }

    fn capture(&self, bottom: Option<bool>) {
        if self.measure(bottom) || self.save_timer.get().is_some() {
            self.save();
        }
    }

    fn measure(&self, bottom: Option<bool>) -> bool {
        let id = self.id.borrow();
        if id.is_empty() || self.applying.get() || self.thread.client_height() == 0 {
            return false;
        }
        let Some(content) = self.thread.first_element_child() else {
            return false;
        };
        if content.get_attribute("data-conversation").as_deref() != Some(id.as_str())
            || !content
                .first_element_child()
                .is_some_and(|node| node.has_attribute("data-message-id"))
        {
            return false;
        }
        if bottom.unwrap_or_else(|| self.near_bottom()) {
            self.position.replace(Position::bottom());
            return true;
        }

        let top = self.thread.get_bounding_client_rect().top();
        // The direct child messages are ordered vertically, so find the first visible one by its lower edge.
        let children = content.children();
        let mut start = 0;
        let mut end = children.length();
        while start < end {
            let middle = start + (end - start) / 2;
            let Some(node) = children.item(middle) else {
                break;
            };
            if node.get_bounding_client_rect().bottom() <= top + 1.0 {
                start = middle + 1;
            } else {
                end = middle;
            }
        }
        let anchor = children.item(start).and_then(|node| {
            let message_id = node
                .get_attribute("data-message-id")
                .filter(|id| !id.is_empty())?;
            Some((message_id, node.get_bounding_client_rect().top() - top))
        });
        let (message_id, offset) = anchor.map_or((None, 0.0), |(id, offset)| (Some(id), offset));
        self.position.replace(Position {
            message_id,
            offset,
            at_bottom: false,
        });
        true
    }

    fn restore(&self) {
        if self.thread.client_height() == 0
            || self
                .thread
                .query_selector("[data-message-id]")
                .ok()
                .flatten()
                .is_none()
        {
            self.update_button();
            return;
        }
        self.applying.set(true);
        let position = self.position.borrow();
        if position.at_bottom {
            self.thread.set_scroll_top(self.thread.scroll_height());
        } else if let Some(id) = &position.message_id {
            let selector = format!("[data-message-id=\"{}\"]", web_sys::css::escape(id));
            if let Ok(Some(node)) = self.thread.query_selector(&selector) {
                let offset = node.get_bounding_client_rect().top()
                    - self.thread.get_bounding_client_rect().top()
                    - position.offset;
                let _ = Reflect::set(
                    self.thread.as_ref(),
                    &"scrollTop".into(),
                    &(self.scroll_top() + offset).into(),
                );
            }
        }
        self.update_button();
        self.cancel_frame();
        self.frame.set(
            self.window
                .request_animation_frame(self.settle.as_ref().unchecked_ref())
                .ok(),
        );
        if self.frame.get().is_none() {
            self.applying.set(false);
        }
    }

    fn cancel_frame(&self) {
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
    }

    fn revealed(&self) {
        self.applying.set(false);
        self.capture(Some(false));
        self.restore();
    }

    fn bottom(&self) {
        self.position.replace(Position::bottom());
        self.restore();
        self.save();
    }

    fn scroll_top(&self) -> f64 {
        // scrollTop can have a fractional value at browser zoom levels.
        Reflect::get(self.thread.as_ref(), &"scrollTop".into())
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or_else(|| f64::from(self.thread.scroll_top()))
    }

    fn near_bottom(&self) -> bool {
        f64::from(self.thread.scroll_height() - self.thread.client_height()) - self.scroll_top()
            < 80.0
    }

    fn update_button(&self) {
        if self.id.borrow().is_empty() || self.thread.client_height() == 0 || self.near_bottom() {
            self.latest.set_hidden(true);
            return;
        }
        let bounds = self.thread.get_bounding_client_rect();
        let reading_process = self
            .thread
            .query_selector_all("[data-thinking-process][open] .thinking-body")
            .ok()
            .is_some_and(|nodes| {
                (0..nodes.length()).any(|index| {
                    let Some(body) = nodes
                        .item(index)
                        .and_then(|node| node.dyn_into::<Element>().ok())
                    else {
                        return false;
                    };
                    let rect = body.get_bounding_client_rect();
                    rect.bottom().min(bounds.bottom()) - rect.top().max(bounds.top())
                        >= rect.height().min(80.0)
                })
            });
        self.latest.set_hidden(reading_process);
    }

    fn scrolled(&self, event: Event) {
        if event.target().as_ref() == Some(self.thread.unchecked_ref::<EventTarget>()) {
            if self.applying.get() {
                return;
            }
            if self.measure(None) {
                self.schedule_save();
            }
        }
        self.update_button();
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.cancel_save();
        self.cancel_frame();
    }
}

struct PassiveListener {
    target: EventTarget,
    event: &'static str,
    capture: bool,
    callback: Closure<dyn FnMut(Event)>,
}

impl PassiveListener {
    fn new(
        target: EventTarget,
        event: &'static str,
        capture: bool,
        callback: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let callback = Closure::new(callback);
        let options = AddEventListenerOptions::new();
        options.set_passive(true);
        options.set_capture(capture);
        target.add_event_listener_with_callback_and_add_event_listener_options(
            event,
            callback.as_ref().unchecked_ref(),
            &options,
        )?;
        Ok(Self {
            target,
            event,
            capture,
            callback,
        })
    }
}

impl Drop for PassiveListener {
    fn drop(&mut self) {
        let _ = self.target.remove_event_listener_with_callback_and_bool(
            self.event,
            self.callback.as_ref().unchecked_ref(),
            self.capture,
        );
    }
}

#[wasm_bindgen]
pub struct ChatReadingPosition {
    state: Rc<Reading>,
    content: Option<Element>,
    observer: ResizeObserver,
    _resize: Closure<dyn FnMut()>,
    _listeners: Vec<Listener>,
    _passive: Vec<PassiveListener>,
}

#[wasm_bindgen]
impl ChatReadingPosition {
    #[wasm_bindgen(constructor)]
    pub fn new(
        thread: HtmlElement,
        latest: HtmlButtonElement,
        scope: String,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let state = Rc::new_cyclic(|weak: &Weak<Reading>| {
            let settle = weak.clone();
            let persist = weak.clone();
            Reading {
                window: window.clone(),
                thread: thread.clone(),
                latest: latest.clone(),
                scope: RefCell::new(scope),
                id: RefCell::default(),
                position: RefCell::new(Position::bottom()),
                applying: Cell::new(false),
                frame: Cell::new(None),
                save_timer: Cell::new(None),
                settle: Closure::new(move || {
                    if let Some(state) = settle.upgrade() {
                        state.frame.set(None);
                        state.applying.set(false);
                    }
                }),
                persist: Closure::new(move || {
                    if let Some(state) = persist.upgrade() {
                        state.save();
                    }
                }),
            }
        });
        let resize_state = Rc::downgrade(&state);
        let resize = Closure::<dyn FnMut()>::new(move || {
            if let Some(state) = resize_state.upgrade() {
                state.restore();
            }
        });
        let observer = ResizeObserver::new(resize.as_ref().unchecked_ref())?;

        let mut passive = vec![PassiveListener::new(
            thread.clone().into(),
            "scroll",
            true,
            {
                let state = state.clone();
                move |event| state.scrolled(event)
            },
        )?];
        for event in ["wheel", "touchstart", "pointerdown", "keydown"] {
            let state = state.clone();
            passive.push(PassiveListener::new(
                thread.clone().into(),
                event,
                false,
                move |_| {
                    state.applying.set(false);
                },
            )?);
        }
        let listeners = vec![
            Listener::with_capture(thread.clone().into(), "toggle", true, {
                let state = state.clone();
                move |_| state.update_button()
            })?,
            Listener::new(thread.into(), REVEAL_EVENT, {
                let state = state.clone();
                move |_| state.revealed()
            })?,
            Listener::new(latest.into(), "click", {
                let state = state.clone();
                move |_| state.bottom()
            })?,
            Listener::new(window.into(), "pagehide", {
                let state = state.clone();
                move |_| state.capture(None)
            })?,
        ];
        Ok(Self {
            state,
            content: None,
            observer,
            _resize: resize,
            _listeners: listeners,
            _passive: passive,
        })
    }

    pub fn bind(&self, scope: String) {
        self.state.cancel_save();
        self.state.id.borrow_mut().clear();
        self.state.scope.replace(scope);
        self.state.position.replace(Position::bottom());
        self.state.update_button();
    }

    pub fn select(&self, id: String) {
        if id == *self.state.id.borrow() {
            return;
        }
        self.capture(None);
        self.state.id.replace(id);
        self.state
            .position
            .replace(self.state.saved_position().unwrap_or_else(Position::bottom));
    }

    pub fn capture(&self, at_bottom: Option<bool>) {
        self.state.capture(at_bottom);
    }

    pub fn revealed(&self) {
        self.state.revealed();
    }

    pub fn rendered(&mut self) {
        let content = self.state.thread.first_element_child();
        if content != self.content {
            self.observer.disconnect();
            if let Some(content) = &content {
                self.observer.observe(content);
            }
            self.content = content;
        }
        self.state.restore();
    }

    pub fn bottom(&self) {
        self.state.bottom();
    }
}

impl Drop for ChatReadingPosition {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}
