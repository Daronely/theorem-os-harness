mod components;
mod motion;
mod previews;

use crate::browser::Listener;
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, HtmlButtonElement, HtmlDetailsElement, HtmlElement, KeyboardEvent, Window,
};

thread_local! {
    static MENU_LISTENERS: Cell<Vec<Listener>> = const { Cell::new(Vec::new()) };
}

struct Menu {
    button: HtmlButtonElement,
    nav: HtmlElement,
    english: bool,
}

impl Menu {
    fn set_open(&self, open: bool) {
        let label = match (self.english, open) {
            (true, true) => "Close navigation",
            (true, false) => "Open navigation",
            (false, true) => "关闭导航",
            (false, false) => "打开导航",
        };
        let _ = self
            .button
            .set_attribute("aria-expanded", if open { "true" } else { "false" });
        let _ = self.button.set_attribute("aria-label", label);
        self.nav.set_hidden(!open);
    }
}

fn mount_menu(document: &Document, window: &Window, english: bool) -> Result<(), JsValue> {
    let button: HtmlButtonElement = document
        .query_selector(".menu-toggle")?
        .ok_or("Missing landing menu button")?
        .dyn_into()?;
    let nav: HtmlElement = document
        .get_element_by_id("mobile-nav")
        .ok_or("Missing landing mobile navigation")?
        .dyn_into()?;
    let menu = Rc::new(Menu {
        button,
        nav,
        english,
    });
    let desktop = window
        .match_media("(min-width: 901px)")?
        .ok_or("Missing desktop media query")?;

    let toggle = Rc::clone(&menu);
    let follow = Rc::clone(&menu);
    let escape = Rc::clone(&menu);
    let outside = Rc::clone(&menu);
    let resize = Rc::clone(&menu);
    let matches_desktop = desktop.clone();
    let listeners = vec![
        Listener::new(menu.button.clone().into(), "click", move |_| {
            toggle.set_open(toggle.nav.hidden())
        })?,
        Listener::new(menu.nav.clone().into(), "click", move |event| {
            if event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .is_some_and(|node| node.closest("a").ok().flatten().is_some())
            {
                follow.set_open(false);
            }
        })?,
        Listener::new(document.clone().into(), "keydown", move |event| {
            if !escape.nav.hidden()
                && event
                    .dyn_ref::<KeyboardEvent>()
                    .is_some_and(|key| key.key() == "Escape")
            {
                escape.set_open(false);
                let _ = escape.button.focus();
            }
        })?,
        Listener::new(document.clone().into(), "click", move |event| {
            if !outside.nav.hidden()
                && event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                    .is_some_and(|node| node.closest(".site-header").ok().flatten().is_none())
            {
                outside.set_open(false);
            }
        })?,
        Listener::new(desktop.into(), "change", move |_| {
            if matches_desktop.matches() {
                resize.set_open(false);
            }
        })?,
    ];
    MENU_LISTENERS.set(listeners);
    Ok(())
}

pub(crate) fn mount_landing() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let root = document
        .document_element()
        .ok_or("Missing landing page root")?;
    let english = root
        .get_attribute("lang")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("en");
    let reduced_motion = window
        .match_media("(prefers-reduced-motion: reduce)")?
        .ok_or("Missing motion media query")?;
    if window
        .match_media("(max-width: 600px)")?
        .is_some_and(|media| media.matches())
    {
        let details = document.query_selector_all("[data-mobile-disclosure]")?;
        for index in 0..details.length() {
            if let Some(details) = details
                .item(index)
                .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
            {
                details.set_open(false);
            }
        }
    }
    root.class_list().add_1("js")?;
    mount_menu(&document, &window, english)?;
    motion::mount(&document, &window, &reduced_motion)?;
    components::mount(&document, &window, &reduced_motion, english)?;
    previews::mount(&document, &window, &reduced_motion, english)?;
    crate::mount_language_links()?;
    root.set_attribute("data-landing-ready", "true")
}
