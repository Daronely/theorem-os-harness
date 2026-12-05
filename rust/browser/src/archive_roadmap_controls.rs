use crate::browser::Listener;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, Event, FocusOptions, HtmlElement, KeyboardEvent, MouseEvent, PointerEvent,
    ScrollIntoViewOptions, ScrollLogicalPosition, WheelEvent, Window,
};

const NODE: &str = "[data-process-node]";
const CARD_WIDTH: f64 = 296.0;
const CARD_HEIGHT: f64 = 168.0;

thread_local! {
    static CURRENT: RefCell<Option<Mount>> = const { RefCell::new(None) };
    static PREFERRED_MODE: Cell<Option<Mode>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Graph,
    List,
}

impl Mode {
    fn parse(value: Option<&str>) -> Self {
        if value == Some("list") {
            Self::List
        } else {
            Self::Graph
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Graph => "graph",
            Self::List => "list",
        }
    }
}

#[wasm_bindgen]
pub fn archive_roadmap_mode() -> String {
    preferred_mode(web_sys::window().as_ref()).name().to_owned()
}

fn preferred_mode(window: Option<&Window>) -> Mode {
    PREFERRED_MODE.with(|mode| {
        mode.get().unwrap_or_else(|| {
            if window.is_some_and(narrow) {
                Mode::List
            } else {
                Mode::Graph
            }
        })
    })
}

fn narrow(window: &Window) -> bool {
    window
        .inner_width()
        .ok()
        .and_then(|width| width.as_f64())
        .is_some_and(|width| width < 701.0)
}

#[wasm_bindgen]
pub fn mount_archive_roadmap() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing archive window")?;
    let document = window.document().ok_or("Missing archive document")?;
    let viewport = document
        .query_selector(".process-map-viewport")?
        .map(Element::dyn_into::<HtmlElement>)
        .transpose()?;
    CURRENT.with(|slot| {
        let mut current = slot.borrow_mut();
        if current
            .as_ref()
            .is_some_and(|mounted| viewport.as_ref() == Some(&mounted.view.viewport))
        {
            return Ok(());
        }
        let previous = current.take().map(|mounted| mounted.view.position());
        if let Some(viewport) = viewport {
            *current = Some(Mount::new(window, document, viewport, previous.as_ref())?);
        }
        Ok(())
    })
}

struct Position {
    key: String,
    selected: String,
    scale: f64,
    scroll: (f64, f64),
}

struct Drag {
    id: i32,
    x: f64,
    y: f64,
    scroll: (f64, f64),
}

struct Edge {
    element: Element,
    from: String,
    to: String,
}

struct View {
    window: Window,
    document: Document,
    section: HtmlElement,
    viewport: HtmlElement,
    space: HtmlElement,
    canvas: HtmlElement,
    scale_label: Element,
    nodes: Vec<(String, HtmlElement)>,
    edges: Vec<Edge>,
    width: f64,
    height: f64,
    key: String,
    selected: String,
    scale: Cell<f64>,
    saved_scroll: Cell<(f64, f64)>,
    expanded: Cell<bool>,
    previous_overflow: RefCell<Option<String>>,
    drag: Cell<Option<Drag>>,
}

impl View {
    fn mode(&self) -> Mode {
        Mode::parse(self.section.get_attribute("data-map-mode").as_deref())
    }

    fn show_mode(&self, mode: Mode) {
        let _ = self.section.set_attribute("data-map-mode", mode.name());
        for button in elements::<Element>(&self.section, "[data-map-mode]").unwrap_or_default() {
            pressed(
                &button,
                button.get_attribute("data-map-mode").as_deref() == Some(mode.name()),
            );
        }
    }

    fn choose_mode(&self, mode: Mode) {
        PREFERRED_MODE.with(|preferred| preferred.set(Some(mode)));
        self.show_mode(mode);
    }

    fn position(&self) -> Position {
        Position {
            key: self.key.clone(),
            selected: self.selected.clone(),
            scale: self.scale.get(),
            scroll: self.saved_scroll.get(),
        }
    }

    fn save_scroll(&self) {
        self.saved_scroll.set((
            f64::from(self.viewport.scroll_left()),
            f64::from(self.viewport.scroll_top()),
        ));
    }

    fn scroll(&self, left: f64, top: f64) {
        self.viewport.set_scroll_left(left.round() as i32);
        self.viewport.set_scroll_top(top.round() as i32);
    }

