use super::{Input, build_axis};
use crate::{browser::Listener, browser_translate::translated};
use js_sys::{Date, Function};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, HtmlElement, KeyboardEvent, PointerEvent};

#[derive(Clone, Copy)]
struct Span {
    start: f64,
    end: f64,
}

impl Span {
    fn ratio(self, value: f64) -> f64 {
        (value - self.start) / (self.end - self.start)
    }

    fn at(self, ratio: f64) -> f64 {
        self.start + ratio * (self.end - self.start)
    }
}

fn elapsed(millis: f64) -> String {
    if !millis.is_finite() {
        return "+--:--".into();
    }
    let seconds = (millis.max(0.0) / 1000.0) as u64;
    let minutes = seconds / 60 % 60;
    let remainder = seconds % 60;
    if seconds >= 3600 {
        format!("+{:02}:{minutes:02}:{remainder:02}", seconds / 3600)
    } else {
        format!("+{minutes:02}:{remainder:02}")
    }
}

struct Block {
    span: Span,
    node: Element,
    lane: String,
    key: String,
    label: String,
}

struct Drag {
    pointer: i32,
    left: f64,
    width: f64,
    from: f64,
    to: f64,
    key: Option<String>,
}

struct Timeline {
    span: Span,
    blocks: Vec<Block>,
}

struct Page {
    lanes: HtmlElement,
    track: Element,
    mark: HtmlElement,
    brush: HtmlElement,
    status: Element,
    cursor: RefCell<Option<(String, String)>>,
    timeline: RefCell<Option<Timeline>>,
    active_window: RefCell<Option<Span>>,
    drag: RefCell<Option<Drag>>,
    action: Function,
}

impl Page {
    fn emit(&self, action: &str, first: JsValue, second: JsValue) {
        if let Err(error) = self
            .action
            .call3(&JsValue::UNDEFINED, &action.into(), &first, &second)
        {
            wasm_bindgen::throw_val(error);
        }
    }

    fn pick(&self, span: Span) {
        self.emit("window", span.start.into(), span.end.into());
    }

    fn cursor(&self) -> Option<(String, String)> {
        self.cursor.borrow().clone()
    }

    fn paint_cursor(&self) -> Result<(), JsValue> {
        let timeline = self.timeline.borrow();
        let cursor = self.cursor.borrow();
        let mut description = None;
        if let Some(timeline) = timeline.as_ref() {
            for block in &timeline.blocks {
                let selected = cursor
                    .as_ref()
                    .is_some_and(|(lane, key)| lane == &block.lane && key == &block.key);
                block
                    .node
                    .class_list()
                    .toggle_with_force("cursor", selected)?;
                if selected {
                    description = Some(block.label.as_str());
                }
            }
        }
        self.status.set_text_content(description);
        Ok(())
    }

    fn key(&self, event: KeyboardEvent) -> Result<(), JsValue> {
        let snapshot = self.timeline.borrow();
        let Some(timeline) = snapshot.as_ref() else {
            return Ok(());
        };
        let cursor = self.cursor();
        let position = cursor.as_ref().and_then(|(lane, key)| {
            timeline
                .blocks
                .iter()
                .position(|block| &block.lane == lane && &block.key == key)
        });
        let picked = match event.key().as_str() {
            direction @ ("ArrowRight" | "ArrowLeft") => {
                event.prevent_default();
                let last = timeline.blocks.len() - 1;
                let position = if direction == "ArrowRight" {
                    position.map_or(0, |position| (position + 1).min(last))
                } else {
                    position.map_or(last, |position| position.saturating_sub(1))
                };
                let next = &timeline.blocks[position];
                let cursor = (next.lane.clone(), next.key.clone());
                self.cursor.replace(Some(cursor.clone()));
                Some(Ok(cursor))
            }
            "Enter" if position.is_some() => {
                event.prevent_default();
                position.map(|position| Err(Some(timeline.blocks[position].span)))
            }
            "Escape" if self.active_window.borrow().is_some() => {
                event.prevent_default();
                event.stop_propagation();
                Some(Err(None))
            }
            _ => None,
        };
        // An action can synchronously redraw this view.
        drop(snapshot);
        match picked {
            Some(Ok((lane, key))) => {
                self.paint_cursor()?;
                self.emit("cursor", lane.into(), key.into());
            }
            Some(Err(Some(span))) => self.pick(span),
            Some(Err(None)) => self.emit("clear", JsValue::UNDEFINED, JsValue::UNDEFINED),
            None => {}
        }
        Ok(())
    }

