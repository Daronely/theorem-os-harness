mod location;
mod outline;

use crate::browser::Listener;
use js_sys::Promise;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Document, Element, Event, FocusOptions, HtmlElement, ResizeObserver, Window};

thread_local! {
    static LOCATION: RefCell<Option<location::Mount>> = const { RefCell::new(None) };
    static OUTLINE: RefCell<Option<outline::Mount>> = const { RefCell::new(None) };
}

#[wasm_bindgen]
pub fn mount_archive_reading(ready: Promise) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing archive window")?;
    let document = window.document().ok_or("Missing archive document")?;
    OUTLINE.with(|slot| {
        let mut current = slot.borrow_mut();
        let root = document.query_selector("[data-proof-walkthrough]")?;
        if current
            .as_ref()
            .is_some_and(|mount| root.as_ref() == Some(mount.root()))
        {
            return Ok::<_, JsValue>(());
        }
        *current = None;
        if let Some(root) = root {
            *current = Some(outline::Mount::new(
                window.clone(),
                root.dyn_into()?,
                ready.clone(),
            )?);
        }
        Ok(())
    })?;
    LOCATION.with(|slot| {
        let mut current = slot.borrow_mut();
        let root = document.query_selector("[data-proof-solution]")?;
        if current
            .as_ref()
            .is_some_and(|mount| root.as_ref() == Some(mount.root()))
        {
            return Ok::<_, JsValue>(());
        }
        *current = None;
        if let Some(root) = root {
            *current = Some(location::Mount::new(window, document, root, ready)?);
        }
        Ok(())
    })
}

#[wasm_bindgen]
pub fn reveal_proof_reading_location() -> bool {
    LOCATION.with(|slot| slot.borrow().as_ref().is_some_and(location::Mount::reveal))
}

#[wasm_bindgen]
pub fn proof_reading_link(anchor: Option<String>) -> String {
    if let Some(anchor) = anchor
        && let Some(link) = LOCATION.with(|slot| slot.borrow().as_ref()?.href(&anchor))
    {
        return link;
    }
    web_sys::window()
        .and_then(|window| window.location().href().ok())
        .unwrap_or_default()
}

fn elements<T: JsCast>(root: &Element, selector: &str) -> Result<Vec<T>, JsValue> {
    let nodes = root.query_selector_all(selector)?;
    Ok((0..nodes.length())
        .filter_map(|i| nodes.item(i)?.dyn_into().ok())
        .collect())
}

fn required<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(&format!("Missing proof reading element {selector}")))?
        .dyn_into()
        .map_err(Into::into)
}

fn closest<T: JsCast>(event: &Event, selector: &str) -> Option<T> {
    event
        .target()?
        .dyn_into::<Element>()
        .ok()?
        .closest(selector)
        .ok()??
        .dyn_into()
        .ok()
}

fn focus(element: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = element.focus_with_options(&options);
}

fn style_number(window: &Window, node: &Element, name: &str) -> f64 {
    window
        .get_computed_style(node)
        .ok()
        .flatten()
        .and_then(|style| style.get_property_value(name).ok())
        .map(|value| js_sys::parse_float(&value))
        .filter(|value| value.is_finite())
        .unwrap_or_default()
}

fn once_frame(window: &Window, action: impl FnOnce() + 'static) {
    let action = Closure::once_into_js(action);
    let _ = window.request_animation_frame(action.unchecked_ref());
}

fn after_typeset(document: &Document, ready: Promise, action: impl FnOnce() + 'static) {
    let fonts = document.fonts().ready();
    spawn_local(async move {
        if JsFuture::from(ready).await.is_err() {
            return;
        }
        if let Ok(fonts) = fonts {
            let _ = JsFuture::from(fonts).await;
        }
        action();
    });
}

struct Frame {
    window: Window,
    pending: Rc<Cell<Option<i32>>>,
    callback: Closure<dyn FnMut()>,
}

impl Frame {
    fn new(window: Window, mut run: impl FnMut() + 'static) -> Rc<Self> {
        let pending = Rc::new(Cell::new(None));
        let slot = pending.clone();
        let callback = Closure::new(move || {
            slot.set(None);
            run();
        });
        Rc::new(Self {
            window,
            pending,
            callback,
        })
    }

    fn schedule(&self) {
        if self.pending.get().is_none() {
            self.pending.set(
                self.window
                    .request_animation_frame(self.callback.as_ref().unchecked_ref())
                    .ok(),
            );
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(handle) = self.pending.take() {
            let _ = self.window.cancel_animation_frame(handle);
        }
    }
}

struct Layout {
    _listeners: Vec<Listener>,
    observer: ResizeObserver,
    _on_resize: Closure<dyn FnMut()>,
}

impl Layout {
    fn new(
        window: &Window,
        frame: &Rc<Frame>,
        observed: impl IntoIterator<Item = Element>,
        mut listeners: Vec<Listener>,
    ) -> Result<Self, JsValue> {
        for event in ["scroll", "resize"] {
            let frame = frame.clone();
            listeners.push(Listener::new(window.clone().into(), event, move |_| {
                frame.schedule()
            })?);
        }
        let frame = frame.clone();
        let on_resize = Closure::<dyn FnMut()>::new(move || frame.schedule());
        let observer = ResizeObserver::new(on_resize.as_ref().unchecked_ref())?;
        for node in observed {
            observer.observe(&node);
        }
        Ok(Self {
            _listeners: listeners,
            observer,
            _on_resize: on_resize,
        })
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}
