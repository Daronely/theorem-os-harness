use crate::{browser::Listener, browser_translate::translated};
use js_sys::Function;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, FocusOptions, HtmlButtonElement, HtmlElement, KeyboardEvent, MouseEvent,
    PointerEvent, WheelEvent, Window,
};

const MIN_ZOOM: f64 = 0.3;
const MAX_ZOOM: f64 = 2.5;

struct Drag {
    id: i32,
    x: i32,
    y: i32,
    left: f64,
    top: f64,
}

struct Viewport {
    frame: HtmlElement,
    pane: HtmlElement,
    graph: HtmlElement,
    level: HtmlButtonElement,
    zoom_in: HtmlButtonElement,
    zoom_out: HtmlButtonElement,
    expand: HtmlButtonElement,
    window: Window,
    translate: Function,
    zoom: f64,
    layout: Option<(f64, f64)>,
    drag: Option<Drag>,
}

impl Viewport {
    fn fit(&self) -> f64 {
        let Some((width, height)) = self.layout else {
            return 1.0;
        };
        let style = self.window.get_computed_style(&self.pane).ok().flatten();
        let px = |property| {
            style
                .as_ref()
                .and_then(|style| style.get_property_value(property).ok())
                .and_then(|value| value.trim_end_matches("px").parse::<f64>().ok())
                .filter(|value| value.is_finite())
        };
        let pane_height = px("max-height")
            .filter(|height| *height > 0.0)
            .unwrap_or(f64::from(self.pane.client_height()));
        let available = (pane_height
            - px("padding-top").unwrap_or_default()
            - px("padding-bottom").unwrap_or_default())
        .max(180.0);
        (f64::from(self.pane.client_width()) / width)
            .min(available / height)
            .min(1.0)
    }

    fn apply_zoom(&self) -> Result<(), JsValue> {
        if self.zoom == 1.0 {
            self.graph.style().remove_property("zoom")?;
        } else {
            self.graph
                .style()
                .set_property("zoom", &self.zoom.to_string())?;
        }
        let label = format!("{:.0}%", self.zoom * 100.0);
        if self.level.text_content().as_deref() != Some(&label) {
            self.level.set_text_content(Some(&label));
        }
        self.zoom_in.set_disabled(self.zoom >= MAX_ZOOM);
        self.zoom_out.set_disabled(self.zoom <= MIN_ZOOM);
        Ok(())
    }

    fn zoom_to(
        &mut self,
        scale: f64,
        anchor: Option<(i32, i32)>,
        fit: bool,
    ) -> Result<(), JsValue> {
        let previous = self.zoom;
        self.zoom = ((scale * 100.0).round() / 100.0).clamp(MIN_ZOOM, MAX_ZOOM);
        let (x, y) = match anchor {
            Some((x, y)) => {
                let rect = self.pane.get_bounding_client_rect();
                (f64::from(x) - rect.left(), f64::from(y) - rect.top())
            }
            None => (
                f64::from(self.pane.client_width()) / 2.0,
                f64::from(self.pane.client_height()) / 2.0,
            ),
        };
        let content_x = (f64::from(self.pane.scroll_left()) + x) / previous;
        let content_y = (f64::from(self.pane.scroll_top()) + y) / previous;
        self.apply_zoom()?;
        if fit {
            self.pane.scroll_to_with_x_and_y(0.0, 0.0);
        } else {
            self.pane
                .scroll_to_with_x_and_y(content_x * self.zoom - x, content_y * self.zoom - y);
        }
        Ok(())
    }

    fn zoom_action(&mut self, action: &str) -> Result<(), JsValue> {
        let scale = match action {
            "in" => self.zoom * 1.2,
            "out" => self.zoom / 1.2,
            "reset" => 1.0,
            "fit" => self.fit(),
            _ => return Ok(()),
        };
        self.zoom_to(scale, None, action == "fit")
    }

    fn expanded(&self) -> bool {
        self.frame.get_attribute("data-expanded").as_deref() == Some("true")
    }

    fn set_expanded(&self, expanded: bool) -> Result<(), JsValue> {
        let value = if expanded { "true" } else { "false" };
        self.frame.set_attribute("data-expanded", value)?;
        self.expand.set_attribute("aria-expanded", value)?;
        let key = if expanded {
            "收起画布"
        } else {
            "展开画布"
        };
        self.expand
            .set_text_content(Some(&translated(&self.translate, key, &[])));
        if expanded {
            self.frame.set_attribute("role", "dialog")?;
            self.frame.set_attribute("aria-modal", "true")?;
        } else {
            self.frame.remove_attribute("role")?;
            self.frame.remove_attribute("aria-modal")?;
        }
        Ok(())
    }

    fn on_click(&mut self, event: &Event) -> Result<(), JsValue> {
        let Some(button) = target_button(event) else {
            return Ok(());
        };
        if let Some(action) = button.get_attribute("data-collab-graph-zoom") {
            self.zoom_action(&action)?;
        } else if button == *self.expand.as_ref() {
            self.set_expanded(!self.expanded())?;
        }
        Ok(())
    }

    fn on_key(&mut self, event: &KeyboardEvent) -> Result<(), JsValue> {
        let key = event.key();
        if key == "Escape" && self.expanded() && self.frame.get_client_rects().length() > 0 {
            event.prevent_default();
            self.set_expanded(false)?;
            return focus(&self.expand);
        }
        let on_pane = event
            .target()
            .as_ref()
            .is_some_and(|target| target == self.pane.as_ref());
        if !on_pane || event.alt_key() || event.ctrl_key() || event.meta_key() {
            return Ok(());
        }
        let action = match key.as_str() {
            "+" | "=" => "in",
            "-" => "out",
            "0" => "reset",
            _ => return Ok(()),
        };
        event.prevent_default();
        self.zoom_action(action)
    }