    fn down(&self, event: PointerEvent) -> Result<(), JsValue> {
        if event.button() != 0 || self.timeline.borrow().is_none() || self.drag.borrow().is_some() {
            return Ok(());
        }
        let bounds = self.track.get_bounding_client_rect();
        if bounds.width() <= 0.0 {
            return Ok(());
        }
        let key = event
            .target()
            .and_then(|node| node.dyn_into::<Element>().ok())
            .and_then(|node| node.closest("[data-block]").ok().flatten())
            .and_then(|node| node.get_attribute("data-block"));
        let from = ((f64::from(event.client_x()) - bounds.left()) / bounds.width()).clamp(0.0, 1.0);
        self.lanes.set_pointer_capture(event.pointer_id())?;
        self.drag.replace(Some(Drag {
            pointer: event.pointer_id(),
            left: bounds.left(),
            width: bounds.width(),
            from,
            to: from,
            key,
        }));
        Ok(())
    }

    fn move_brush(&self, event: PointerEvent) -> Result<(), JsValue> {
        if let Some(drag) = self
            .drag
            .borrow_mut()
            .as_mut()
            .filter(|drag| drag.pointer == event.pointer_id())
        {
            drag.to = ((f64::from(event.client_x()) - drag.left) / drag.width).clamp(0.0, 1.0);
            let style = self.brush.style();
            style.set_property("left", &percent(drag.from.min(drag.to)))?;
            style.set_property("width", &percent((drag.to - drag.from).abs()))?;
            self.brush.set_hidden(false);
        }
        Ok(())
    }

    fn up(&self, event: PointerEvent) -> Result<(), JsValue> {
        if !self
            .drag
            .borrow()
            .as_ref()
            .is_some_and(|drag| drag.pointer == event.pointer_id())
        {
            return Ok(());
        }
        let Some(drag) = self.drag.take() else {
            return Ok(());
        };
        self.brush.set_hidden(true);
        if event.type_() != "pointerup" {
            return Ok(());
        }
        if (drag.to - drag.from).abs() * drag.width < 4.0 {
            if let Some(key) = drag.key {
                self.emit("reveal", key.into(), JsValue::UNDEFINED);
            }
        } else {
            let span = self
                .timeline
                .borrow()
                .as_ref()
                .map(|timeline| timeline.span);
            if let Some(span) = span {
                self.pick(Span {
                    start: span.at(drag.from.min(drag.to)),
                    end: span.at(drag.from.max(drag.to)),
                });
            }
        }
        Ok(())
    }
}

fn percent(value: f64) -> String {
    format!("{}%", value * 100.0)
}

fn position(node: &HtmlElement, axis: Span, range: Span) -> Result<(), JsValue> {
    let style = node.style();
    style.set_property("left", &percent(axis.ratio(range.start)))?;
    style.set_property(
        "width",
        &format!(
            "max(3px, {})",
            percent((range.end - range.start) / (axis.end - axis.start))
        ),
    )
}

fn node(document: &Document, tag: &str, class: &str) -> Result<HtmlElement, JsValue> {
    let element = document
        .create_element(tag)?
        .unchecked_into::<HtmlElement>();
    if !class.is_empty() {
        element.set_class_name(class);
    }
    Ok(element)
}

