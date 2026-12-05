use super::{Frame, Layout, after_typeset, closest, elements, focus, once_frame, style_number};
use crate::{
    browser::Listener,
    proof_reading_location::{archive_reading_return, read_position},
};
use js_sys::Promise;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, HtmlAnchorElement, HtmlDetailsElement, HtmlElement, ScrollBehavior,
    ScrollIntoViewOptions, ScrollLogicalPosition, ScrollToOptions, Url, UrlSearchParams, Window,
};

const SECTIONS: &str =
    "[data-proof-derivation], [data-proof-source-declaration], [id^='proof-source-helper-']";

pub(super) struct Mount {
    state: Rc<State>,
    _layout: Layout,
}

struct Origin {
    section: String,
    trigger: HtmlElement,
    x: f64,
    y: f64,
}

struct State {
    window: Window,
    document: Document,
    root: Element,
    proof_id: String,
    proof_sha: String,
    ordered: Vec<HtmlElement>,
    sections: HashMap<String, HtmlElement>,
    requested: Option<HtmlElement>,
    origins: RefCell<HashMap<String, Origin>>,
    selected: RefCell<String>,
    restoring: Cell<bool>,
    ignore_until: Cell<f64>,
    restoration: RefCell<Option<(i32, Closure<dyn FnMut()>)>>,
}

impl State {
    fn address(&self) -> Option<(Url, UrlSearchParams)> {
        let url = Url::new(&self.window.location().href().ok()?).ok()?;
        let params = hash_parameters(&url).ok()?;
        Some((url, params))
    }

    fn proof_params(&self, params: &UrlSearchParams) -> bool {
        params.get("proof").as_deref() == Some(&self.proof_id)
            && params.get("tab").as_deref() == Some("reading")
    }

    fn with_position(&self, url: &Url, params: &UrlSearchParams, anchor: &str) {
        params.set("reading", anchor);
        params.set("readingSha", &self.proof_sha);
        url.set_hash(&String::from(params.to_string()));
    }

    fn replace(&self, url: &Url) {
        if let Ok(history) = self.window.history() {
            let _ = history.replace_state_with_url(&JsValue::NULL, "", Some(&url.href()));
        }
    }

    fn research_links(&self) {
        let Some((reading, params)) = self.address() else {
            return;
        };
        params.set("proof", &self.proof_id);
        params.set("tab", "reading");
        reading.set_hash(&String::from(params.to_string()));
        let Ok(links) = elements::<HtmlAnchorElement>(
            &self.root,
            "[data-proof-start-research], [data-proof-position-research]",
        ) else {
            return;
        };
        for link in links {
            let Ok(source) = Url::new(&reading.href()) else {
                continue;
            };
            if let Some(id) = link
                .get_attribute("data-proof-position-research")
                .filter(|id| !id.is_empty())
                && let Ok(params) = hash_parameters(&source)
            {
                self.with_position(&source, &params, &id);
            }
            let source = archive_reading_return(
                Some(&source.href()),
                &self.proof_id,
                &reading.href(),
                &self.proof_sha,
            );
            let Ok(destination) = Url::new(&link.href()) else {
                continue;
            };
            if let Some(source) = source {
                destination.search_params().set("archiveReading", &source);
            } else {
                destination.search_params().delete("archiveReading");
            }
            link.set_href(&destination.href());
        }
    }

    fn select(&self, anchor: &str, only_if_changed: bool) {
        let Some((url, params)) = self.address() else {
            return;
        };
        if !self.proof_params(&params)
            || (only_if_changed && params.get("reading").as_deref() == Some(anchor))
        {
            return;
        }
        self.with_position(&url, &params, anchor);
        self.replace(&url);
        if let Some(html) = self.document.document_element()
            && let Ok(links) = elements::<HtmlAnchorElement>(&html, "a.lang-link")
        {
            for link in links {
                link.set_hash(&url.hash());
            }
        }
        self.research_links();
    }

    fn remember(&self, anchor: &str) {
        if self.restoring.get()
            || self.selected.borrow().as_str() == anchor
            || !self.root.is_connected()
        {
            return;
        }
        self.select(anchor, false);
        *self.selected.borrow_mut() = anchor.to_owned();
    }

    fn now(&self) -> f64 {
        self.window
            .performance()
            .map_or(0.0, |performance| performance.now())
    }

