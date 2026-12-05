use crate::{
    browser::translated,
    task_draft::{SCHEMA, decode, envelope},
};
use js_sys::{Function, JSON};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{HtmlElement, Storage, Window};

#[wasm_bindgen]
pub struct DraftAutosave {
    state: Rc<Autosave>,
    flush: Closure<dyn FnMut()>,
}

struct Autosave {
    window: Window,
    storage: Storage,
    capture: Function,
    translate: Function,
    status: HtmlElement,
    ready: Cell<bool>,
    dirty: Cell<bool>,
    timer: Cell<Option<i32>>,
}

#[wasm_bindgen]
impl DraftAutosave {
    #[wasm_bindgen(constructor)]
    pub fn new(
        storage: Storage,
        capture: Function,
        translate: Function,
        status: HtmlElement,
    ) -> Result<Self, JsValue> {
        let window = status
            .owner_document()
            .and_then(|document| document.default_view())
            .ok_or_else(|| JsValue::from_str("Missing draft window"))?;
        let state = Rc::new(Autosave {
            window,
            storage,
            capture,
            translate,
            status,
            ready: Cell::new(false),
            dirty: Cell::new(false),
            timer: Cell::new(None),
        });
        let weak = Rc::downgrade(&state);
        let flush = Closure::new(move || {
            if let Some(state) = weak.upgrade() {
                state.save();
            }
        });
        Ok(Self { state, flush })
    }

    #[wasm_bindgen(getter)]
    pub fn ready(&self) -> bool {
        self.state.ready.get()
    }

    #[wasm_bindgen(setter)]
    pub fn set_ready(&self, ready: bool) {
        self.state.ready.set(ready);
        if !ready {
            self.state.cancel_timer();
            self.state.dirty.set(false);
        }
    }

    pub fn changed(&self) -> Result<(), JsValue> {
        let state = &self.state;
        if state.ready.get() {
            state.dirty.set(true);
            state.report("草稿待保存", false);
            state.cancel_timer();
            let id = state
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    self.flush.as_ref().unchecked_ref(),
                    250,
                )?;
            state.timer.set(Some(id));
        }
        Ok(())
    }

    pub fn save(&self) {
        self.state.save();
    }

    pub fn restore(&self, apply: Function) -> bool {
        let state = &self.state;
        let stored = match state.storage.get_item(SCHEMA) {
            Ok(Some(stored)) if !stored.is_empty() => stored,
            Ok(_) => return false,
            Err(_) => {
                state.report("草稿保存不可用", true);
                return false;
            }
        };
        match JSON::parse(&stored)
            .and_then(decode)
            .and_then(|draft| apply.call1(&JsValue::UNDEFINED, draft.as_ref()))
        {
            Ok(_) => {
                state.report("已恢复草稿", false);
                true
            }
            Err(_) => {
                let _ = state.storage.remove_item(SCHEMA);
                state.report("草稿未恢复", true);
                false
            }
        }
    }

    pub fn reset(&self) {
        let state = &self.state;
        if state.storage.remove_item(SCHEMA).is_ok() {
            state.report("草稿已重置", false);
        } else {
            state.report("草稿保存不可用", true);
        }
    }
}

impl Drop for DraftAutosave {
    fn drop(&mut self) {
        self.state.cancel_timer();
    }
}

impl Autosave {
    fn cancel_timer(&self) {
        if let Some(id) = self.timer.take() {
            self.window.clear_timeout_with_handle(id);
        }
    }

    fn save(&self) {
        self.cancel_timer();
        if !self.ready.get() || !self.dirty.get() {
            return;
        }
        match self
            .capture
            .call0(&JsValue::UNDEFINED)
            .and_then(envelope)
            .and_then(|draft| JSON::stringify(draft.as_ref()))
            .and_then(|serialized| self.storage.set_item(SCHEMA, &String::from(serialized)))
        {
            Ok(()) => {
                self.dirty.set(false);
                self.report("草稿已存于此标签页", false);
            }
            Err(_) => {
                // An older stored draft must not replace the latest edits on refresh.
                let _ = self.storage.remove_item(SCHEMA);
                self.report("草稿未保存", true);
            }
        }
    }

    fn report(&self, key: &str, warning: bool) {
        let text = translated(&self.translate, key, &[]);
        self.status.set_text_content(Some(&text));
        let _ = self
            .status
            .class_list()
            .toggle_with_force("warning", warning);
    }
}