#[wasm_bindgen]
pub struct TrajectoryTimelineView {
    root: Element,
    translate: Function,
    worker_phase_label: Function,
    document: Document,
    page: Rc<Page>,
    lane_end: Element,
    start: Element,
    end: Element,
    rows: Vec<Element>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl TrajectoryTimelineView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        translate: Function,
        worker_phase_label: Function,
        action: Function,
    ) -> Result<Self, JsValue> {
        root.set_class_name("trajectory-overview");
        root.set_inner_html(r#"<figcaption><span></span><span class="trajectory-note"></span></figcaption>
<div class="trajectory-lanes" role="group" tabindex="0" data-focus-key="trajectory-lanes">
  <div class="trajectory-axis"><span></span><div class="trajectory-axis-track"><time></time><time></time></div></div>
  <div class="trajectory-overlay" aria-hidden="true"><span></span><div class="trajectory-overlay-track">
    <span class="trajectory-window-mark" hidden></span><span class="trajectory-brush" hidden></span>
  </div></div>
</div><p class="sr-only" aria-live="polite"></p>"#);
        let query = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let t = |key| translated(&translate, key, &[]);
        query("figcaption span:first-child")?.set_text_content(Some(&t("时间总览")));
        query("figcaption .trajectory-note")?
            .set_text_content(Some(&t("拖动选一段时间只看这段的步骤，点色块打开那一步")));
        let lanes: HtmlElement = query(".trajectory-lanes")?.unchecked_into();
        lanes.set_attribute(
            "aria-label",
            &t("时间总览：按左右方向键逐个选择尝试，回车只看这段时间，Esc 取消"),
        )?;
        let page = Rc::new(Page {
            lanes,
            track: query(".trajectory-axis-track")?,
            mark: query(".trajectory-window-mark")?.unchecked_into(),
            brush: query(".trajectory-brush")?.unchecked_into(),
            status: query("[aria-live]")?,
            cursor: RefCell::default(),
            timeline: RefCell::default(),
            active_window: RefCell::default(),
            drag: RefCell::default(),
            action,
        });
        let mut listeners = Vec::new();
        for (event, handler) in [
            (
                "pointerdown",
                Page::down as fn(&Page, PointerEvent) -> Result<(), JsValue>,
            ),
            ("pointermove", Page::move_brush),
            ("pointerup", Page::up),
            ("pointercancel", Page::up),
            ("lostpointercapture", Page::up),
        ] {
            let page = page.clone();
            listeners.push(Listener::new(
                page.lanes.clone().into(),
                event,
                move |event| {
                    if let Err(error) = handler(&page, event.unchecked_into()) {
                        wasm_bindgen::throw_val(error);
                    }
                },
            )?);
        }
        listeners.push(Listener::new(page.lanes.clone().into(), "keydown", {
            let page = page.clone();
            move |event| {
                if let Err(error) = page.key(event.unchecked_into()) {
                    wasm_bindgen::throw_val(error);
                }
            }
        })?);
        Ok(Self {
            document: root.owner_document().ok_or("Missing trajectory document")?,
            lane_end: query(".trajectory-axis")?,
            start: query("time:first-child")?,
            end: query("time:last-child")?,
            root,
            translate,
            worker_phase_label,
            page,
            rows: Vec::new(),
            _listeners: listeners,
        })
    }

    pub fn update(
        &mut self,
        input: &str,
        selection: &JsValue,
        cursor: &JsValue,
    ) -> Result<(), JsValue> {
        let input: Input =
            serde_json::from_str(input).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let axis = build_axis(&input, &self.translate, &self.worker_phase_label).filter(|axis| {
            axis.lanes
                .iter()
                .map(|lane| lane.blocks.len())
                .sum::<usize>()
                >= 2
        });
        for row in self.rows.drain(..) {
            row.remove();
        }
        let Some(axis) = axis else {
            self.root.set_attribute("hidden", "")?;
            self.page.timeline.replace(None);
            return Ok(());
        };
        self.root.remove_attribute("hidden")?;
        let span = Span {
            start: axis.start,
            end: axis.end,
        };
        let origin = Date::parse(&input.run.created_at);
        self.start
            .set_text_content(Some(&elapsed(axis.start - origin)));
        self.end.set_text_content(Some(&elapsed(axis.end - origin)));
        let mut blocks = Vec::new();
        for lane in axis.lanes {
            let row = node(&self.document, "div", "trajectory-lane")?;
            let name = node(&self.document, "span", "trajectory-lane-name")?;
            name.set_title(lane.name);
            name.set_text_content(Some(lane.name));
            row.append_child(&name)?;
            let track = node(&self.document, "div", "trajectory-lane-track")?;
            for block in lane.blocks {
                let element = node(&self.document, "span", "trajectory-block")?;
                if matches!(block.tone, "running" | "passed" | "failed" | "warning") {
                    element.class_list().add_1(block.tone)?;
                }
                let label = translated(
                    &self.translate,
                    "{0}：{1}，{2} 到 {3}",
                    &[
                        lane.name,
                        &block.label,
                        &elapsed(block.start - origin),
                        &elapsed(block.end - origin),
                    ],
                );
                element.set_title(&label);
                element.set_attribute("data-block", block.key)?;
                let range = Span {
                    start: block.start,
                    end: block.end,
                };
                position(&element, span, range)?;
                track.append_child(&element)?;
                blocks.push(Block {
                    span: range,
                    node: element.into(),
                    lane: lane.id.into(),
                    key: block.key.into(),
                    label,
                });
            }
            row.append_child(&track)?;
            self.page.lanes.insert_before(&row, Some(&self.lane_end))?;
            self.rows.push(row.into());
        }
        blocks.sort_by(|a, b| {
            a.span
                .start
                .total_cmp(&b.span.start)
                .then_with(|| a.span.end.total_cmp(&b.span.end))
        });
        self.page.timeline.replace(Some(Timeline { span, blocks }));
        let cursor = js_sys::Array::from(cursor);
        self.page
            .cursor
            .replace(cursor.get(0).as_string().zip(cursor.get(1).as_string()));
        self.page.paint_cursor()?;
        let selection = js_sys::Array::from(selection);
        let active = selection
            .get(0)
            .as_f64()
            .zip(selection.get(1).as_f64())
            .map(|(start, end)| Span { start, end });
        self.page.active_window.replace(active);
        self.page.mark.set_hidden(active.is_none());
        if let Some(active) = active {
            position(&self.page.mark, span, active)?;
        }
        Ok(())
    }
}