    fn update(&self) {
        if self.restoring.get() || self.now() < self.ignore_until.get() || !self.root.is_connected()
        {
            return;
        }
        let mut active = None;
        for section in &self.ordered {
            if section.get_client_rects().length() == 0 {
                continue;
            }
            let threshold = style_number(&self.window, section, "scroll-margin-top") + 6.0;
            if section.get_bounding_client_rect().top() > threshold {
                break;
            }
            active = Some(section);
        }
        if let Some(section) = active {
            self.remember(&section.id());
        }
    }

    fn open_details(&self, node: &HtmlElement) {
        let mut next = Some(Element::from(node.clone()));
        while let Some(element) = next {
            if element == self.root {
                break;
            }
            if let Some(details) = element.dyn_ref::<HtmlDetailsElement>() {
                details.set_open(true);
            }
            next = element.parent_element();
        }
    }

    fn reveal(self: &Rc<Self>, finish: bool) -> bool {
        let Some(requested) = self.requested.as_ref().filter(|_| self.root.is_connected()) else {
            return false;
        };
        self.open_details(requested);
        scroll_to_section(requested);
        if let Some(heading) = heading(requested) {
            focus(&heading);
        }
        self.select(&requested.id(), false);
        if finish {
            if let Some((handle, _)) = self.restoration.borrow_mut().take() {
                self.window.clear_timeout_with_handle(handle);
            }
            let state = Rc::downgrade(self);
            let callback = Closure::<dyn FnMut()>::new(move || {
                let Some(state) = state.upgrade() else { return };
                let Some(requested) = state
                    .requested
                    .as_ref()
                    .filter(|_| state.root.is_connected())
                else {
                    return;
                };
                if let Some(heading) = heading(requested) {
                    let top = heading.get_bounding_client_rect().top();
                    let height = state
                        .window
                        .inner_height()
                        .ok()
                        .and_then(|value| value.as_f64())
                        .unwrap_or_default();
                    if top < 0.0 || top >= height {
                        scroll_to_section(requested);
                    }
                    if state.document.active_element().as_ref() != Some(heading.as_ref()) {
                        focus(&heading);
                    }
                }
                state.restoring.set(false);
                state.ignore_until.set(state.now() + 220.0);
                state.remember(&requested.id());
            });
            if let Ok(handle) = self
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    callback.as_ref().unchecked_ref(),
                    60,
                )
            {
                *self.restoration.borrow_mut() = Some((handle, callback));
            }
        }
        true
    }

    fn origin_return(&self, id: &str) {
        let origins = self.origins.borrow();
        let Some(origin) = origins
            .get(id)
            .filter(|origin| origin.trigger.is_connected())
        else {
            return;
        };
        self.open_details(&origin.trigger);
        focus(&origin.trigger);
        let options = ScrollToOptions::new();
        options.set_left(origin.x);
        options.set_top(origin.y);
        options.set_behavior(ScrollBehavior::Instant);
        self.window.scroll_to_with_scroll_to_options(&options);
        self.restoring.set(false);
        self.remember(&origin.section);
    }

    fn activate(self: &Rc<Self>, target: HtmlElement, id: String) {
        let Some(section) = self.sections.get(&id) else {
            return;
        };
        if target.has_attribute("data-proof-definition-jump")
            && let Ok(Some(origin)) = target.closest("[data-proof-source-declaration]")
        {
            self.origins.borrow_mut().insert(
                id.clone(),
                Origin {
                    section: origin.id(),
                    trigger: target,
                    x: self.window.scroll_x().unwrap_or_default(),
                    y: self.window.scroll_y().unwrap_or_default(),
                },
            );
            if let Ok(button) =
                super::required::<HtmlElement>(section, "[data-proof-definition-return]")
            {
                button.set_hidden(false);
            }
        }
        self.restoring.set(false);
        self.ignore_until.set(self.now() + 220.0);
        self.remember(&id);
        // The delegated page handler scrolls after the click has bubbled.
        let state = Rc::downgrade(self);
        once_frame(&self.window, move || {
            if let Some(current) = state.upgrade() {
                once_frame(&current.window, move || {
                    if let Some(current) = state
                        .upgrade()
                        .filter(|current| current.root.is_connected())
                    {
                        *current.selected.borrow_mut() = id.clone();
                        current.select(&id, true);
                    }
                });
            }
        });
    }
}