    fn resize(&self) {
        let scale = self.scale.get();
        let _ = self
            .canvas
            .style()
            .set_property("transform", &format!("scale({scale})"));
        size(&self.space, self.width * scale, self.height * scale);
        self.scale_label
            .set_text_content(Some(&format!("{}%", (scale * 100.0).round())));
        let _ = self
            .viewport
            .set_attribute("data-map-scale", &scale.to_string());
    }

    fn zoom(&self, next: f64, anchor: Option<(f64, f64)>, minimum: f64) {
        let scale = round_scale(next).clamp(minimum, 2.5);
        let (x, y) = match anchor {
            Some((x, y)) => {
                let rect = self.viewport.get_bounding_client_rect();
                (x - rect.left(), y - rect.top())
            }
            None => (
                f64::from(self.viewport.client_width()) / 2.0,
                f64::from(self.viewport.client_height()) / 2.0,
            ),
        };
        let old = self.scale.replace(scale);
        let cx = (f64::from(self.viewport.scroll_left()) + x) / old;
        let cy = (f64::from(self.viewport.scroll_top()) + y) / old;
        self.resize();
        self.scroll((cx * scale - x).max(0.0), (cy * scale - y).max(0.0));
        self.save_scroll();
    }

    fn fit(&self, padding: f64) -> f64 {
        1.0_f64
            .min((f64::from(self.viewport.client_width()) - padding) / self.width)
            .min((f64::from(self.viewport.client_height()) - padding) / self.height)
    }

    fn set_expanded(&self, expanded: bool) {
        if self.expanded.replace(expanded) == expanded {
            return;
        }
        let _ = self
            .section
            .set_attribute("data-map-expanded", if expanded { "true" } else { "false" });
        if let Ok(Some(button)) = self.section.query_selector("[data-map-expand]") {
            let _ = button.set_attribute("aria-expanded", if expanded { "true" } else { "false" });
            if let Ok(Some(label)) = button.query_selector("span") {
                let en = self
                    .document
                    .document_element()
                    .and_then(|root| root.get_attribute("lang"))
                    .is_some_and(|lang| lang.to_ascii_lowercase().starts_with("en"));
                label.set_text_content(Some(match (en, expanded) {
                    (true, true) => "Close",
                    (false, true) => "退出全屏",
                    (true, false) => "Expand",
                    (false, false) => "全屏放大",
                }));
            }
        }
        if expanded {
            let _ = self.section.set_attribute("role", "dialog");
            let _ = self.section.set_attribute("aria-modal", "true");
            if let Some(body) = self.document.body() {
                let style = body.style();
                self.previous_overflow
                    .replace(style.get_property_value("overflow").ok());
                let _ = style.set_property("overflow", "hidden");
            }
        } else {
            let _ = self.section.remove_attribute("role");
            let _ = self.section.remove_attribute("aria-modal");
            self.restore_overflow();
        }
        self.resize();
    }

    fn restore_overflow(&self) {
        if let Some(overflow) = self.previous_overflow.take()
            && let Some(body) = self.document.body()
        {
            let _ = body.style().set_property("overflow", &overflow);
        }
    }

    fn click(&self, event: &Event) {
        let Some(control) = closest(
            event,
            "button[data-map-mode], button[data-map-focus], button[data-map-all-edges], button[data-map-expand], button[data-map-overview], [data-map-zoom]",
        ) else {
            return;
        };
        if let Some(mode) = control.get_attribute("data-map-mode") {
            let mode = Mode::parse(Some(&mode));
            if mode != self.mode() {
                self.save_scroll();
                self.choose_mode(mode);
                if mode == Mode::Graph {
                    self.resize();
                    let (left, top) = self.saved_scroll.get();
                    self.scroll(left, top);
                } else {
                    self.set_expanded(false);
                    self.scroll(0.0, 0.0);
                }
            }
        } else if control.has_attribute("data-map-focus") {
            self.toggle(&control, "data-map-focus", "spine", "all");
        } else if control.has_attribute("data-map-all-edges") {
            self.toggle(&control, "data-map-edges", "all", "direct");
        } else if control.has_attribute("data-map-expand") {
            if self.mode() == Mode::List {
                self.choose_mode(Mode::Graph);
            }
            self.set_expanded(!self.expanded.get());
        } else if self.mode() == Mode::Graph {
            if control.has_attribute("data-map-overview") {
                self.scale.set(round_scale(self.fit(28.0)).max(0.22));
                self.resize();
                self.scroll(0.0, 0.0);
                self.save_scroll();
            } else if let Some(zoom) = control.get_attribute("data-map-zoom") {
                self.zoom_control(&zoom);
            }
        }
    }

