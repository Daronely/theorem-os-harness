//! Source and correspondence navigation for the self-contained formalization report.
use js_sys::{Function, JSON};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, EventTarget, HtmlElement, KeyboardEvent, ScrollBehavior, ScrollToOptions,
    Window,
};

#[cfg(feature = "workbench")]
mod hosted;

#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
struct Span {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
struct Correspondence {
    lean: Vec<Span>,
}

#[derive(Deserialize)]
struct Target {
    lines: LineRange,
}

#[derive(Deserialize)]
struct LineRange {
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
struct Evidence {
    correspondences: Vec<Correspondence>,
    targets: Vec<Target>,
}

const FRAGMENT: &str = r#"[data-action="correspondence"]"#;

struct Fragment {
    key: (Option<String>, Option<String>),
    levels: Vec<Vec<usize>>,
    level: usize,
}

#[derive(Serialize)]
struct Step<'a> {
    indices: &'a [usize],
    level: usize,
    levels: usize,
}

impl Fragment {
    fn from_element(element: &Element) -> Self {
        let parse = |encoded: &str| {
            encoded
                .split_whitespace()
                .filter_map(|index| index.parse().ok())
                .collect()
        };
        let base = element.get_attribute("data-correspondence");
        let wider = element.get_attribute("data-wider");
        let mut levels = vec![parse(base.as_deref().unwrap_or_default())];
        if let Some(wider) = wider.as_deref() {
            levels.extend(
                wider
                    .split(';')
                    .filter(|level| !level.is_empty())
                    .map(parse),
            );
        }
        Self {
            key: (base, wider),
            levels,
            level: 0,
        }
    }

    fn step(&self) -> Step<'_> {
        Step {
            indices: &self.levels[self.level],
            level: self.level,
            levels: self.levels.len(),
        }
    }

    fn advance(&mut self) -> Vec<usize> {
        self.level = (self.level + 1) % self.levels.len();
        self.levels[self.level].clone()
    }
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "lowercase")]
enum Pane {
    Lean,
    #[default]
    Prose,
}

#[derive(Default)]
struct Selection {
    pane: Pane,
    active: Vec<usize>,
    pinned: Vec<Span>,
    fragment: Option<Fragment>,
}

struct Report {
    window: Window,
    split: Element,
    lean: Element,
    prose: Element,
    rows: Vec<Element>,
    evidence: Evidence,
    whole: HashSet<usize>,
    selection: RefCell<Selection>,
    active_lines: RefCell<Vec<usize>>,
    hover_lines: RefCell<Vec<usize>>,
    render: Function,
    highlight: Function,
    span_scroll_left: Function,
}

fn as_js(value: impl Serialize) -> Result<JsValue, JsValue> {
    JSON::parse(
        &serde_json::to_string(&value).map_err(|error| JsValue::from_str(&error.to_string()))?,
    )
}

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

impl Report {
    fn spans<'a>(&'a self, indices: &'a [usize]) -> impl Iterator<Item = Span> + 'a {
        indices
            .iter()
            .filter_map(|&index| self.evidence.correspondences.get(index))
            .flat_map(|item| item.lean.iter().copied())
    }

    fn fragment_spans(&self, indices: &[usize]) -> Vec<Span> {
        let mut seen = HashSet::new();
        let mut spans: Vec<_> = self
            .spans(indices)
            .filter(|span| seen.insert(*span))
            .collect();
        spans.sort_by_key(|span| (span.line, span.start));
        spans
    }

    fn row(&self, line: usize) -> Option<&Element> {
        self.rows.get(line.checked_sub(1)?)
    }

    fn set_lines(
        &self,
        class: &str,
        previous: &RefCell<Vec<usize>>,
        lines: impl IntoIterator<Item = usize>,
    ) -> Result<(), JsValue> {
        let mut previous = previous.borrow_mut();
        for line in previous.drain(..) {
            if let Some(row) = self.row(line) {
                row.class_list().remove_1(class)?;
            }
        }
        for line in lines {
            if let Some(row) = self.row(line) {
                row.class_list().add_1(class)?;
                previous.push(line);
            }
        }
        Ok(())
    }

    fn highlight(&self, name: &str, spans: &[Span]) -> Result<(), JsValue> {
        self.highlight
            .call2(&JsValue::UNDEFINED, &name.into(), &as_js(spans)?)?;
        Ok(())
    }

    fn point(&self, spans: Option<Vec<Span>>) -> Result<(), JsValue> {
        let shown = spans.unwrap_or_else(|| self.selection.borrow().pinned.clone());
        self.set_lines(
            "is-hover",
            &self.hover_lines,
            shown.iter().map(|span| span.line),
        )?;
        self.highlight("explain-use", &shown)
    }

