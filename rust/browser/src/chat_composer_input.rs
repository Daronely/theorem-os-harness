use crate::browser::Listener;
use js_sys::{Function, JsString};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, HtmlButtonElement, HtmlDetailsElement, HtmlElement, HtmlFormElement,
    HtmlTextAreaElement, KeyboardEvent,
};

#[wasm_bindgen]
pub fn chat_composer_has_text(text: &str) -> bool {
    JsString::from(text).trim().length() > 0
}

#[wasm_bindgen]
pub fn chat_composer_can_send(
    has_input: bool,
    model: &str,
    has_conversation: bool,
    configured_problem: bool,
    available: bool,
    missing_key: bool,
) -> bool {
    has_input
        && chat_composer_has_text(model)
        && (has_conversation || configured_problem)
        && available
        && !missing_key
}

#[derive(Clone, Copy, Default)]
struct Controls {
    new_problem: bool,
    can_send: bool,
    prompt_for_key: bool,
}

/// The composer keeps the same textarea and listeners as the surrounding view updates.
#[wasm_bindgen]
pub struct ChatComposerInput {
    input: HtmlTextAreaElement,
    form: HtmlFormElement,
    controls: Rc<Cell<Controls>>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ChatComposerInput {
    #[wasm_bindgen(constructor)]
    pub fn new(
        input: HtmlTextAreaElement,
        change: Function,
        send: Function,
        stop: Function,
    ) -> Result<Self, JsValue> {
        let form = input.form().ok_or("Missing chat composer form")?;
        let window = web_sys::window().ok_or("Missing browser window")?;
        let controls = Rc::new(Cell::new(Controls::default()));
        let composing = Rc::new(Cell::new(false));
        let listeners = vec![
            Listener::new(form.clone().into(), "submit", |event| {
                event.prevent_default()
            })?,
            Listener::new(input.clone().into(), "input", {
                let input = input.clone();
                move |_| {
                    let _ = change.call1(&JsValue::UNDEFINED, &input.value().into());
                }
            })?,
            Listener::new(input.clone().into(), "compositionstart", {
                let composing = composing.clone();
                move |_| composing.set(true)
            })?,
            Listener::new(input.clone().into(), "compositionend", {
                let composing = composing.clone();
                move |_| composing.set(false)
            })?,
            Listener::new(input.clone().into(), "keydown", {
                let send = send.clone();
                let form = form.clone();
                let controls = controls.clone();
                move |event| {
                    let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
                        return;
                    };
                    let state = controls.get();
                    if key.key() != "Enter"
                        || key.shift_key()
                        || key.alt_key()
                        || key.is_composing()
                        || composing.get()
                        || key.key_code() == 229
                        || state.new_problem != (key.ctrl_key() || key.meta_key())
                        || window
                            .match_media("(pointer: coarse)")
                            .ok()
                            .flatten()
                            .is_some_and(|query| query.matches())
                    {
                        return;
                    }
                    key.prevent_default();
                    if state.can_send {
                        let _ = send.call0(&JsValue::UNDEFINED);
                    } else if state.prompt_for_key {
                        let _ = focus_key(&form);
                    }
                }
            })?,
            Listener::new(form.clone().into(), "click", {
                let form = form.clone();
                let controls = controls.clone();
                move |event| {
                    let Some(target) = event
                        .target()
                        .and_then(|node| node.dyn_into::<Element>().ok())
                    else {
                        return;
                    };
                    let Ok(Some(button)) = target.closest("#formalize-start, #chat-stop") else {
                        return;
                    };
                    let button: HtmlButtonElement = button.unchecked_into();
                    if button.disabled() {
                        return;
                    }
                    if button.id() == "chat-stop" {
                        let _ = stop.call0(&JsValue::UNDEFINED);
                    } else if controls.get().can_send && form.report_validity() {
                        let _ = send.call0(&JsValue::UNDEFINED);
                    }
                }
            })?,
        ];
        Ok(Self {
            input,
            form,
            controls,
            _listeners: listeners,
        })
    }

    pub fn update(&self, new_problem: bool, can_send: bool, prompt_for_key: bool) {
        self.controls.set(Controls {
            new_problem,
            can_send,
            prompt_for_key,
        });
    }

    pub fn resize(&self, compact: bool) -> Result<(), JsValue> {
        let style = self.input.style();
        style.set_property("height", "auto")?;
        let height = self
            .input
            .scroll_height()
            .clamp(if compact { 56 } else { 92 }, 260);
        style.set_property("height", &format!("{height}px"))
    }

    pub fn configure_key(&self) -> Result<(), JsValue> {
        focus_key(&self.form)
    }
}

fn focus_key(form: &HtmlFormElement) -> Result<(), JsValue> {
    if let Some(settings) = form.query_selector("#formalize-settings")? {
        settings
            .unchecked_into::<HtmlDetailsElement>()
            .set_open(true);
    }
    if let Some(input) = form.query_selector("#formalize-key")? {
        input.unchecked_into::<HtmlElement>().focus()?;
    }
    Ok(())
}