    fn pan_start(&mut self, event: &PointerEvent) -> Result<(), JsValue> {
        if event.pointer_type() != "mouse"
            || event.button() != 0
            || target_button(event).is_some()
            || event.offset_x() >= self.pane.client_width()
            || event.offset_y() >= self.pane.client_height()
        {
            return Ok(());
        }
        self.pane.set_pointer_capture(event.pointer_id())?;
        self.drag = Some(Drag {
            id: event.pointer_id(),
            x: event.client_x(),
            y: event.client_y(),
            left: f64::from(self.pane.scroll_left()),
            top: f64::from(self.pane.scroll_top()),
        });
        self.pane.class_list().add_1("panning")?;
        event.prevent_default();
        focus(&self.pane)
    }

    fn pan_move(&self, event: &PointerEvent) {
        if let Some(drag) = self
            .drag
            .as_ref()
            .filter(|drag| drag.id == event.pointer_id())
        {
            self.pane.scroll_to_with_x_and_y(
                drag.left - f64::from(event.client_x() - drag.x),
                drag.top - f64::from(event.client_y() - drag.y),
            );
        }
    }

    fn pan_end(&mut self, event: &PointerEvent) -> Result<(), JsValue> {
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.id == event.pointer_id())
        {
            self.drag = None;
            self.pane.class_list().remove_1("panning")?;
        }
        Ok(())
    }
}

fn target_button(event: &Event) -> Option<Element> {
    event
        .target()?
        .dyn_into::<Element>()
        .ok()?
        .closest("button")
        .ok()
        .flatten()
}

fn focus(element: &HtmlElement) -> Result<(), JsValue> {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    element.focus_with_options(&options)
}

#[wasm_bindgen]
pub struct WorkbenchGraphViewport {
    view: Rc<RefCell<Viewport>>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchGraphViewport {
    #[wasm_bindgen(constructor)]
    pub fn new(root: HtmlElement, translate: Function) -> Result<Self, JsValue> {
        let find = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let frame: HtmlElement = find(".collab-graph-frame")?.unchecked_into();
        let pane: HtmlElement = find(".collab-graph-scroll")?.unchecked_into();
        let window = root
            .owner_document()
            .and_then(|document| document.default_view())
            .ok_or("Missing graph window")?;
        let view = Rc::new(RefCell::new(Viewport {
            frame: frame.clone(),
            pane: pane.clone(),
            graph: find("[data-collab-graph]")?.unchecked_into(),
            level: find("[data-collab-graph-zoom-level]")?.unchecked_into(),
            zoom_in: find(r#"[data-collab-graph-zoom="in"]"#)?.unchecked_into(),
            zoom_out: find(r#"[data-collab-graph-zoom="out"]"#)?.unchecked_into(),
            expand: find("[data-collab-graph-expand]")?.unchecked_into(),
            window: window.clone(),
            translate,
            zoom: 1.0,
            layout: None,
            drag: None,
        }));
        let attach = |target, event, handler: fn(&mut Viewport, Event) -> Result<(), JsValue>| {
            let view = Rc::clone(&view);
            Listener::new(target, event, move |event| {
                if let Ok(mut view) = view.try_borrow_mut()
                    && let Err(error) = handler(&mut view, event)
                {
                    web_sys::console::error_1(&error);
                }
            })
        };
        let listeners = vec![
            attach(frame.into(), "click", |view, event| view.on_click(&event))?,
            attach(window.into(), "keydown", |view, event| {
                view.on_key(event.unchecked_ref())
            })?,
            attach(pane.clone().into(), "pointerdown", |view, event| {
                view.pan_start(event.unchecked_ref())
            })?,
            attach(pane.clone().into(), "pointermove", |view, event| {
                view.pan_move(event.unchecked_ref());
                Ok(())
            })?,
            attach(pane.clone().into(), "lostpointercapture", |view, event| {
                view.pan_end(event.unchecked_ref())
            })?,
            attach(pane.clone().into(), "wheel", |view, event| {
                let event = event.unchecked_ref::<WheelEvent>();
                if !event.ctrl_key() && !event.meta_key() {
                    return Ok(());
                }
                event.prevent_default();
                let factor = if event.delta_mode() == WheelEvent::DOM_DELTA_LINE {
                    0.05
                } else {
                    0.0015
                };
                view.zoom_to(
                    view.zoom * (-event.delta_y() * factor).exp(),
                    Some((event.client_x(), event.client_y())),
                    false,
                )
            })?,
            attach(pane.into(), "dblclick", |view, event| {
                if target_button(&event).is_some() {
                    return Ok(());
                }
                let event = event.unchecked_ref::<MouseEvent>();
                let scale = if view.zoom >= 1.45 {
                    1.0
                } else {
                    (view.zoom * 1.35).min(2.2)
                };
                view.zoom_to(scale, Some((event.client_x(), event.client_y())), false)
            })?,
        ];
        Ok(Self {
            view,
            _listeners: listeners,
        })
    }

    pub fn set_layout(&self, width: f64, height: f64) {
        self.view.borrow_mut().layout = Some((width, height));
    }
}
