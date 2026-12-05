use crate::browser::Listener;
use js_sys::{Function, JsString};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, HtmlButtonElement, HtmlDetailsElement, HtmlElement, HtmlFormElement,
    HtmlTextAreaElement, KeyboardEvent, ScrollIntoViewOptions, ScrollLogicalPosition,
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
    preview: Rc<Preview>,
    settings: HtmlDetailsElement,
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
        render_preview: Function,
        open_lean: Function,
    ) -> Result<Self, JsValue> {
        let form = input.form().ok_or("Missing chat composer form")?;
        let window = web_sys::window().ok_or("Missing browser window")?;
        let preview = Rc::new(Preview {
            input: input.clone(),
            section: form
                .query_selector("[data-input-preview]")?
                .ok_or("Missing formula preview")?
                .dyn_into()?,
            button: form
                .query_selector("[data-chat-preview-toggle]")?
                .ok_or("Missing formula preview button")?
                .dyn_into()?,
            render: render_preview,
        });
        let settings: HtmlDetailsElement = form
            .query_selector("#formalize-settings")?
            .ok_or("Missing chat research settings")?
            .dyn_into()?;
        let model_settings: HtmlDetailsElement = form
            .query_selector("#chat-model-settings")?
            .ok_or("Missing chat model settings")?
            .dyn_into()?;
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
            Listener::new(preview.button.clone().into(), "click", {
                let preview = preview.clone();
                move |_| {
                    let _ = preview.show(preview.section.hidden(), true);
                }
            })?,
            Listener::new(preview.section.clone().into(), "keydown", {
                let preview = preview.clone();
                move |event| {
                    if event
                        .dyn_ref::<KeyboardEvent>()
                        .is_some_and(|key| key.key() == "Escape")
                    {
                        event.prevent_default();
                        let _ = preview.show(false, true);
                    }
                }
            })?,
            Listener::new(model_settings.into(), "toggle", scroll_settings)?,
            Listener::new(settings.clone().into(), "toggle", scroll_settings)?,
            Listener::new(form.clone().into(), "click", {
                let controls = controls.clone();
                let settings = settings.clone();
                move |event| {
                    let Some(target) = event
                        .target()
                        .and_then(|node| node.dyn_into::<Element>().ok())
                    else {
                        return;
                    };
                    if !settings.open()
                        && target
                            .closest("[data-chat-configure-key]")
                            .is_ok_and(|summary| summary.is_some())
                    {
                        event.prevent_default();
                        let _ = focus_key(&form);
                        return;
                    }
                    if let Ok(Some(button)) =
                        target.closest("[data-chat-close-settings], [data-chat-lean-entry]")
                    {
                        settings.set_open(false);
                        if button.has_attribute("data-chat-lean-entry") {
                            let _ = open_lean.call0(&JsValue::UNDEFINED);
                        } else if input.hidden() {
                            let _ = focus_element(&settings, "summary");
                        } else {
                            let _ = input.focus();
                        }
                        return;
                    }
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
            preview,
            settings,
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
        let input = &self.preview.input;
        if input.hidden() {
            return Ok(());
        }
        let style = input.style();
        style.set_property("height", "auto")?;
        let height = input
            .scroll_height()
            .clamp(if compact { 56 } else { 92 }, 260);
        style.set_property("height", &format!("{height}px"))
    }

    pub fn update_preview(&self, available: bool) -> Result<(), JsValue> {
        self.preview.button.set_hidden(!available);
        if !available {
            self.preview.show(false, false)?;
            self.preview.button.remove_attribute("data-input-view")?;
        } else if self.preview.section.hidden() {
            self.preview
                .button
                .set_attribute("data-input-view", "preview")?;
        }
        Ok(())
    }

    pub fn focus_budget(&self, field: &str) -> Result<(), JsValue> {
        self.settings.set_open(true);
        if let Some(advanced) = self
            .settings
            .query_selector("[data-chat-advanced-settings]")?
        {
            advanced
                .unchecked_into::<HtmlDetailsElement>()
                .set_open(true);
        }
        focus_element(&self.settings, &format!("#{field}"))
    }
}

struct Preview {
    input: HtmlTextAreaElement,
    section: HtmlElement,
    button: HtmlElement,
    render: Function,
}

impl Preview {
    fn show(&self, open: bool, focus: bool) -> Result<(), JsValue> {
        if self.section.hidden() == open {
            self.section.set_hidden(!open);
            self.input.set_hidden(open);
            self.button
                .set_attribute("data-input-view", if open { "edit" } else { "preview" })?;
            self.render
                .call1(&JsValue::UNDEFINED, &JsValue::from_bool(open))?;
        }
        if focus {
            if open {
                self.section.focus()?;
            } else {
                self.input.focus()?;
            }
        }
        Ok(())
    }
}

fn scroll_settings(event: web_sys::Event) {
    let Some(details) = event
        .current_target()
        .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
    else {
        return;
    };
    if !details.open() {
        return;
    }
    if details.id() == "formalize-settings"
        && details
            .owner_document()
            .and_then(|document| document.body())
            .is_some_and(|body| body.get_attribute("data-chat-empty").as_deref() == Some("false"))
        && web_sys::window()
            .and_then(|window| window.match_media("(max-width:600px)").ok().flatten())
            .is_some_and(|query| query.matches())
    {
        return;
    }
    if let Ok(Some(fields)) = details.query_selector(".chat-settings-fields") {
        let options = ScrollIntoViewOptions::new();
        options.set_block(ScrollLogicalPosition::Nearest);
        fields.scroll_into_view_with_scroll_into_view_options(&options);
    }
}

fn focus_key(form: &HtmlFormElement) -> Result<(), JsValue> {
    if let Some(settings) = form.query_selector("#formalize-settings")? {
        settings
            .unchecked_into::<HtmlDetailsElement>()
            .set_open(true);
    }
    focus_element(form, "#formalize-key")
}

fn focus_element(root: &Element, selector: &str) -> Result<(), JsValue> {
    if let Some(element) = root.query_selector(selector)? {
        element.unchecked_into::<HtmlElement>().focus()?;
    }
    Ok(())
}
