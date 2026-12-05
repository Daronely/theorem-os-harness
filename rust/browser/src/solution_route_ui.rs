mod markup;
mod model;

use crate::browser::Listener;
use js_sys::Function;
use model::{Model, Node, decode, layout, visible_selection};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, Event, FocusOptions, HtmlDetailsElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, InputEvent, KeyboardEvent, MouseEvent, PointerEvent, ScrollIntoViewOptions,
    ScrollLogicalPosition, WheelEvent, Window,
};

const VIEWPORT: &str = ".solution-route-viewport";
const INSPECTOR: &str = "[data-solution-inspector]";
const HEADING: &str = "[data-solution-heading]";
const SEARCH: &str = "[data-solution-search]";
const READER: &str = "[data-solution-reader-select]";
const CANVAS: &str = ".solution-route-canvas";
const DETAIL_TOGGLE: &str = "[data-solution-detail-toggle]";
const EXPAND: &str = "[data-solution-expand]";
const NODE: &str = "[data-solution-node]";
const PRESSED: &str = "[data-solution-node][aria-pressed=\"true\"]";

thread_local! {
    static MEMORIES: RefCell<HashMap<String, Memory>> = RefCell::default();
}

#[derive(Clone)]
struct Memory {
    selected: String,
    zoom: f64,
    left: f64,
    top: f64,
    all: bool,
    library: bool,
    opened: HashSet<String>,
    query: String,
    reading: bool,
    more: bool,
    details: HashMap<String, bool>,
    fit_frame: Option<(i32, i32)>,
    fitted: bool,
    detail: bool,
}

impl Memory {
    fn load(model: &Model) -> Self {
        MEMORIES
            .with(|memories| memories.borrow().get(&model.id).cloned())
            .unwrap_or_else(|| {
                let selected = model.initial().to_owned();
                let opened = model
                    .node(&selected)
                    .into_iter()
                    .flat_map(|node| model.ancestors(node))
                    .map(str::to_owned)
                    .collect();
                Self {
                    selected,
                    opened,
                    zoom: 1.0,
                    left: 0.0,
                    top: 0.0,
                    all: false,
                    library: false,
                    query: String::new(),
                    reading: false,
                    more: false,
                    details: HashMap::new(),
                    fit_frame: None,
                    fitted: false,
                    detail: false,
                }
            })
    }
}

struct Drag {
    origin: (f64, f64),
    scroll: (f64, f64),
    viewport: HtmlElement,
}

struct DetailPosition {
    index: usize,
    offset: f64,
    top: i32,
}

enum Notice {
    Selected(String),
    Open(String),
}

#[wasm_bindgen]
pub struct SolutionRouteView {
    view: Rc<RefCell<View>>,
    callbacks: Rc<Callbacks>,
    listeners: Vec<Listener>,
    capture_listeners: Vec<CaptureListener>,
}

struct Callbacks {
    select: Option<Function>,
    open: Option<Function>,
}

impl Callbacks {
    fn notify(&self, notice: Option<Notice>) {
        let (callback, value) = match notice {
            Some(Notice::Selected(value)) => (&self.select, value),
            Some(Notice::Open(value)) => (&self.open, value),
            None => return,
        };
        if let Some(callback) = callback {
            if let Err(error) = callback.call1(&JsValue::UNDEFINED, &value.into()) {
                wasm_bindgen::throw_val(error);
            }
        }
    }
}

struct CaptureListener {
    root: HtmlElement,
    event: &'static str,
    capture: bool,
    handler: Closure<dyn FnMut(Event)>,
}

impl CaptureListener {
    fn new(
        root: &HtmlElement,
        event: &'static str,
        capture: bool,
        handler: impl FnMut(Event) + 'static,
    ) -> Result<Self, JsValue> {
        let handler = Closure::new(handler);
        root.add_event_listener_with_callback_and_bool(
            event,
            handler.as_ref().unchecked_ref(),
            capture,
        )?;
        Ok(Self {
            root: root.clone(),
            event,
            capture,
            handler,
        })
    }
}

impl Drop for CaptureListener {
    fn drop(&mut self) {
        let _ = self.root.remove_event_listener_with_callback_and_bool(
            self.event,
            self.handler.as_ref().unchecked_ref(),
            self.capture,
        );
    }
}

type RichRenderer = Box<dyn Fn(&HtmlElement, &str, bool)>;

#[cfg(feature = "workbench")]
impl SolutionRouteView {
    pub(crate) fn select_silently(&self, id: &str) {
        self.view.borrow_mut().select(id, false);
    }
}

#[wasm_bindgen]
impl SolutionRouteView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        model: &str,
        compact: bool,
        on_select: Option<Function>,
        on_open: Option<Function>,
        render_rich: Option<Function>,
    ) -> Result<SolutionRouteView, JsValue> {
        let render_rich = render_rich.map(|render| {
            Box::new(move |element: &HtmlElement, text: &str, block: bool| {
                let _ = render.call3(&JsValue::UNDEFINED, element, &text.into(), &block.into());
            }) as RichRenderer
        });
        Self::with_rich_renderer(root, model, compact, on_select, on_open, render_rich)
    }
}

