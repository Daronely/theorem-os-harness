use super::{Document, StepRef};
use crate::browser::Listener;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, JsValue, prelude::Closure};
use web_sys::{
    Element, HtmlElement, MediaQueryList, NodeList, ScrollBehavior, ScrollToOptions, Window,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Lean,
    Prose,
}

struct State {
    window: Window,
    split: Element,
    lean: Element,
    prose: Element,
    first_row: Option<HtmlElement>,
    rail: Element,
    wide: MediaQueryList,
    sections: RefCell<Option<NodeList>>,
    current: RefCell<Option<Element>>,
    rail_frame: Cell<bool>,
    document: RefCell<Rc<Document>>,
    driver: Cell<Option<Pane>>,
    sync: Cell<bool>,
    hold_until: Cell<f64>,
    frame_pending: Cell<bool>,
}

pub(super) struct Scroll {
    state: Rc<State>,
    _listeners: Vec<Listener>,
}

const MARGIN: f64 = 24.0;

impl Scroll {
    pub(super) fn mount(
        host: &Element,
        first_row: Option<Element>,
        document: Rc<Document>,
    ) -> Result<Self, JsValue> {
        let dom = host
            .owner_document()
            .ok_or("Missing explanation document")?;
        let element = |id: &str| {
            dom.get_element_by_id(id)
                .ok_or_else(|| JsValue::from_str(id))
        };
        let window = dom.default_view().ok_or("Missing explanation window")?;
        let wide = window
            .match_media("screen and (min-width: 1160px)")?
            .ok_or("Missing screen media query")?;
        let state = Rc::new(State {
            window,
            split: element("explain-split")?,
            lean: element("explain-lean")?,
            prose: element("explain-prose")?,
            first_row: first_row.and_then(|row| row.dyn_into().ok()),
            rail: element("explain-contents-rail")?,
            wide,
            sections: RefCell::default(),
            current: RefCell::default(),
            rail_frame: Cell::default(),
            document: RefCell::new(document),
            driver: Cell::default(),
            sync: Cell::new(true),
            hold_until: Cell::default(),
            frame_pending: Cell::default(),
        });
        let mut listeners = Vec::new();
        for (pane, element) in [(Pane::Lean, &state.lean), (Pane::Prose, &state.prose)] {
            for event in ["pointerdown", "wheel", "touchstart", "keydown"] {
                let state = state.clone();
                listeners.push(Listener::new(element.clone().into(), event, move |_| {
                    state.driver.set(Some(pane));
                })?);
            }
            let state = state.clone();
            listeners.push(Listener::new(
                element.clone().into(),
                "scroll",
                move |_| {
                    state.follow(pane);
                    if pane == Pane::Prose {
                        state.queue_rail();
                    }
                },
            )?);
        }
        listeners.push(Listener::new(state.wide.clone().into(), "change", {
            let state = state.clone();
            move |_| state.queue_rail()
        })?);
        Ok(Self {
            state,
            _listeners: listeners,
        })
    }

    pub(super) fn set_document(&self, document: Rc<Document>) {
        self.state.document.replace(document);
    }

    pub(super) fn refresh_contents(&self) -> Result<(), JsValue> {
        if let Some(item) = self.state.current.take() {
            item.remove_attribute("aria-current")?;
        }
        self.state.sections.replace(Some(
            self.state
                .prose
                .query_selector_all("[data-reading-section]")?,
        ));
        Ok(())
    }

    pub(super) fn section_at_reading_position(&self) -> Option<u32> {
        self.state.reading_section()
    }

    pub(super) fn contents_visible(&self) -> bool {
        self.state.rail_visible()
    }

    pub(super) fn queue_contents_position(&self) {
        self.state.queue_rail();
    }

    pub(super) fn set_sync(&self, enabled: bool) {
        self.state.sync.set(enabled);
    }

    pub(super) fn reset_driver(&self) {
        self.state.driver.set(None);
    }

    pub(super) fn hold(&self) {
        self.state.hold_until.set(self.state.now() + 700.0);
    }

    pub(super) fn lean(&self) -> &Element {
        &self.state.lean
    }

    pub(super) fn align_lean(&self) {
        self.state.align_lean();
    }

