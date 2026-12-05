mod view;

use crate::browser::{Listener, translated};
use js_sys::{Array, Function, Intl::DateTimeFormat, JsString, Object, Promise, Reflect};
use serde::Deserialize;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Element, Event, FocusEvent, HtmlDetailsElement, HtmlElement, HtmlInputElement, KeyboardEvent,
    MouseEvent, Node, ScrollIntoViewOptions, ScrollLogicalPosition,
};

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    items: Vec<Conversation>,
    runs: Vec<Run>,
    records: Vec<Record>,
    selected_id: String,
    failed: bool,
    record_limit: u32,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Conversation {
    id: String,
    title: String,
    updated_at: String,
    run_id: Option<String>,
    formalization_id: Option<String>,
    answering: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: String,
    awaiting: bool,
    active: bool,
    failed: bool,
    accepted: bool,
    phase: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    original: String,
    status: String,
    human_review: bool,
    run_id: Option<String>,
}

impl Record {
    fn active(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Rename,
    Delete,
    Record,
}

struct Edit {
    id: String,
    action: Action,
    title: String,
    group: Option<view::Group>,
    trigger: HtmlElement,
    form: HtmlElement,
    busy: bool,
}

struct History {
    root: HtmlElement,
    translate: Function,
    callback: Function,
    rich: Function,
    time: Function,
    snapshot: Snapshot,
    edit: Option<Edit>,
    notice: String,
}

#[wasm_bindgen]
pub struct ChatHistoryView {
    history: Rc<RefCell<History>>,
    _listeners: Vec<Listener>,
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn scroll_nearest(element: &Element) {
    let options = ScrollIntoViewOptions::new();
    options.set_block(ScrollLogicalPosition::Nearest);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

#[wasm_bindgen]
impl ChatHistoryView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        translate: Function,
        callback: Function,
        rich: Function,
        locale: &str,
    ) -> Result<Self, JsValue> {
        let options = Object::new();
        for (key, value) in [
            ("month", "short"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            Reflect::set(&options, &key.into(), &value.into())?;
        }
        let time = DateTimeFormat::new(&Array::of1(&locale.into()), &options).format();
        let history = History {
            root,
            translate,
            callback,
            rich,
            time,
            snapshot: Snapshot::default(),
            edit: None,
            notice: String::new(),
        };
        history.mount()?;
        let history = Rc::new(RefCell::new(history));
        let mut listeners = Vec::new();
        for (name, capture) in [
            ("click", false),
            ("input", false),
            ("keydown", false),
            ("submit", false),
            ("toggle", true),
            ("focusout", false),
        ] {
            let state = Rc::downgrade(&history);
            listeners.push(Listener::with_capture(
                history.borrow().root.clone().into(),
                name,
                capture,
                move |event| {
                    if let Some(state) = state.upgrade() {
                        report(History::event(&state, name, event));
                    }
                },
            )?);
        }
        Ok(Self {
            history,
            _listeners: listeners,
        })
    }

    pub fn update(&self, snapshot: &str) -> Result<(), JsValue> {
        let snapshot = serde_json::from_str(snapshot)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        let mut history = self.history.borrow_mut();
        history.snapshot = snapshot;
        history.draw()
    }

    pub fn clear(&self) -> Result<(), JsValue> {
        let mut history = self.history.borrow_mut();
        history.snapshot = Snapshot::default();
        history.close_edit(false)?;
        history.notice.clear();
        history.mount()
    }
}

impl History {
    fn label(&self, key: &str) -> String {
        translated(&self.translate, key, &[])
    }

    fn query(&self, selector: &str) -> Option<Element> {
        self.root.query_selector(selector).ok().flatten()
    }

    fn callback(&self) -> Function {
        self.callback.clone()
    }