    fn draw(&self) -> Result<(), JsValue> {
        #[derive(Serialize)]
        struct View<'a> {
            pane: Pane,
            active: &'a [usize],
            step: Option<Step<'a>>,
        }
        let view = {
            let selection = self.selection.borrow();
            as_js(View {
                pane: selection.pane,
                active: &selection.active,
                step: selection.fragment.as_ref().map(Fragment::step),
            })?
        };
        self.render.call1(&JsValue::UNDEFINED, &view)?;
        self.split.set_attribute(
            "data-pane",
            match self.selection.borrow().pane {
                Pane::Lean => "lean",
                Pane::Prose => "prose",
            },
        )
    }

    fn media(&self, query: &str) -> bool {
        self.window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|media| media.matches())
    }

    fn reveal(self: &Rc<Self>, span: Option<Span>, index: Option<usize>) -> Result<(), JsValue> {
        if span.is_none() && index.is_none() {
            return Ok(());
        }
        let report = Rc::clone(self);
        let frame = Closure::once_into_js(move || {
            let (scroll, element, share, left) = if let Some(span) = span {
                let left = as_js(span)
                    .and_then(|span| report.span_scroll_left.call1(&JsValue::UNDEFINED, &span))
                    .ok()
                    .and_then(|value| value.as_f64());
                (&report.lean, report.row(span.line).cloned(), 3.0, left)
            } else {
                let element = index.and_then(|index| {
                    report
                        .prose
                        .query_selector(&format!(r#"[data-item="{index}"]"#))
                        .ok()
                        .flatten()
                });
                (&report.prose, element, 4.0, None)
            };
            let Some(element) = element else { return };
            let offset = element.get_bounding_client_rect().top()
                - scroll.get_bounding_client_rect().top()
                + f64::from(scroll.scroll_top());
            let options = ScrollToOptions::new();
            options.set_top((offset - f64::from(scroll.client_height()) / share).max(0.0));
            if let Some(left) = left {
                options.set_left(left);
            }
            options.set_behavior(if report.media("(prefers-reduced-motion: no-preference)") {
                ScrollBehavior::Smooth
            } else {
                ScrollBehavior::Auto
            });
            scroll.scroll_to_with_scroll_to_options(&options);
        });
        self.window.request_animation_frame(frame.unchecked_ref())?;
        Ok(())
    }

    fn choose(self: &Rc<Self>, indices: Vec<usize>) -> Result<(), JsValue> {
        let spans = self.fragment_spans(&indices);
        let first = indices.first().copied();
        {
            let mut selection = self.selection.borrow_mut();
            selection.active = indices;
            selection.pinned.clone_from(&spans);
            if self.media("(max-width: 900px)") {
                selection.pane = if spans.is_empty() {
                    Pane::Prose
                } else {
                    Pane::Lean
                };
            }
        }
        self.draw()?;
        self.point(None)?;
        self.set_lines(
            "is-active",
            &self.active_lines,
            spans.iter().map(|span| span.line),
        )?;
        self.reveal(spans.first().copied(), first)
    }

    fn choose_line(self: &Rc<Self>, line: usize) -> Result<(), JsValue> {
        let mut indices: Vec<_> = self
            .evidence
            .correspondences
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                item.lean
                    .iter()
                    .any(|span| span.line == line)
                    .then_some(index)
            })
            .collect();
        // A whole-file quote gives way to precise matches on the line.
        if indices.iter().any(|index| !self.whole.contains(index)) {
            indices.retain(|index| !self.whole.contains(index));
        }
        let first = indices.first().copied();
        {
            let mut selection = self.selection.borrow_mut();
            selection.fragment = None;
            selection.pinned = self.spans(&indices).collect();
            selection.active = indices;
            if first.is_some() && self.media("(max-width: 900px)") {
                selection.pane = Pane::Prose;
            }
        }
        self.draw()?;
        self.point(None)?;
        self.set_lines("is-active", &self.active_lines, [line])?;
        self.reveal(None, first)
    }

    fn click(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(target) = target(&event) else {
            return Ok(());
        };
        if self
            .window
            .get_selection()?
            .is_some_and(|selection| !selection.is_collapsed())
        {
            return Ok(());
        }
        if let Some(row) = target.closest(".lean-row")?
            && let Some(line) = row
                .get_attribute("data-line")
                .and_then(|line| line.parse().ok())
        {
            return self.choose_line(line);
        }
        let Some(action) = target.closest("[data-action]")? else {
            return Ok(());
        };
        match action.get_attribute("data-action").as_deref() {
            Some("correspondence") => {
                let mut fragment = Fragment::from_element(&action);
                let indices = {
                    let mut selection = self.selection.borrow_mut();
                    let indices = if let Some(last) = &selection.fragment
                        && fragment.key == last.key
                    {
                        fragment.level = last.level;
                        fragment.advance()
                    } else {
                        fragment.levels[0].clone()
                    };
                    selection.fragment = Some(fragment);
                    indices
                };
                self.choose(indices)?;
            }
            Some("wider") => {
                let next = self
                    .selection
                    .borrow_mut()
                    .fragment
                    .as_mut()
                    .map(Fragment::advance);
                if let Some(next) = next {
                    self.choose(next)?;
                }
            }
            Some("pane") => {
                self.selection.borrow_mut().pane =
                    if action.get_attribute("data-pane").as_deref() == Some("lean") {
                        Pane::Lean
                    } else {
                        Pane::Prose
                    };
                self.draw()?;
            }
            _ => {}
        }
        Ok(())
    }

    fn point_at(&self, event: &Event) -> Result<Option<Vec<Span>>, JsValue> {
        let Some(target) = target(event) else {
            return Ok(None);
        };
        let Some(element) = target.closest(FRAGMENT)? else {
            return Ok(None);
        };
        let fragment = Fragment::from_element(&element);
        let selection = self.selection.borrow();
        let step = selection
            .fragment
            .as_ref()
            .filter(|last| last.key == fragment.key)
            .unwrap_or(&fragment)
            .step();
        Ok(Some(self.fragment_spans(step.indices)))
    }

    fn paint(&self) -> Result<(), JsValue> {
        for target in &self.evidence.targets {
            for line in target.lines.start.max(1)..=target.lines.end.min(self.rows.len()) {
                if let Some(gutter) = self.rows[line - 1].children().item(1) {
                    gutter.set_class_name("lean-mark is-statement");
                }
            }
        }
        let matched: Vec<_> = self
            .evidence
            .correspondences
            .iter()
            .enumerate()
            .filter(|(index, _)| !self.whole.contains(index))
            .flat_map(|(_, item)| item.lean.iter().copied())
            .collect();
        for span in &matched {
            if let Some(row) = self.row(span.line) {
                row.class_list().add_1("is-quoted")?;
            }
        }
        self.highlight("formal-matched", &matched)
    }
}