    pub(super) fn reveal(&self, row: &Element, left: f64) {
        let split = &self.state.split;
        let visible = if self.state.media("(max-width: 900px)") {
            split.get_attribute("data-pane").as_deref() == Some("lean")
        } else {
            split.get_attribute("data-layout").as_deref() == Some("compare")
        };
        if !visible {
            return;
        }
        self.hold();
        let options = ScrollToOptions::new();
        options.set_top(
            (offset(&self.state.lean, row) - f64::from(self.state.lean.client_height()) / 3.0)
                .max(0.0),
        );
        options.set_left(left);
        options.set_behavior(
            if self.state.media("(prefers-reduced-motion: no-preference)") {
                ScrollBehavior::Smooth
            } else {
                ScrollBehavior::Auto
            },
        );
        self.state.lean.scroll_to_with_scroll_to_options(&options);
    }
}

fn offset(scroll: &Element, element: &Element) -> f64 {
    element.get_bounding_client_rect().top() - scroll.get_bounding_client_rect().top()
        + f64::from(scroll.scroll_top())
}

impl State {
    fn now(&self) -> f64 {
        self.window
            .performance()
            .map_or(0.0, |performance| performance.now())
    }

    fn media(&self, query: &str) -> bool {
        self.window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }

    fn rail_visible(&self) -> bool {
        self.wide.matches()
            && self.split.get_attribute("data-layout").as_deref() == Some("read")
            && !self.rail.has_attribute("hidden")
    }