    fn toggle(&self, button: &Element, attribute: &str, enabled: &str, disabled: &str) {
        let on = self.section.get_attribute(attribute).as_deref() != Some(enabled);
        let _ = self
            .section
            .set_attribute(attribute, if on { enabled } else { disabled });
        pressed(button, on);
    }

    fn zoom_control(&self, control: &str) {
        let floor = if narrow(&self.window) { 0.6 } else { 0.45 };
        let expanded = self.expanded.get();
        let fit = self.fit(30.0);
        if control == "fit" && !expanded && fit < floor {
            self.save_scroll();
            self.choose_mode(Mode::List);
            self.scroll(0.0, 0.0);
            return;
        }
        let minimum = if expanded { 0.22 } else { floor };
        let scale = self.scale.get();
        let next = match control {
            "fit" => fit.max(minimum),
            "actual" => 1.0,
            "in" => scale * 1.2,
            _ => scale / 1.2,
        };
        self.zoom(next, None, minimum);
        if control == "fit" {
            self.scroll(0.0, 0.0);
            self.save_scroll();
        }
    }

    fn wheel(&self, event: &Event) {
        let Some(wheel) = event.dyn_ref::<WheelEvent>() else {
            return;
        };
        if self.mode() == Mode::List || !(wheel.ctrl_key() || wheel.meta_key()) {
            return;
        }
        event.prevent_default();
        let factor = if wheel.delta_mode() == WheelEvent::DOM_DELTA_LINE {
            0.05
        } else {
            0.002
        };
        self.zoom(
            self.scale.get() * (-wheel.delta_y() * factor).exp(),
            Some(point(wheel)),
            0.22,
        );
    }

    fn double_click(&self, event: &Event) {
        let Some(mouse) = event.dyn_ref::<MouseEvent>() else {
            return;
        };
        if self.mode() == Mode::Graph && closest(event, "button").is_none() {
            let scale = self.scale.get();
            let next = if scale >= 1.45 {
                1.0
            } else {
                (scale * 1.35).min(2.2)
            };
            self.zoom(next, Some(point(mouse)), 0.22);
        }
    }

    fn start_drag(&self, event: &Event) {
        let Some(pointer) = event.dyn_ref::<PointerEvent>() else {
            return;
        };
        if pointer.pointer_type() == "touch"
            || pointer.button() != 0
            || closest(event, "button").is_some()
        {
            return;
        }
        let (x, y) = point(pointer);
        let id = pointer.pointer_id();
        self.save_scroll();
        self.drag.set(Some(Drag {
            id,
            x,
            y,
            scroll: self.saved_scroll.get(),
        }));
        let _ = self.viewport.set_pointer_capture(id);
        let _ = self.viewport.class_list().add_1("is-dragging");
    }

    fn move_drag(&self, event: &Event) {
        let Some(pointer) = event.dyn_ref::<PointerEvent>() else {
            return;
        };
        let Some(drag) = self.drag.take() else { return };
        if pointer.pointer_id() == drag.id {
            let (x, y) = point(pointer);
            self.scroll(drag.scroll.0 - x + drag.x, drag.scroll.1 - y + drag.y);
        }
        self.drag.set(Some(drag));
    }

    fn end_drag(&self) {
        self.drag.set(None);
        let _ = self.viewport.class_list().remove_1("is-dragging");
    }

    fn keyboard(&self, event: &Event) {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        if target(event).as_ref() != Some(self.viewport.as_ref()) {
            return;
        }
        let (scale, movement) = match key.key().as_str() {
            "+" | "=" => (Some(self.scale.get() * 1.2), (0.0, 0.0)),
            "-" => (Some(self.scale.get() / 1.2), (0.0, 0.0)),
            "0" => (Some(1.0), (0.0, 0.0)),
            "ArrowLeft" => (None, (-100.0, 0.0)),
            "ArrowRight" => (None, (100.0, 0.0)),
            "ArrowUp" => (None, (0.0, -100.0)),
            "ArrowDown" => (None, (0.0, 100.0)),
            _ => return,
        };
        event.prevent_default();
        if let Some(scale) = scale {
            self.zoom(scale, None, 0.22);
        } else {
            self.viewport.scroll_by_with_x_and_y(movement.0, movement.1);
        }
    }

    fn escape(&self, event: &Event) {
        if self.expanded.get()
            && event
                .dyn_ref::<KeyboardEvent>()
                .is_some_and(|key| key.key() == "Escape")
        {
            event.prevent_default();
            self.set_expanded(false);
            if let Ok(button) = required(&self.section, "[data-map-expand]") {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                let _ = button.focus_with_options(&options);
            }
        }
    }

