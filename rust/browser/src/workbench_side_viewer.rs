use crate::{
    archive_chrome::lucide_icon,
    browser::{Listener, animate_property},
    browser_translate::translated,
};
use js_sys::Function;
use serde::Deserialize;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Animation, Document, Element, HtmlButtonElement, HtmlDialogElement, HtmlElement, KeyboardEvent,
    ResizeObserver, ScrollIntoViewOptions, ScrollLogicalPosition, Window,
};

const COLUMN_WIDTH: i32 = 940;

#[derive(Deserialize)]
struct Mode {
    id: String,
    label: String,
    current: bool,
}

#[wasm_bindgen]
pub struct WorkbenchSideViewer {
    dialog: HtmlDialogElement,
    document: Document,
    close: HtmlButtonElement,
    modes: HtmlElement,
    observer: ResizeObserver,
    _resize: Closure<dyn FnMut()>,
    _listeners: [Listener; 3],
}

#[wasm_bindgen]
impl WorkbenchSideViewer {
    #[wasm_bindgen(constructor)]
    pub fn new(
        dialog: HtmlDialogElement,
        close: HtmlButtonElement,
        modes: HtmlElement,
        translator: &Function,
        action: Function,
    ) -> Result<WorkbenchSideViewer, JsValue> {
        let document = dialog.owner_document().ok_or("Missing viewer document")?;
        let window = document.default_view().ok_or("Missing viewer window")?;
        let host: HtmlElement = dialog
            .closest("[data-viewer-host]")?
            .or_else(|| dialog.parent_element())
            .ok_or("Missing viewer host")?
            .unchecked_into();
        let scroller: Option<HtmlElement> =
            host.closest(".detail-panel")?.map(JsCast::unchecked_into);

        close.set_attribute("aria-label", &translated(translator, "关闭", &[]))?;
        close.set_title(&translated(translator, "关闭（Esc）", &[]));
        if let Some(icon) = lucide_icon(&document, "x")? {
            close.append_child(&icon)?;
        }
        modes.set_attribute("role", "group")?;
        modes.set_attribute("aria-label", &translated(translator, "查看内容", &[]))?;
        modes.set_hidden(true);

        place(&dialog, &host, scroller.as_ref(), &window)?;
        if dialog.open() && !dialog.matches(":modal")? {
            let scroll = ScrollIntoViewOptions::new();
            scroll.set_block(ScrollLogicalPosition::Nearest);
            scroll.set_inline(ScrollLogicalPosition::Nearest);
            dialog.scroll_into_view_with_scroll_into_view_options(&scroll);
        }
        let resize = Closure::<dyn FnMut()>::new({
            let (dialog, host, scroller) = (dialog.clone(), host.clone(), scroller.clone());
            move || {
                if let Err(error) = place(&dialog, &host, scroller.as_ref(), &window) {
                    web_sys::console::error_1(&error);
                }
            }
        });
        let observer = ResizeObserver::new(resize.as_ref().unchecked_ref())?;
        observer.observe(&host);
        if let Some(scroller) = &scroller {
            observer.observe(scroller);
        }
        let click = Listener::new(dialog.clone().into(), "click", {
            let close = close.clone();
            let modes = modes.clone();
            let action = action.clone();
            move |event| {
                let Some(target) = event
                    .target()
                    .and_then(|node| node.dyn_into::<Element>().ok())
                else {
                    return;
                };
                if close.contains(Some(&target)) {
                    notify(&action, JsValue::UNDEFINED);
                } else if modes.contains(Some(&target))
                    && let Some(id) = target.get_attribute("data-viewer-mode")
                {
                    notify(&action, id.into());
                }
            }
        })?;
        let cancel = Listener::new(dialog.clone().into(), "cancel", {
            let action = action.clone();
            move |event| {
                event.prevent_default();
                notify(&action, JsValue::UNDEFINED);
            }
        })?;
        // A non-modal dialog leaves the opener focused at times, so Escape belongs to the host.
        let escape = Listener::new(host.into(), "keydown", {
            let dialog = dialog.clone();
            move |event| {
                let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
                    return;
                };
                if event.key() == "Escape"
                    && !event.default_prevented()
                    && dialog.open()
                    && !dialog.matches(":modal").unwrap_or(false)
                {
                    event.prevent_default();
                    notify(&action, JsValue::UNDEFINED);
                }
            }
        })?;
        Ok(Self {
            dialog,
            document,
            close,
            modes,
            observer,
            _resize: resize,
            _listeners: [click, cancel, escape],
        })
    }

    pub fn update(&self, focus_key: &str, modes: &str) -> Result<(), JsValue> {
        self.close
            .set_attribute("data-focus-key", &format!("{focus_key}-close"))?;
        let modes: Vec<Mode> =
            serde_json::from_str(modes).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let modes = if modes.len() > 1 {
            modes.as_slice()
        } else {
            &[]
        };
        let buttons = self.modes.children();
        for (index, mode) in modes.iter().enumerate() {
            let index = index as u32;
            let at_index = buttons.item(index);
            let button = (index..buttons.length())
                .filter_map(|slot| buttons.item(slot))
                .find(|button| {
                    button.get_attribute("data-viewer-mode").as_deref() == Some(&mode.id)
                });
            let button = if let Some(button) = button {
                button
            } else {
                let button = self.document.create_element("button")?;
                button.set_attribute("type", "button")?;
                button.set_attribute("data-viewer-mode", &mode.id)?;
                button
            };
            if Some(&button) != at_index.as_ref() {
                self.modes.insert_before(&button, at_index.as_deref())?;
            }
            button.set_attribute("aria-pressed", if mode.current { "true" } else { "false" })?;
            button.set_attribute("data-focus-key", &format!("{focus_key}-viewer-{}", mode.id))?;
            if button.text_content().as_deref() != Some(&mode.label) {
                button.set_text_content(Some(&mode.label));
            }
        }
        while buttons.length() as usize > modes.len() {
            if let Some(button) = self.modes.last_element_child() {
                button.remove();
            }
        }
        self.modes.set_hidden(modes.is_empty());
        Ok(())
    }

    pub fn opening_animation(&self) -> Result<Animation, JsValue> {
        let (property, from, to, duration) = if self.dialog.matches(":modal")? {
            ("transform", "scale(.98)", "none", 320.)
        } else {
            (
                "clipPath",
                "inset(0 0 0 100% round 14px)",
                "inset(0 0 0 0 round 14px)",
                440.,
            )
        };
        animate_property(
            &self.dialog,
            property,
            [(0., from), (1., to)],
            duration,
            0.,
            "cubic-bezier(.16,1,.3,1)",
            "none",
        )
    }
}