    fn reading_section(&self) -> Option<u32> {
        let sections = self.sections.borrow();
        let sections = sections.as_ref()?;
        let section = |index| sections.item(index)?.dyn_into::<Element>().ok();
        let height = self.prose.client_height();
        if sections.length() == 0 || height == 0 {
            return None;
        }
        let scroll = self.prose.scroll_top();
        // A short final chapter cannot always reach the top.
        if scroll > 0 && self.prose.scroll_height() - height - scroll <= 1 {
            return sections.length().checked_sub(1);
        }
        let top = self.prose.get_bounding_client_rect().top();
        let mut low = 0;
        let mut high = sections.length();
        while low < high {
            let middle = low + (high - low) / 2;
            if section(middle)?.get_bounding_client_rect().top() <= top + 32.0 {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let index = low.checked_sub(1)?;
        (section(index)?.get_bounding_client_rect().bottom() > top).then_some(index)
    }

    fn queue_rail(self: &Rc<Self>) {
        if self.rail_frame.get() || !self.rail_visible() {
            return;
        }
        self.rail_frame.set(true);
        let state = Rc::downgrade(self);
        let callback = Closure::once_into_js(move || {
            if let Some(state) = state.upgrade() {
                state.rail_frame.set(false);
                if state.rail_visible() {
                    state.mark_reading_position();
                }
            }
        });
        if self
            .window
            .request_animation_frame(callback.unchecked_ref())
            .is_err()
        {
            self.rail_frame.set(false);
        }
    }

    fn mark_reading_position(&self) {
        let next = self.reading_section().and_then(|section| {
            self.rail
                .query_selector(&format!(r#"[data-target="{section}"]"#))
                .ok()
                .flatten()
        });
        let mut current = self.current.borrow_mut();
        if *current == next {
            return;
        }
        if let Some(item) = current.take() {
            let _ = item.remove_attribute("aria-current");
        }
        if let Some(item) = &next {
            let _ = item.set_attribute("aria-current", "location");
            let focus = self.window.document().and_then(|doc| doc.active_element());
            if !self
                .rail
                .contains(focus.as_ref().map(|element| element.as_ref()))
                && let Ok(Some(list)) = self.rail.query_selector(".explain-rail-list")
            {
                reveal_contents_item(&list, item);
            }
        }
        *current = next;
    }

    fn can_follow(&self, from: Pane) -> bool {
        self.driver.get() == Some(from)
            && self.sync.get()
            && self.now() >= self.hold_until.get()
            && self.split.get_attribute("data-layout").as_deref() == Some("compare")
            && !self.media("(max-width: 900px)")
            && !self.document.borrow().sections.is_empty()
            && self.first_row.is_some()
    }

    fn follow(self: &Rc<Self>, from: Pane) {
        if self.frame_pending.get() || !self.can_follow(from) {
            return;
        }
        self.frame_pending.set(true);
        let state = Rc::downgrade(self);
        let callback = Closure::once_into_js(move || {
            if let Some(state) = state.upgrade() {
                state.frame_pending.set(false);
                if state.can_follow(from) {
                    match from {
                        Pane::Lean => state.align_prose(),
                        Pane::Prose => state.align_lean(),
                    }
                }
            }
        });
        if self
            .window
            .request_animation_frame(callback.unchecked_ref())
            .is_err()
        {
            self.frame_pending.set(false);
        }
    }

    fn row_geometry(&self) -> (f64, f64) {
        self.first_row.as_ref().map_or((0.0, 20.0), |row| {
            let height = row.offset_height();
            (
                offset(&self.lean, row),
                if height == 0 { 20.0 } else { f64::from(height) },
            )
        })
    }

    fn align_lean(&self) {
        if self.prose.scroll_top() <= 0 {
            self.lean.set_scroll_top(0);
            return;
        }
        let Ok(anchors) = self.prose.query_selector_all("[data-anchor]") else {
            return;
        };
        let anchor = |index: u32| anchors.item(index)?.dyn_into::<Element>().ok();
        let top = self.prose.get_bounding_client_rect().top();
        let mut low = 0;
        let mut high = anchors.length();
        // Anchors stack in reading order, including those for individual steps.
        while low < high {
            let middle = low + (high - low) / 2;
            let Some(item) = anchor(middle) else { return };
            if item.get_bounding_client_rect().bottom() > top + 8.0 {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        let Some(item) = anchor(low).or_else(|| anchors.length().checked_sub(1).and_then(anchor))
        else {
            return;
        };
        let index = |attr: &str| item.get_attribute(attr)?.parse::<usize>().ok();
        let Some(section) = index("data-anchor") else {
            return;
        };
        let document = self.document.borrow();
        let Some(section) = document.sections.get(section) else {
            return;
        };
        let span = section.anchor_span(index("data-step"));
        let rect = item.get_bounding_client_rect();
        let fraction = ((top - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
        let line = span.start as f64 + fraction * span.size() as f64;
        let (first, height) = self.row_geometry();
        self.lean
            .set_scroll_top((first + (line - 1.0) * height - MARGIN).max(0.0) as i32);
    }

    fn anchor_of(&self, reference: StepRef) -> Option<HtmlElement> {
        let selector = match reference.step {
            Some(step) => format!(
                r#"[data-anchor="{}"][data-step="{step}"]"#,
                reference.section
            ),
            None => format!(r#"[data-anchor="{}"]:not([data-step])"#, reference.section),
        };
        self.prose
            .query_selector(&selector)
            .ok()
            .flatten()?
            .dyn_into()
            .ok()
    }

    fn align_prose(&self) {
        if self.lean.scroll_top() <= 0 {
            self.prose.set_scroll_top(0);
            return;
        }
        let (first, height) = self.row_geometry();
        let line = (f64::from(self.lean.scroll_top()) + MARGIN - first) / height + 1.0;
        let Some(position) = self.document.borrow().prose_at(line) else {
            return;
        };
        let section = position.reference.section;
        let Some(anchor) = self.anchor_of(position.reference).or_else(|| {
            self.anchor_of(StepRef {
                section,
                step: None,
            })
        }) else {
            return;
        };
        let top = offset(&self.prose, &anchor)
            + position.fraction * f64::from(anchor.offset_height())
            - 8.0;
        self.prose.set_scroll_top(top.max(0.0) as i32);
    }
}

pub(super) fn reveal_contents_item(list: &Element, item: &Element) {
    let row = item.get_bounding_client_rect();
    let area = list.get_bounding_client_rect();
    let start = row.top() - area.top();
    let end = row.bottom() - area.bottom() + 6.0;
    let adjustment = if start < 0.0 {
        start
    } else if end > 0.0 {
        start.min(end)
    } else {
        return;
    };
    list.set_scroll_top((f64::from(list.scroll_top()) + adjustment) as i32);
}