impl Drop for State {
    fn drop(&mut self) {
        if let Some((handle, _)) = self.restoration.get_mut().take() {
            self.window.clear_timeout_with_handle(handle);
        }
    }
}

impl Mount {
    pub(super) fn new(
        window: Window,
        document: Document,
        root: Element,
        ready: Promise,
    ) -> Result<Self, JsValue> {
        let ordered = elements::<HtmlElement>(&root, SECTIONS)?;
        let sections: HashMap<_, _> = ordered
            .iter()
            .map(|section| (section.id(), section.clone()))
            .collect();
        let proof_id = root
            .get_attribute("data-proof-solution")
            .unwrap_or_default();
        let proof_sha = root
            .get_attribute("data-proof-solution-sha")
            .unwrap_or_default();
        let url = Url::new(&window.location().href()?)?;
        let params = hash_parameters(&url)?;
        let same_proof = params.get("proof").as_deref() == Some(&proof_id);
        let requested = same_proof
            .then(|| read_position(&params))
            .flatten()
            .filter(|(_, sha)| sha == &proof_sha)
            .and_then(|(anchor, _)| sections.get(&anchor).cloned());
        let restoring = Cell::new(requested.is_some());
        let state = Rc::new(State {
            window,
            document,
            root,
            proof_id,
            proof_sha,
            ordered,
            sections,
            requested,
            restoring,
            origins: RefCell::new(HashMap::new()),
            selected: RefCell::new(String::new()),
            ignore_until: Cell::new(0.0),
            restoration: RefCell::new(None),
        });
        if state.requested.is_none()
            && same_proof
            && (params.has("reading") || params.has("readingSha"))
        {
            params.delete("reading");
            params.delete("readingSha");
            url.set_hash(&String::from(params.to_string()));
            state.replace(&url);
        }
        let clicks = state.clone();
        let listener = Listener::new(state.root.clone().into(), "click", move |event| {
            if let Some(back) = closest::<Element>(&event, "[data-proof-definition-return]") {
                if let Some(id) = back.get_attribute("data-proof-definition-return") {
                    clicks.origin_return(&id);
                }
            } else if let Some(target) = closest::<HtmlElement>(&event, "[data-global-scroll]")
                && let Some(id) = target.get_attribute("data-global-scroll")
            {
                clicks.activate(target, id);
            }
        })?;
        let update = state.clone();
        let frame = Frame::new(state.window.clone(), move || update.update());
        let layout = Layout::new(
            &state.window,
            &frame,
            state.ordered.iter().cloned().map(Element::from),
            vec![listener],
        )?;
        state.research_links();
        let awaiting = Rc::downgrade(&state);
        let schedule = Rc::downgrade(&frame);
        after_typeset(&state.document, ready, move || {
            if let Some(current) = awaiting.upgrade() {
                once_frame(&current.window, move || {
                    let Some(current) = awaiting.upgrade() else {
                        return;
                    };
                    if !current.reveal(false) {
                        if let Some(frame) = schedule.upgrade() {
                            frame.schedule();
                        }
                        return;
                    }
                    once_frame(&current.window, move || {
                        if let Some(current) = awaiting.upgrade() {
                            current.reveal(true);
                        }
                    });
                });
            }
        });
        Ok(Self {
            state,
            _layout: layout,
        })
    }

    pub(super) fn root(&self) -> &Element {
        &self.state.root
    }

    pub(super) fn reveal(&self) -> bool {
        self.state.reveal(true)
    }

    pub(super) fn href(&self, anchor: &str) -> Option<String> {
        if !self.state.sections.contains_key(anchor) {
            return None;
        }
        let (url, params) = self.state.address()?;
        self.state.with_position(&url, &params, anchor);
        Some(url.href())
    }
}

fn hash_parameters(url: &Url) -> Result<UrlSearchParams, JsValue> {
    let hash = url.hash();
    UrlSearchParams::new_with_str(hash.strip_prefix('#').unwrap_or(&hash))
}

fn heading(section: &HtmlElement) -> Option<HtmlElement> {
    super::required(section, "h5, summary").ok()
}

fn scroll_to_section(section: &HtmlElement) {
    let options = ScrollIntoViewOptions::new();
    options.set_block(ScrollLogicalPosition::Start);
    section.scroll_into_view_with_scroll_into_view_options(&options);
}