impl Drop for WorkbenchSideViewer {
    fn drop(&mut self) {
        self.observer.disconnect();
        if self.dialog.open() {
            self.dialog.close();
        }
    }
}

fn place(
    dialog: &HtmlDialogElement,
    host: &HtmlElement,
    scroller: Option<&HtmlElement>,
    window: &Window,
) -> Result<(), JsValue> {
    if !dialog.is_connected() {
        return Ok(());
    }
    let column = host.client_width() >= COLUMN_WIDTH;
    if dialog.open() && dialog.matches(":modal")? == column {
        dialog.close();
    }
    if !dialog.open() {
        if column {
            dialog.show();
        } else {
            dialog.show_modal()?;
        }
    }
    if column
        && let Some(scroller) = scroller
        && let Some(style) = window.get_computed_style(scroller)?
    {
        let height = f64::from(scroller.client_height())
            - js_sys::parse_float(&style.get_property_value("padding-top")?)
            - js_sys::parse_float(&style.get_property_value("padding-bottom")?);
        dialog
            .style()
            .set_property("--viewer-height", &format!("{height}px"))?;
    }
    Ok(())
}

fn notify(action: &Function, mode: JsValue) {
    if let Err(error) = action.call1(&JsValue::UNDEFINED, &mode) {
        wasm_bindgen::throw_val(error);
    }
}