    fn hover(&self, id: &str) {
        if self.mode() != Mode::Graph {
            return;
        }
        let mut hit = HashSet::from([id]);
        for forwards in [false, true] {
            let mut pending = vec![id];
            while let Some(current) = pending.pop() {
                for edge in &self.edges {
                    let (from, to) = if forwards {
                        (&edge.from, &edge.to)
                    } else {
                        (&edge.to, &edge.from)
                    };
                    if from == current && hit.insert(to) {
                        pending.push(to);
                    }
                }
            }
        }
        let direct: HashSet<_> = std::iter::once(id)
            .chain(self.edges.iter().filter_map(|edge| {
                if edge.from == id {
                    Some(edge.to.as_str())
                } else if edge.to == id {
                    Some(edge.from.as_str())
                } else {
                    None
                }
            }))
            .collect();
        let _ = self.canvas.set_attribute("data-map-hover", "true");
        for (node_id, node) in &self.nodes {
            hover_classes(
                node,
                hit.contains(node_id.as_str()),
                direct.contains(node_id.as_str()),
            );
        }
        for edge in &self.edges {
            hover_classes(
                &edge.element,
                hit.contains(edge.from.as_str()) && hit.contains(edge.to.as_str()),
                edge.from == id || edge.to == id,
            );
        }
    }

    fn clear_hover(&self) {
        let _ = self.canvas.remove_attribute("data-map-hover");
        for node in self
            .nodes
            .iter()
            .map(|(_, node)| node.as_ref())
            .chain(self.edges.iter().map(|edge| &edge.element))
        {
            hover_classes(node, false, false);
        }
    }

    fn place(&self, previous: Option<&Position>) {
        self.resize();
        let scale = self.scale.get();
        let width = f64::from(self.viewport.client_width());
        let height = f64::from(self.viewport.client_height());
        if let Some(previous) = previous {
            self.scroll(previous.scroll.0, previous.scroll.1);
        } else {
            let top = self
                .nodes
                .iter()
                .find(|(id, _)| id == "problem")
                .map_or_else(
                    || (self.height * scale - height) / 2.0,
                    |(_, start)| {
                        (attr_number(start, "data-map-y") + CARD_HEIGHT / 2.0) * scale
                            - height / 2.0
                    },
                );
            self.scroll(0.0, top.max(0.0));
        }
        if self.selected != "problem"
            && previous.is_none_or(|previous| previous.selected != self.selected)
            && let Some((_, selected)) = self.nodes.iter().find(|(id, _)| id == &self.selected)
        {
            let left =
                (attr_number(selected, "data-map-x") + CARD_WIDTH / 2.0) * scale - width / 2.0;
            let top =
                (attr_number(selected, "data-map-y") + CARD_HEIGHT / 2.0) * scale - height / 2.0;
            self.scroll(left, top);
        }
        self.save_scroll();
    }
}

struct Mount {
    view: Rc<View>,
    _listeners: Vec<Listener>,
}

impl Drop for Mount {
    fn drop(&mut self) {
        self.view.restore_overflow();
    }
}