impl SolutionRouteView {
    pub(crate) fn with_rich_renderer(
        root: HtmlElement,
        model: &str,
        compact: bool,
        on_select: Option<Function>,
        on_open: Option<Function>,
        render_rich: Option<RichRenderer>,
    ) -> Result<Self, JsValue> {
        let model = decode::<Model>(model)?;
        let state = Memory::load(&model);
        let document = root
            .owner_document()
            .ok_or("Missing solution route document")?;
        let window = document
            .default_view()
            .ok_or("Missing solution route window")?;
        let callbacks = Rc::new(Callbacks {
            select: on_select,
            open: on_open,
        });
        let view = Rc::new(RefCell::new(View {
            root: root.clone(),
            document,
            window,
            model,
            state,
            compact,
            render_rich,
            destroyed: false,
            expanded: false,
            previous_overflow: String::new(),
            composing: None,
            pending: None,
            drag: None,
        }));
        let handle = |name| {
            let view: Weak<RefCell<View>> = Rc::downgrade(&view);
            let callbacks = Rc::clone(&callbacks);
            move |event: Event| {
                if let Some(view) = view.upgrade() {
                    let notice = {
                        let Ok(mut view) = view.try_borrow_mut() else {
                            return;
                        };
                        if view.destroyed {
                            return;
                        }
                        view.event(name, event)
                    };
                    callbacks.notify(notice);
                }
            }
        };
        let mut listeners = Vec::new();
        for name in [
            "click",
            "change",
            "compositionstart",
            "compositionend",
            "input",
            "keydown",
            "dblclick",
            "pointerover",
            "pointerleave",
            "pointerdown",
            "pointermove",
            "pointerup",
            "pointercancel",
        ] {
            listeners.push(Listener::new(root.clone().into(), name, handle(name))?);
        }
        let capture_listeners = vec![
            CaptureListener::new(&root, "toggle", true, handle("toggle"))?,
            CaptureListener::new(&root, "scroll", true, handle("scroll"))?,
            // Wheel listeners on an element are non-passive by default.
            CaptureListener::new(&root, "wheel", false, handle("wheel"))?,
        ];
        view.borrow_mut().draw();
        Ok(Self {
            view,
            callbacks,
            listeners,
            capture_listeners,
        })
    }
}

#[wasm_bindgen]
impl SolutionRouteView {
    pub fn update(&self, model: &str) -> Result<(), JsValue> {
        self.view.borrow_mut().update(decode(model)?);
        Ok(())
    }

    pub fn select(&self, id: &str) {
        let notice = self.view.borrow_mut().select(id, false);
        self.callbacks.notify(notice);
    }

    pub fn destroy(&mut self) {
        self.listeners.clear();
        self.capture_listeners.clear();
        self.view.borrow_mut().destroy();
    }
}