fn listen(
    target: &EventTarget,
    event: &str,
    callback: impl Fn(Event) -> Result<(), JsValue> + 'static,
) -> Result<(), JsValue> {
    let handler = Closure::<dyn FnMut(Event)>::new(move |event| {
        if let Err(error) = callback(event) {
            wasm_bindgen::throw_val(error);
        }
    });
    target.add_event_listener_with_callback(event, handler.as_ref().unchecked_ref())?;
    handler.forget();
    Ok(())
}

#[wasm_bindgen]
pub fn mount_formalization_report(
    data: &str,
    whole: Vec<u32>,
    render: Function,
    highlight: Function,
    span_scroll_left: Function,
) -> Result<(), JsValue> {
    let evidence =
        serde_json::from_str(data).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let split = document
        .get_element_by_id("formal-split")
        .ok_or("Missing report split")?;
    let lean = document
        .get_element_by_id("formal-lean")
        .ok_or("Missing Lean pane")?;
    let prose = document
        .get_element_by_id("formal-prose")
        .ok_or("Missing prose pane")?;
    let elements = lean.query_selector_all(".lean-row")?;
    let rows = (0..elements.length())
        .filter_map(|index| elements.item(index)?.dyn_into().ok())
        .collect();
    let report = Rc::new(Report {
        window,
        split,
        lean,
        prose,
        rows,
        evidence,
        whole: whole.into_iter().map(|index| index as usize).collect(),
        selection: RefCell::default(),
        active_lines: RefCell::default(),
        hover_lines: RefCell::default(),
        render,
        highlight,
        span_scroll_left,
    });
    report.paint()?;
    report.draw()?;
    listen(document.as_ref(), "click", {
        let report = Rc::clone(&report);
        move |event| report.click(event)
    })?;
    for name in ["mouseover", "mouseleave", "focusin", "focusout"] {
        let report = Rc::clone(&report);
        listen(
            report.prose.clone().as_ref(),
            name,
            move |event| match name {
                "mouseover" => report.point(report.point_at(&event)?),
                "focusin" => {
                    if let Some(spans) = report.point_at(&event)? {
                        report.point(Some(spans))?;
                    }
                    Ok(())
                }
                _ => report.point(None),
            },
        )?;
    }
    // Formula fragments are focusable spans, so activate their synthetic button by keyboard.
    listen(report.prose.as_ref(), "keydown", |event| {
        let key = event.unchecked_ref::<KeyboardEvent>().key();
        if matches!(key.as_str(), "Enter" | " ")
            && let Some(target) =
                target(&event).and_then(|target| target.dyn_into::<HtmlElement>().ok())
            && target.matches(r#"[role="button"][data-action]"#)?
        {
            event.prevent_default();
            target.click();
        }
        Ok(())
    })
}