impl Mount {
    fn new(
        window: Window,
        document: Document,
        viewport: HtmlElement,
        previous: Option<&Position>,
    ) -> Result<Self, JsValue> {
        let space = required(&viewport, ".process-map-space")?;
        let canvas = required(&viewport, ".process-map-canvas")?;
        let section: HtmlElement = viewport
            .closest(".process-roadmap")?
            .or(viewport.closest(".process-map-shell")?)
            .ok_or("Missing archive roadmap shell")?
            .dyn_into()?;
        let scale_label = section
            .query_selector(".process-map-scale")?
            .ok_or("Missing archive roadmap scale")?;
        let (width, height) = (
            attr_number(&viewport, "data-map-width"),
            attr_number(&viewport, "data-map-height"),
        );
        let key = viewport.get_attribute("data-map-key").unwrap_or_default();
        let selected = viewport
            .get_attribute("data-map-selected")
            .unwrap_or_default();
        let previous = previous.filter(|previous| previous.key == key);
        let scale = previous.map_or_else(
            || {
                (if narrow(&window) { 0.85_f64 } else { 1.0 })
                    .max(((f64::from(viewport.client_width()) - 28.0) / width).min(1.0))
            },
            |previous| previous.scale,
        );
        // Set positions through CSSOM for the workbench's content policy.
        size(&canvas, width, height);
        let nodes: Vec<_> = elements::<HtmlElement>(&canvas, NODE)?
            .into_iter()
            .filter_map(|node| {
                let id = node.get_attribute("data-process-node")?;
                let style = node.style();
                let _ =
                    style.set_property("left", &format!("{}px", attr_number(&node, "data-map-x")));
                let _ =
                    style.set_property("top", &format!("{}px", attr_number(&node, "data-map-y")));
                Some((id, node))
            })
            .collect();
        let edges = elements::<Element>(&canvas, "path[data-map-edge]")?
            .into_iter()
            .map(|element| Edge {
                from: element.get_attribute("data-from").unwrap_or_default(),
                to: element.get_attribute("data-to").unwrap_or_default(),
                element,
            })
            .collect();
        let view = Rc::new(View {
            window,
            document,
            section,
            viewport,
            space,
            canvas,
            scale_label,
            nodes,
            edges,
            width,
            height,
            key,
            selected,
            scale: Cell::new(scale),
            saved_scroll: Cell::new((0.0, 0.0)),
            expanded: Cell::new(false),
            previous_overflow: RefCell::new(None),
            drag: Cell::new(None),
        });
        view.show_mode(preferred_mode(Some(&view.window)));
        view.place(previous);
        let mut listeners = Vec::new();
        let mut listen = |target, event, handler: fn(&View, &Event)| {
            let view = view.clone();
            Listener::new(target, event, move |event| handler(&view, &event))
                .map(|listener| listeners.push(listener))
        };
        listen(view.section.clone().into(), "click", View::click)?;
        listen(view.window.clone().into(), "keydown", View::escape)?;
        for (event, handler) in [
            (
                "scroll",
                (|view: &View, _: &Event| view.save_scroll()) as fn(&View, &Event),
            ),
            ("wheel", View::wheel),
            ("dblclick", View::double_click),
            ("pointerdown", View::start_drag),
            ("pointermove", View::move_drag),
            ("pointerup", |view, _| view.end_drag()),
            ("pointercancel", |view, _| view.end_drag()),
            ("keydown", View::keyboard),
            ("focusin", |_, event| {
                if let Some(node) = closest(event, NODE) {
                    let options = ScrollIntoViewOptions::new();
                    options.set_block(ScrollLogicalPosition::Nearest);
                    options.set_inline(ScrollLogicalPosition::Nearest);
                    node.scroll_into_view_with_scroll_into_view_options(&options);
                }
            }),
        ] {
            listen(view.viewport.clone().into(), event, handler)?;
        }
        listen(view.canvas.clone().into(), "pointerover", |view, event| {
            if let Some(id) =
                closest(event, NODE).and_then(|node| node.get_attribute("data-process-node"))
            {
                view.hover(&id);
            }
        })?;
        listen(view.canvas.clone().into(), "pointerleave", |view, _| {
            view.clear_hover()
        })?;
        Ok(Self {
            view,
            _listeners: listeners,
        })
    }
}

fn elements<T: JsCast>(element: &Element, selector: &str) -> Result<Vec<T>, JsValue> {
    let nodes = element.query_selector_all(selector)?;
    Ok((0..nodes.length())
        .filter_map(|index| nodes.item(index)?.dyn_into().ok())
        .collect())
}

fn required(element: &Element, selector: &str) -> Result<HtmlElement, JsValue> {
    element
        .query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(&format!("Missing archive roadmap element {selector}")))?
        .dyn_into()
        .map_err(Into::into)
}

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn closest(event: &Event, selector: &str) -> Option<Element> {
    target(event)?.closest(selector).ok()?
}

fn pressed(element: &Element, value: bool) {
    let _ = element.set_attribute("aria-pressed", if value { "true" } else { "false" });
}

fn point(event: &MouseEvent) -> (f64, f64) {
    (f64::from(event.client_x()), f64::from(event.client_y()))
}

fn round_scale(scale: f64) -> f64 {
    (scale * 100.0).round() / 100.0
}

fn attr_number(element: &Element, attribute: &str) -> f64 {
    element
        .get_attribute(attribute)
        .and_then(|value| value.parse().ok())
        .unwrap_or_default()
}

fn size(element: &HtmlElement, width: f64, height: f64) {
    let style = element.style();
    let _ = style.set_property("width", &format!("{width}px"));
    let _ = style.set_property("height", &format!("{height}px"));
}

fn hover_classes(element: &Element, hit: bool, direct: bool) {
    let classes = element.class_list();
    let _ = classes.toggle_with_force("is-hover-hit", hit);
    let _ = classes.toggle_with_force("is-hover-direct", direct);
}