impl Drop for SolutionRouteView {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct View {
    root: HtmlElement,
    document: Document,
    window: Window,
    model: Model,
    state: Memory,
    compact: bool,
    render_rich: Option<RichRenderer>,
    destroyed: bool,
    expanded: bool,
    previous_overflow: String,
    composing: Option<HtmlInputElement>,
    pending: Option<Model>,
    drag: Option<Drag>,
}

fn element(target: &Event) -> Option<Element> {
    target.target()?.dyn_into().ok()
}

fn query<T: JsCast>(root: &Element, selector: &str) -> Option<T> {
    root.query_selector(selector)
        .ok()
        .flatten()?
        .dyn_into()
        .ok()
}

fn elements<T: JsCast>(root: &Element, selector: &str) -> Vec<T> {
    let Ok(list) = root.query_selector_all(selector) else {
        return Vec::new();
    };
    (0..list.length())
        .filter_map(|index| list.item(index)?.dyn_into().ok())
        .collect()
}

fn focus(element: Option<HtmlElement>) {
    if let Some(element) = element {
        let options = FocusOptions::new();
        options.set_prevent_scroll(true);
        let _ = element.focus_with_options(&options);
    }
}

fn scroll_into(element: &HtmlElement, block: ScrollLogicalPosition) {
    let options = ScrollIntoViewOptions::new();
    options.set_block(block);
    options.set_inline(ScrollLogicalPosition::Nearest);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

fn scroll_to(element: &HtmlElement, left: f64, top: f64) {
    element.set_scroll_left(left.round() as i32);
    element.set_scroll_top(top.round() as i32);
}

fn scroll(element: &HtmlElement) -> (f64, f64) {
    (
        f64::from(element.scroll_left()),
        f64::from(element.scroll_top()),
    )
}

fn style(element: &HtmlElement, name: &str, value: &str) {
    let _ = element.style().set_property(name, value);
}

fn pixel(element: &HtmlElement, name: &str, value: f64) {
    style(element, name, &format!("{value}px"));
}

fn by_attribute(root: &Element, attribute: &str, value: &str) -> Option<HtmlElement> {
    elements::<HtmlElement>(root, &format!("[{attribute}]"))
        .into_iter()
        .find(|el| el.get_attribute(attribute).as_deref() == Some(value))
}

fn selection(input: &HtmlInputElement) -> Option<(u32, u32, String)> {
    Some((
        input.selection_start().ok()??,
        input.selection_end().ok()??,
        input
            .selection_direction()
            .ok()
            .flatten()
            .unwrap_or_else(|| "none".into()),
    ))
}

fn restore_selection(input: &HtmlInputElement, range: Option<(u32, u32, String)>) {
    focus(Some(input.clone().unchecked_into()));
    if let Some((start, end, direction)) = range {
        let _ = input.set_selection_range_with_direction(start, end, &direction);
    }
}

impl View {
    fn get(&self, selector: &str) -> Option<HtmlElement> {
        query(&self.root, selector)
    }

    fn on(&self, selector: &str) {
        focus(self.get(selector));
    }

    fn shown(&self) -> Vec<&Node> {
        let query = self.state.query.trim().to_lowercase();
        let library = |node: &Node| {
            node.origin.as_deref() != Some("library")
                || self.state.library
                || node.id == self.state.selected
        };
        if query.is_empty() {
            return self
                .model
                .nodes
                .iter()
                .filter(|node| {
                    if node.origin.as_deref() == Some("library") {
                        return library(node);
                    }
                    if self.state.all {
                        return true;
                    }
                    let ancestors = self.model.ancestors(node);
                    ancestors
                        .iter()
                        .filter(|id| self.model.node(id).is_some())
                        .all(|id| self.state.opened.contains(*id))
                        && ancestors.last().is_none_or(|id| {
                            self.model
                                .node(id)
                                .and_then(|parent| parent.parent_id.as_deref())
                                .is_none_or(|parent| !ancestors.contains(&parent))
                        })
                })
                .collect();
        }
        let mut ids = HashSet::new();
        for node in &self.model.nodes {
            let matches = std::iter::once(node.title.as_str())
                .chain(node.summary.as_deref())
                .chain(node.sections.iter().flat_map(|section| {
                    std::iter::once(section.text.as_str()).chain(section.reason.as_deref())
                }))
                .any(|value| value.to_lowercase().contains(&query));
            if matches {
                ids.insert(node.id.as_str());
                ids.extend(self.model.ancestors(node));
            }
        }
        self.model
            .nodes
            .iter()
            .filter(|node| ids.contains(node.id.as_str()) && library(node))
            .collect()
    }

    fn draw(&mut self) {
        if self.destroyed {
            return;
        }
        let visible = self.shown();
        let layout = layout(&self.model, &visible);
        let _ = self.root.class_list().add_1("solution-route");
        for (name, value) in [
            ("data-solution-route-id", self.model.id.as_str()),
            ("data-solution-route-basis", self.model.basis.as_str()),
        ] {
            let _ = self.root.set_attribute(name, value);
        }
        for (name, value) in [
            ("data-solution-expanded", self.expanded),
            ("data-solution-reading", self.state.reading),
            ("data-solution-compact", self.compact),
            ("data-solution-more", self.state.more),
            ("data-solution-detail", self.state.detail),
        ] {
            let _ = self
                .root
                .set_attribute(name, if value { "true" } else { "false" });
        }
        if self.expanded {
            let _ = self.root.set_attribute("role", "dialog");
            let _ = self.root.set_attribute("aria-modal", "true");
            let _ = self.root.set_attribute("aria-label", &self.model.title);
        } else {
            self.clear_dialog();
        }
        self.root.set_inner_html(&markup::render(
            &self.model,
            &self.state,
            self.compact,
            self.expanded,
            &visible,
            &layout,
        ));
        let Some(viewport) = self.get(VIEWPORT) else {
            return;
        };
        let frame = (viewport.client_width(), viewport.client_height());
        let refit = self.state.fitted
            && !self.state.reading
            && self
                .state
                .fit_frame
                .is_some_and(|old| old.0 != 0 && old != frame);
        let size = (f64::from(layout.width), f64::from(layout.height));
        let zoom = if refit {
            self.fit_zoom(frame, size)
        } else {
            self.state.zoom
        };
        if let Some(space) = self.get(".solution-route-scaled") {
            pixel(&space, "width", size.0 * zoom);
            pixel(&space, "height", size.1 * zoom);
        }
        if let Some(canvas) = self.get(CANVAS) {
            pixel(&canvas, "width", size.0);
            pixel(&canvas, "height", size.1);
            style(&canvas, "transform", &format!("scale({zoom})"));
        }
        for button in elements::<HtmlElement>(&self.root, NODE) {
            if let Some(position) = button
                .get_attribute("data-solution-node")
                .and_then(|id| layout.boxes.get(id.as_str()))
            {
                for (property, value) in [
                    ("left", position.x),
                    ("top", position.y),
                    ("width", position.width),
                    ("height", position.height),
                ] {
                    pixel(&button, property, value.into());
                }
            }
        }
        if refit {
            self.state.fit_frame = Some(frame);
            self.state.zoom = zoom;
            self.state.left = 0.0;
            self.state.top = 0.0;
            if let Some(output) = self.get(r#"[data-solution-zoom="reset"] output"#) {
                output.set_text_content(Some(&format!("{}%", (zoom * 100.0).round())));
            }
        }
        scroll_to(&viewport, self.state.left, self.state.top);
        if let Some(render) = &self.render_rich {
            for element in elements::<HtmlElement>(&self.root, "[data-solution-prose]") {
                let block =
                    element.get_attribute("data-solution-prose").as_deref() == Some("block");
                let text = element.text_content().unwrap_or_default();
                render(&element, &text, block);
            }
        }
        self.save();
    }

    fn save(&self) {
        MEMORIES.with(|memories| {
            memories
                .borrow_mut()
                .insert(self.model.id.clone(), self.state.clone())
        });
    }

    fn select(&mut self, id: &str, focus_node: bool) -> Option<Notice> {
        if self.destroyed {
            return None;
        }
        let node = self.model.node(id)?;
        self.state.selected = id.to_owned();
        if !self.state.all {
            self.state.opened.extend(
                self.model
                    .ancestors(node)
                    .into_iter()
                    .filter(|id| self.model.node(id).is_some())
                    .map(str::to_owned),
            );
        }
        if !self.state.query.is_empty() && !self.shown().iter().any(|node| node.id == id) {
            self.state.query.clear();
        }
        if self.compact && !self.state.reading {
            self.state.detail = true;
        }
        self.draw();
        if self.state.reading {
            if focus_node {
                if self.expanded
                    && let Some(scroller) = self.detail_scroller()
                {
                    scroller.set_scroll_top(0);
                }
                self.on(HEADING);
                if let Some(inspector) = self.get(INSPECTOR) {
                    scroll_into(&inspector, ScrollLogicalPosition::Nearest);
                }
            }
        } else if let Some(button) = by_attribute(&self.root, "data-solution-node", id) {
            scroll_into(&button, ScrollLogicalPosition::Nearest);
            if focus_node {
                focus(Some(button));
            }
        }
        Some(Notice::Selected(id.to_owned()))
    }

    fn draw_visible_selection(&mut self) -> Option<Notice> {
        let previous = self.state.selected.clone();
        if !self.state.reading {
            self.state.selected =
                visible_selection(&self.model, &self.shown(), &previous).to_owned();
        }
        self.draw();
        if !self.state.reading {
            self.reveal();
        }
        (previous != self.state.selected).then(|| Notice::Selected(self.state.selected.clone()))
    }

    fn reading(&mut self, reading: bool) -> Option<Notice> {
        if reading == self.state.reading {
            return None;
        }
        self.state.reading = reading;
        let notice = self.draw_visible_selection();
        if reading {
            self.on(HEADING);
        } else {
            self.reveal();
            self.on(PRESSED);
        }
        if !self.expanded
            && let Some(tools) = self.get(".solution-route-tools")
        {
            scroll_into(
                &tools,
                if reading {
                    ScrollLogicalPosition::Start
                } else {
                    ScrollLogicalPosition::Nearest
                },
            );
        }
        notice
    }

    fn fit_zoom(&self, frame: (i32, i32), size: (f64, f64)) -> f64 {
        let exact = 1.0_f64
            .min(f64::from(frame.0 - 10) / size.0)
            .min(f64::from(frame.1 - 10) / size.1);
        exact.max(if self.compact && !self.expanded {
            0.75
        } else {
            0.00001
        })
    }

    fn fit(&mut self) {
        let Some(viewport) = self.get(VIEWPORT) else {
            return;
        };
        let layout = layout(&self.model, &self.shown());
        let frame = (viewport.client_width(), viewport.client_height());
        self.state.zoom = self.fit_zoom(frame, (layout.width.into(), layout.height.into()));
        self.state.fit_frame = Some(frame);
        self.state.fitted = true;
        self.state.left = 0.0;
        self.state.top = 0.0;
        self.draw();
        if !self.state.reading {
            self.reveal();
        }
    }

    fn reveal(&mut self) {
        let Some(viewport) = self.get(VIEWPORT) else {
            return;
        };
        let Some(button) = self.get(PRESSED).or_else(|| self.get(NODE)) else {
            return;
        };
        let covered = if self.compact && self.state.detail {
            self.get(".solution-route-detail")
                .filter(|drawer| drawer.get_client_rects().length() > 0)
                .map_or(0, |drawer| drawer.offset_width())
        } else {
            0
        };
        let width = f64::from((viewport.client_width() - covered).max(160));
        let height = f64::from(viewport.client_height());
        let left = f64::from(button.offset_left()) * self.state.zoom;
        let top = f64::from(button.offset_top()) * self.state.zoom;
        let right = left + f64::from(button.offset_width()) * self.state.zoom;
        let bottom = top + f64::from(button.offset_height()) * self.state.zoom;
        let (x, y) = scroll(&viewport);
        let x = if left < x {
            left
        } else if right > x + width {
            right - width
        } else {
            x
        };
        let y = if top < y {
            top
        } else if bottom > y + height {
            bottom - height
        } else {
            y
        };
        scroll_to(&viewport, x, y);
        (self.state.left, self.state.top) = scroll(&viewport);
        self.save();
    }

    fn zoom(&mut self, viewport: &HtmlElement, next: f64, position: Option<(f64, f64)>) {
        let (px, py) = if let Some((x, y)) = position {
            let rect = viewport.get_bounding_client_rect();
            (x - rect.left(), y - rect.top())
        } else {
            (
                f64::from(viewport.client_width()) / 2.0,
                f64::from(viewport.client_height()) / 2.0,
            )
        };
        let (left, top) = scroll(viewport);
        let (cx, cy) = ((left + px) / self.state.zoom, (top + py) / self.state.zoom);
        self.state.fitted = false;
        let zoom = ((next * 100.0).round() / 100.0).clamp(0.2, 2.5);
        self.state.zoom = zoom;
        self.state.left = (cx * zoom - px).max(0.0);
        self.state.top = (cy * zoom - py).max(0.0);
        self.draw();
    }

    fn overflow(&self, element: &HtmlElement) -> String {
        self.window
            .get_computed_style(element)
            .ok()
            .flatten()
            .and_then(|style| style.get_property_value("overflow-y").ok())
            .unwrap_or_default()
    }

    fn page_scroller(&self) -> Option<HtmlElement> {
        self.document.scrolling_element()?.dyn_into().ok()
    }

    fn detail_scroller(&self) -> Option<HtmlElement> {
        if self.expanded
            && let Some(workspace) = self.get(".solution-route-workspace")
            && self.overflow(&workspace) == "auto"
        {
            return Some(workspace);
        }
        let inspector = self.get(INSPECTOR)?;
        if self.overflow(&inspector) != "visible" {
            return Some(inspector);
        }
        let mut parent = inspector.parent_element();
        while let Some(element) = parent {
            parent = element.parent_element();
            if let Ok(element) = element.dyn_into::<HtmlElement>()
                && matches!(self.overflow(&element).as_str(), "auto" | "scroll")
            {
                return Some(element);
            }
        }
        self.page_scroller()
    }

    fn detail_anchors(&self) -> Vec<HtmlElement> {
        elements(
            &self.root,
            "[data-solution-heading], [data-solution-section-heading], .solution-route-records li",
        )
    }

    fn scrollport_top(&self, scroller: &HtmlElement) -> f64 {
        if self.page_scroller().as_ref() == Some(scroller) {
            return 0.0;
        }
        let top = |node: &HtmlElement| {
            node.get_bounding_client_rect().top() + f64::from(node.client_top())
        };
        let mut edge = top(scroller).max(0.0);
        let mut parent = scroller.parent_element();
        while let Some(element) = parent {
            parent = element.parent_element();
            if let Ok(element) = element.dyn_into::<HtmlElement>()
                && matches!(
                    self.overflow(&element).as_str(),
                    "auto" | "scroll" | "hidden" | "clip"
                )
            {
                edge = edge.max(top(&element));
            }
        }
        edge
    }

    fn detail_position(&self) -> Option<DetailPosition> {
        let scroller = self.detail_scroller()?;
        let top = self.scrollport_top(&scroller);
        let anchors = self.detail_anchors();
        let index = anchors
            .iter()
            .rposition(|anchor| anchor.get_bounding_client_rect().top() <= top)
            .unwrap_or(0);
        Some(DetailPosition {
            top: scroller.scroll_top(),
            index,
            offset: anchors
                .get(index)
                .map_or(0.0, |anchor| anchor.get_bounding_client_rect().top() - top),
        })
    }

    fn restore_detail(&self, position: Option<DetailPosition>) {
        let (Some(position), Some(scroller)) = (position, self.detail_scroller()) else {
            return;
        };
        if self.expanded
            && !self.state.reading
            && position.top == 0
            && scroller.class_list().contains("solution-route-workspace")
        {
            scroller.set_scroll_top(0);
            return;
        }
        if !self.expanded && self.page_scroller().as_ref() != Some(&scroller) {
            scroll_into(&scroller, ScrollLogicalPosition::Nearest);
        }
        if let Some(anchor) = self.detail_anchors().get(position.index) {
            let delta = anchor.get_bounding_client_rect().top()
                - self.scrollport_top(&scroller)
                - position.offset;
            scroller.set_scroll_top((f64::from(scroller.scroll_top()) + delta).round() as i32);
        } else {
            scroller.set_scroll_top(position.top);
        }
    }

    fn expand(&mut self, expanded: bool) {
        if self.expanded == expanded {
            return;
        }
        let position = self.detail_position();
        self.expanded = expanded;
        if let Some(body) = self.document.body() {
            if expanded {
                self.previous_overflow = body
                    .style()
                    .get_property_value("overflow")
                    .unwrap_or_default();
                style(&body, "overflow", "hidden");
            } else {
                style(&body, "overflow", &self.previous_overflow);
            }
        }
        self.draw();
        self.restore_detail(position);
        if !self.state.reading {
            self.reveal();
        }
        self.on(EXPAND);
    }

    fn clear_dialog(&self) {
        for name in ["role", "aria-modal", "aria-label"] {
            let _ = self.root.remove_attribute(name);
        }
    }

    fn click(&mut self, target: &Element) -> Option<Notice> {
        let button: HtmlElement = target.closest("button").ok()??.dyn_into().ok()?;
        if !self.root.contains(Some(&button)) {
            return None;
        }
        if let Some(id) = button
            .get_attribute("data-solution-node")
            .or_else(|| button.get_attribute("data-solution-select"))
        {
            return self.select(&id, true);
        }
        if button.has_attribute("data-solution-more") {
            self.state.more = !self.state.more;
            self.draw();
            self.on("[data-solution-more]");
        } else if let Some(read) = button.get_attribute("data-solution-view") {
            return self.reading(read == "read");
        } else if let Some(index) = button.get_attribute("data-solution-section") {
            if let Some(heading) = by_attribute(&self.root, "data-solution-section-heading", &index)
            {
                if let Some(details) = heading
                    .closest("details")
                    .ok()
                    .flatten()
                    .and_then(|el| el.dyn_into::<HtmlDetailsElement>().ok())
                {
                    details.set_open(true);
                }
                focus(Some(heading.clone()));
                scroll_into(&heading, ScrollLogicalPosition::Start);
            }
        } else if let Some(id) = button.get_attribute("data-solution-open") {
            let action = self.model.node(&id)?.action.as_ref()?.target.clone();
            self.expand(false);
            return Some(Notice::Open(action));
        } else if button.has_attribute("data-solution-all") {
            self.state.all = !self.state.all && self.state.opened.is_empty();
            self.state.opened.clear();
            let notice = self.draw_visible_selection();
            self.on("[data-solution-all]");
            return notice;
        } else if button.has_attribute("data-solution-library") {
            self.state.library = !self.state.library;
            let notice = self.draw_visible_selection();
            self.on("[data-solution-library]");
            return notice;
        } else if let Some(id) = button.get_attribute("data-solution-children") {
            if self.state.all {
                self.state.all = false;
                self.state.opened = self
                    .model
                    .nodes
                    .iter()
                    .filter_map(|node| node.parent_id.clone())
                    .collect();
            }
            if !self.state.opened.remove(&id) {
                self.state.opened.insert(id);
            }
            let notice = self.draw_visible_selection();
            self.on("[data-solution-children]");
            return notice;
        } else if button.has_attribute("data-solution-expand") {
            self.expand(!self.expanded);
        } else if button.has_attribute("data-solution-detail-close")
            || button.has_attribute("data-solution-detail-toggle")
        {
            self.state.detail =
                !self.state.detail && button.has_attribute("data-solution-detail-toggle");
            self.draw();
            self.on(DETAIL_TOGGLE);
        } else if let Some(zoom) = button.get_attribute("data-solution-zoom") {
            if zoom == "fit" {
                self.fit();
            } else if let Some(viewport) = self.get(VIEWPORT) {
                let next = match zoom.as_str() {
                    "reset" => 1.0,
                    "in" => self.state.zoom + 0.1,
                    _ => self.state.zoom - 0.1,
                };
                self.zoom(&viewport, next, None);
            }
            focus(by_attribute(&self.root, "data-solution-zoom", &zoom));
        } else if let Some(step) = button.get_attribute("data-solution-step") {
            let nodes: Vec<_> = if self.state.reading {
                self.model.nodes.iter().collect()
            } else {
                self.shown()
            };
            let selected = visible_selection(&self.model, &nodes, &self.state.selected);
            let index = nodes
                .iter()
                .position(|node| node.id == selected)
                .unwrap_or(0);
            let index = if step == "next" {
                (index + 1).min(nodes.len().saturating_sub(1))
            } else {
                index.saturating_sub(1)
            };
            if let Some(id) = nodes.get(index).map(|node| node.id.clone()) {
                return self.select(&id, true);
            }
        }
        None
    }

    fn keydown(&mut self, target: &Element, event: &KeyboardEvent) -> Option<Notice> {
        if event.is_composing() {
            return None;
        }
        let key = event.key();
        if self.expanded && key == "Escape" {
            event.prevent_default();
            event.stop_propagation();
            self.expand(false);
            return None;
        }
        if self.expanded && key == "Tab" {
            let focusable: Vec<HtmlElement> = elements::<HtmlElement>(
                &self.root,
                r#"button,input,select,summary,[tabindex="0"]"#,
            )
            .into_iter()
            .filter(|element| {
                !element.has_attribute("disabled") && element.get_client_rects().length() > 0
            })
            .collect();
            let active = self.document.active_element();
            if let (Some(first), Some(last), Some(active)) =
                (focusable.first(), focusable.last(), active)
            {
                if event.shift_key() && active == *first.as_ref() {
                    event.prevent_default();
                    let _ = last.focus();
                } else if !event.shift_key() && active == *last.as_ref() {
                    event.prevent_default();
                    let _ = first.focus();
                }
            }
        }
        let Some(node) = target.closest(NODE).ok().flatten() else {
            if target.class_list().contains("solution-route-viewport")
                && !event.ctrl_key()
                && !event.meta_key()
                && !event.alt_key()
                && matches!(key.as_str(), "+" | "=" | "-" | "0")
                && let Ok(viewport) = target.clone().dyn_into::<HtmlElement>()
            {
                event.prevent_default();
                let next = match key.as_str() {
                    "0" => 1.0,
                    "-" => self.state.zoom - 0.1,
                    _ => self.state.zoom + 0.1,
                };
                self.zoom(&viewport, next, None);
            }
            return None;
        };
        if !matches!(
            key.as_str(),
            "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown" | "Home" | "End"
        ) {
            return None;
        }
        event.prevent_default();
        let id = node.get_attribute("data-solution-node")?;
        let nodes = self.shown();
        let incoming = matches!(key.as_str(), "ArrowLeft" | "ArrowUp");
        let next = match key.as_str() {
            "Home" => nodes.first().copied(),
            "End" => nodes.last().copied(),
            _ => self
                .model
                .related(&id, incoming)
                .map(|(_, node)| node)
                .find(|node| nodes.iter().any(|other| node.id == other.id))
                .or_else(|| {
                    let index = nodes.iter().position(|node| node.id == id)?;
                    let index = if incoming {
                        index.checked_sub(1)?
                    } else {
                        index + 1
                    };
                    nodes.get(index).copied()
                }),
        }
        .map(|node| node.id.clone())?;
        self.select(&next, true)
    }

    fn search(&mut self, input: HtmlInputElement, pending: Option<Model>) {
        let value = input.value();
        if value == self.state.query && pending.is_none() {
            return;
        }
        let range = selection(&input);
        self.state.query = value;
        self.state.left = 0.0;
        self.state.top = 0.0;
        if let Some(model) = pending {
            self.update(model);
        } else {
            self.draw();
        }
        self.reveal();
        if let Some(input) = query::<HtmlInputElement>(&self.root, SEARCH) {
            restore_selection(&input, range);
        }
    }

    fn hover(&self, id: &str) {
        if self.state.reading {
            return;
        }
        let Some(canvas) = self.get(CANVAS) else {
            return;
        };
        let paths: Vec<_> = elements::<Element>(&canvas, "path[data-solution-edge]")
            .into_iter()
            .filter_map(|path| {
                let from = path.get_attribute("data-from")?;
                let to = path.get_attribute("data-to")?;
                Some((path, from, to))
            })
            .collect();
        let mut direct = HashSet::from([id]);
        let mut hit = direct.clone();
        for (_, from, to) in &paths {
            if from == id {
                direct.insert(to.as_str());
            }
            if to == id {
                direct.insert(from.as_str());
            }
        }
        for forward in [false, true] {
            let mut pending = vec![id];
            while let Some(id) = pending.pop() {
                for (_, from, to) in &paths {
                    let (a, b) = if forward { (from, to) } else { (to, from) };
                    if a == id && hit.insert(b.as_str()) {
                        pending.push(b);
                    }
                }
            }
        }
        let _ = canvas.set_attribute("data-hover", "true");
        for node in elements::<Element>(&canvas, NODE) {
            let id = node.get_attribute("data-solution-node").unwrap_or_default();
            let _ = node
                .class_list()
                .toggle_with_force("is-hover-hit", hit.contains(id.as_str()));
            let _ = node
                .class_list()
                .toggle_with_force("is-hover-direct", direct.contains(id.as_str()));
        }
        for (path, from, to) in &paths {
            let _ = path.class_list().toggle_with_force(
                "is-hover-hit",
                hit.contains(from.as_str()) && hit.contains(to.as_str()),
            );
            let _ = path
                .class_list()
                .toggle_with_force("is-hover-direct", from == id || to == id);
        }
    }

    fn clear_hover(&self) {
        if let Some(canvas) = self.get(CANVAS)
            && canvas.has_attribute("data-hover")
        {
            let _ = canvas.remove_attribute("data-hover");
            for item in elements::<Element>(&canvas, ".is-hover-hit, .is-hover-direct") {
                let _ = item
                    .class_list()
                    .remove_2("is-hover-hit", "is-hover-direct");
            }
        }
    }

    fn stop_drag(&mut self) {
        if let Some(drag) = self.drag.take() {
            let _ = drag.viewport.remove_attribute("data-dragging");
        }
    }

    fn event(&mut self, name: &str, event: Event) -> Option<Notice> {
        let target = element(&event)?;
        match name {
            "click" => return self.click(&target),
            "change" if target.has_attribute("data-solution-reader-select") => {
                let notice =
                    self.select(&target.dyn_into::<HtmlSelectElement>().ok()?.value(), true);
                self.on(READER);
                return notice;
            }
            "compositionstart" | "compositionend" | "input"
                if target.has_attribute("data-solution-search") =>
            {
                let input = target.dyn_into::<HtmlInputElement>().ok()?;
                match name {
                    "compositionstart" => self.composing = Some(input),
                    "compositionend" => {
                        self.composing = None;
                        let pending = self.pending.take();
                        self.search(input, pending);
                    }
                    _ if !event
                        .dyn_ref::<InputEvent>()
                        .is_some_and(InputEvent::is_composing)
                        && self.composing.as_ref() != Some(&input) =>
                    {
                        self.search(input, None)
                    }
                    _ => {}
                }
            }
            "toggle" if self.root.contains(Some(&target)) => {
                if let Some(id) = target.get_attribute("data-solution-details")
                    && let Ok(details) = target.dyn_into::<HtmlDetailsElement>()
                {
                    self.state.details.insert(id, details.open());
                    self.save();
                }
            }
            "scroll" if target.class_list().contains("solution-route-viewport") => {
                let viewport = target.dyn_into::<HtmlElement>().ok()?;
                (self.state.left, self.state.top) = scroll(&viewport);
                self.save();
            }
            "keydown" => return self.keydown(&target, event.dyn_ref::<KeyboardEvent>()?),
            "wheel" if !self.state.reading => {
                let event = event.dyn_ref::<WheelEvent>()?;
                if event.ctrl_key() || event.meta_key() {
                    let viewport = target
                        .closest(VIEWPORT)
                        .ok()??
                        .dyn_into::<HtmlElement>()
                        .ok()?;
                    event.prevent_default();
                    let factor = (-event.delta_y()
                        * if event.delta_mode() == 1 { 0.05 } else { 0.002 })
                    .exp();
                    self.zoom(
                        &viewport,
                        self.state.zoom * factor,
                        Some((event.client_x().into(), event.client_y().into())),
                    );
                }
            }
            "dblclick" if !self.state.reading => {
                if target.closest("button").ok()?.is_none() {
                    let viewport = target
                        .closest(VIEWPORT)
                        .ok()??
                        .dyn_into::<HtmlElement>()
                        .ok()?;
                    let event = event.dyn_ref::<MouseEvent>()?;
                    let next = if self.state.zoom >= 1.45 {
                        1.0
                    } else {
                        self.state.zoom * 1.35
                    };
                    self.zoom(
                        &viewport,
                        next,
                        Some((event.client_x().into(), event.client_y().into())),
                    );
                }
            }
            "pointerover" => {
                if let Some(id) = target
                    .closest(NODE)
                    .ok()
                    .flatten()
                    .and_then(|node| node.get_attribute("data-solution-node"))
                {
                    self.hover(&id);
                }
            }
            "pointerleave" => self.clear_hover(),
            "pointerdown" => {
                let event = event.dyn_ref::<PointerEvent>()?;
                if event.button() == 0
                    && event.pointer_type() != "touch"
                    && target.closest("button").ok()?.is_none()
                {
                    let viewport = target
                        .closest(VIEWPORT)
                        .ok()??
                        .dyn_into::<HtmlElement>()
                        .ok()?;
                    self.drag = Some(Drag {
                        origin: (event.client_x().into(), event.client_y().into()),
                        scroll: scroll(&viewport),
                        viewport: viewport.clone(),
                    });
                    let _ = viewport.set_pointer_capture(event.pointer_id());
                    let _ = viewport.set_attribute("data-dragging", "true");
                }
            }
            "pointermove" => {
                if let Some(drag) = &self.drag {
                    let event = event.dyn_ref::<PointerEvent>()?;
                    scroll_to(
                        &drag.viewport,
                        drag.scroll.0 - f64::from(event.client_x()) + drag.origin.0,
                        drag.scroll.1 - f64::from(event.client_y()) + drag.origin.1,
                    );
                }
            }
            "pointerup" | "pointercancel" => self.stop_drag(),
            _ => {}
        }
        None
    }

    fn update(&mut self, model: Model) {
        if self.destroyed {
            return;
        }
        let same = self.model.id == model.id;
        if same
            && self
                .composing
                .as_ref()
                .is_some_and(|input| input.is_connected())
        {
            self.pending = Some(model);
            return;
        }
        self.composing = None;
        self.pending = None;
        let previous = self.state.selected.clone();
        let changed_initial = self.model.initial != model.initial;
        if !same {
            self.save();
            self.state = Memory::load(&model);
        }
        if same
            && changed_initial
            && let Some(id) = model
                .initial
                .as_deref()
                .filter(|id| model.node(id).is_some())
        {
            self.state.selected = id.to_owned();
        }
        if model.node(&self.state.selected).is_none() {
            self.state.selected = model
                .initial
                .as_deref()
                .filter(|id| model.node(id).is_some())
                .or_else(|| model.nodes.first().map(|node| node.id.as_str()))
                .unwrap_or("")
                .to_owned();
        }
        self.model = model;
        let active: Option<HtmlElement> = self
            .document
            .active_element()
            .filter(|active| self.root.contains(Some(active)))
            .and_then(|active| active.dyn_into().ok());
        let attribute = active.as_ref().and_then(|active| {
            active
                .get_attribute_names()
                .iter()
                .filter_map(|value| value.as_string())
                .find(|name| name.starts_with("data-solution-"))
                .and_then(|name| active.get_attribute(&name).map(|value| (name, value)))
        });
        let viewport_focused = active
            .as_ref()
            .is_some_and(|active| active.class_list().contains("solution-route-viewport"));
        let pre_index = active
            .as_ref()
            .filter(|active| active.tag_name() == "PRE")
            .and_then(|active| {
                elements::<HtmlElement>(&self.root, "pre")
                    .iter()
                    .position(|pre| pre == active)
            });
        let details_id = active
            .as_ref()
            .filter(|active| active.tag_name() == "SUMMARY")
            .and_then(|active| active.parent_element())
            .and_then(|parent| parent.get_attribute("data-solution-details"));
        let search = active
            .as_ref()
            .filter(|active| active.has_attribute("data-solution-search"))
            .and_then(|active| active.dyn_ref::<HtmlInputElement>());
        let range = search.and_then(selection);
        let details = (same && previous == self.state.selected).then(|| {
            elements::<HtmlDetailsElement>(&self.root, "details")
                .iter()
                .map(HtmlDetailsElement::open)
                .collect::<Vec<_>>()
        });
        let detail_top = self
            .detail_scroller()
            .map_or(0, |scroller| scroller.scroll_top());
        self.draw();
        if let Some(details) = details {
            for (index, item) in elements::<HtmlDetailsElement>(&self.root, "details")
                .iter()
                .enumerate()
            {
                item.set_open(details.get(index).copied().unwrap_or(false));
            }
        }
        if let Some((attribute, value)) = attribute {
            focus(by_attribute(&self.root, &attribute, &value));
        } else if viewport_focused {
            self.on(VIEWPORT);
        } else if let Some(index) = pre_index {
            focus(
                elements::<HtmlElement>(&self.root, "pre")
                    .get(index)
                    .cloned(),
            );
        } else if let Some(id) = details_id
            && let Some(details) = by_attribute(&self.root, "data-solution-details", &id)
        {
            focus(query(&details, "summary"));
        }
        if search.is_some()
            && let Some(input) = query::<HtmlInputElement>(&self.root, SEARCH)
        {
            restore_selection(&input, range);
        }
        if let Some(scroller) = self.detail_scroller() {
            scroller.set_scroll_top(detail_top);
        }
    }

    fn destroy(&mut self) {
        if self.destroyed {
            return;
        }
        self.destroyed = true;
        self.save();
        if self.expanded
            && let Some(body) = self.document.body()
        {
            style(&body, "overflow", &self.previous_overflow);
        }
        self.clear_dialog();
        let _ = self.root.remove_attribute("data-solution-expanded");
        let _ = self.root.remove_attribute("data-solution-reading");
        self.root.set_inner_html("");
    }
}