    fn event(state: &Rc<RefCell<Self>>, name: &str, event: Event) -> Result<(), JsValue> {
        let Some(target) = target(&event) else {
            return Ok(());
        };
        match name {
            "input" => {
                let mut view = state.borrow_mut();
                if target.has_attribute("data-chat-search") {
                    return view.draw();
                }
                if target.has_attribute("data-chat-title")
                    && let Some(edit) = view.edit.as_mut()
                    && let Some(input) = target.dyn_ref::<HtmlInputElement>()
                {
                    edit.title = input.value();
                    view.draw_edit()?;
                }
            }
            "keydown"
                if event
                    .dyn_ref::<KeyboardEvent>()
                    .is_some_and(|key| key.key() == "Escape" && !key.is_composing()) =>
            {
                let mut view = state.borrow_mut();
                if let Some(edit) = &view.edit
                    && edit.form.contains(Some(&target))
                    && !edit.busy
                {
                    event.prevent_default();
                    event.stop_propagation();
                    view.close_edit(true)?;
                    view.draw()?;
                }
            }
            "toggle" => {
                if let Some(details) = target.dyn_ref::<HtmlDetailsElement>()
                    && details.open()
                {
                    if details.id() == "chat-problem-records" {
                        let callback = state.borrow().callback();
                        callback.call1(&JsValue::UNDEFINED, &"records".into())?;
                    } else if let Some(menu) = details.query_selector(".chat-history-menu")? {
                        scroll_nearest(&menu);
                    }
                }
            }
            "focusout" => {
                if let Some(menu) = target
                    .closest(".chat-history-actions")?
                    .and_then(|el| el.dyn_into::<HtmlDetailsElement>().ok())
                    && let Some(next) = event
                        .dyn_ref::<FocusEvent>()
                        .and_then(FocusEvent::related_target)
                        .and_then(|node| node.dyn_into::<Node>().ok())
                    && !menu.contains(Some(&next))
                {
                    menu.set_open(false);
                }
            }
            "submit" if target.class_list().contains("chat-history-edit") => {
                event.prevent_default();
                Self::submit(state, &target)?;
            }
            "click" => Self::click(state, &event, &target)?,
            _ => {}
        }
        Ok(())
    }

    fn click(state: &Rc<RefCell<Self>>, event: &Event, target: &Element) -> Result<(), JsValue> {
        if let Some(link) = target.closest("a.chat-history-item")?
            && let Some(mouse) = event.dyn_ref::<MouseEvent>()
        {
            if mouse.button() == 0
                && !mouse.ctrl_key()
                && !mouse.meta_key()
                && !mouse.shift_key()
                && !mouse.alt_key()
            {
                event.prevent_default();
                let id = link
                    .closest("[data-chat-row]")?
                    .and_then(|row| row.get_attribute("data-chat-row"))
                    .unwrap_or_default();
                let callback = state.borrow().callback();
                callback.call2(&JsValue::UNDEFINED, &"open".into(), &id.into())?;
            }
            return Ok(());
        }
        if target.closest("[data-chat-history-retry]")?.is_some() {
            let callback = state.borrow().callback();
            callback.call1(&JsValue::UNDEFINED, &"retry".into())?;
            return Ok(());
        }
        let mut view = state.borrow_mut();
        if view.edit.as_ref().is_some_and(|edit| edit.busy) {
            return Ok(());
        }
        if target.closest("[data-chat-history-cancel]")?.is_some() {
            view.close_edit(true)?;
            return view.draw();
        }
        if let Some(button) =
            target.closest("[data-chat-rename], [data-chat-delete], [data-chat-delete-record]")?
        {
            view.start_edit(button)?;
        }
        Ok(())
    }

    fn submit(state: &Rc<RefCell<Self>>, form: &Element) -> Result<(), JsValue> {
        let (callback, action, id, title) = {
            let mut view = state.borrow_mut();
            let Some(edit) = view
                .edit
                .as_mut()
                .filter(|edit| edit.form.unchecked_ref::<Element>() == form && !edit.busy)
            else {
                return Ok(());
            };
            if edit.title.trim().is_empty() {
                return Ok(());
            }
            edit.busy = true;
            let (action, id, title) = (edit.action, edit.id.clone(), edit.title.clone());
            view.draw_edit()?;
            (view.callback(), action, id, title)
        };
        let action_name = match action {
            Action::Rename => "rename",
            Action::Delete => "delete",
            Action::Record => "deleteRecord",
        };
        let result = callback.call3(
            &JsValue::UNDEFINED,
            &action_name.into(),
            &id.into(),
            &title.into(),
        );
        let state = Rc::downgrade(state);
        let form = form.clone();
        spawn_local(async move {
            let result = match result {
                Ok(value) => JsFuture::from(Promise::resolve(&value)).await,
                Err(error) => Err(error),
            };
            if let Some(state) = state.upgrade() {
                report(state.borrow_mut().complete(&form, result, action));
            }
        });
        Ok(())
    }

    fn complete(
        &mut self,
        form: &Element,
        result: Result<JsValue, JsValue>,
        action: Action,
    ) -> Result<(), JsValue> {
        let Some(edit) = self
            .edit
            .as_mut()
            .filter(|edit| edit.form.unchecked_ref::<Element>() == form)
        else {
            return Ok(());
        };
        edit.busy = false;
        match result {
            Ok(_) => {
                if action == Action::Record {
                    self.notice = self.label("题目记录已删除，对话仍保留。");
                }
                self.close_edit(true)?;
                self.draw()
            }
            Err(error) => {
                let message = Reflect::get(&error, &"message".into())
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_else(|| String::from(JsString::from(error)));
                if let Some(note) = edit.form.query_selector("[role=alert]")? {
                    note.set_text_content(Some(&message));
                    note.remove_attribute("hidden")?;
                }
                self.draw_edit()
            }
        }
    }
}
