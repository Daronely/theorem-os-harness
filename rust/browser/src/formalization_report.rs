//! Source and correspondence navigation for the self-contained formalization report.
use crate::{
    formalization_quotes::whole_quotes,
    workbench_messages::{english, translate},
    workbench_presentation::{Locale, localize_document},
};
use js_sys::JSON;
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, EventTarget, HtmlElement, KeyboardEvent, ScrollBehavior, ScrollToOptions,
    UrlSearchParams, Window,
};

#[cfg(feature = "workbench")]
pub(crate) mod hosted;
pub(crate) mod source;
mod view;

#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq)]
struct Span {
    line: usize,
    start: usize,
    end: usize,
}

#[derive(Deserialize)]
struct Correspondence {
    lean: Vec<Span>,
    #[serde(rename = "leanText")]
    lean_text: Option<String>,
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
    #[serde(rename = "problemId")]
    problem_id: String,
    statement: String,
}

const FRAGMENT: &str = r#"[data-action="correspondence"]"#;

pub(crate) struct Fragment {
    key: (Option<String>, Option<String>),
    levels: Vec<Vec<usize>>,
    level: usize,
}

#[derive(Serialize)]
pub(crate) struct Step<'a> {
    pub(crate) indices: &'a [usize],
    level: usize,
    levels: usize,
}

impl Fragment {
    pub(crate) fn from_element(element: &Element) -> Self {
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

    pub(crate) fn choose(&mut self, previous: Option<&Self>) -> Vec<usize> {
        if let Some(previous) = previous.filter(|last| self.key == last.key) {
            self.level = previous.level;
            self.advance()
        } else {
            self.levels[0].clone()
        }
    }

    pub(crate) fn shown<'a>(&'a self, previous: Option<&'a Self>) -> &'a [usize] {
        previous
            .filter(|last| self.key == last.key)
            .unwrap_or(self)
            .step()
            .indices
    }

    pub(crate) fn step(&self) -> Step<'_> {
        Step {
            indices: &self.levels[self.level],
            level: self.level,
            levels: self.levels.len(),
        }
    }

    pub(crate) fn advance(&mut self) -> Vec<usize> {
        self.level = (self.level + 1) % self.levels.len();
        self.levels[self.level].clone()
    }
}

#[derive(Clone, Copy, Default)]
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
    view: RefCell<view::View>,
    data: JsValue,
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
        source::highlight_spans(name, &self.rows, spans)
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
        self.view
            .borrow_mut()
            .draw(&self.data, &self.selection.borrow(), false)?;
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
                let left = Some(source::span_scroll_left(
                    &report.lean,
                    &report.rows,
                    span.line,
                    span.start as u32,
                    span.end as u32,
                ));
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
                    let indices = fragment.choose(selection.fragment.as_ref());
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
            Some("download-statement") => self.view.borrow().download()?,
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
        Ok(Some(self.fragment_spans(
            fragment.shown(selection.fragment.as_ref()),
        )))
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
pub fn mount_formalization_report() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let element = |id: &str| {
        document
            .get_element_by_id(id)
            .ok_or_else(|| JsValue::from_str(&format!("Missing {id}")))
    };
    let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &params);
    let in_english = locale == Locale::English;
    document
        .document_element()
        .ok_or("Missing document root")?
        .set_attribute("lang", locale.html_lang())?;
    if in_english {
        localize_document(&document, english)?;
    }
    let button = element("locale-switch")?.dyn_into::<HtmlElement>()?;
    locale.prepare_switch(&button)?;
    listen(button.as_ref(), "click", {
        let window = window.clone();
        move |_| locale.switch(&window)
    })?;
    element("formal-loading")?.set_attribute("hidden", "")?;
    let Some(raw) = document
        .get_element_by_id("report-data")
        .and_then(|payload| payload.text_content())
        .filter(|data| !data.is_empty())
    else {
        element("formal-missing")?.remove_attribute("hidden")?;
        return Ok(());
    };
    let evidence: Evidence =
        serde_json::from_str(&raw).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let data = JSON::parse(&raw)?;
    let lean = element("formal-lean")?;
    let prose = element("formal-prose")?;
    let rows = source::report_lean_rows(&element("formal-lean-code")?, &evidence.statement)?;
    let count = translate(in_english, "{0} 行", &[&rows.len().to_string()]);
    element("formal-lean-count")?.set_text_content(Some(&count));
    element("formal-problem-id")?.set_text_content(Some(&evidence.problem_id));
    document.set_title(&format!(
        "{} · {} · TheoremOS",
        evidence.problem_id,
        translate(in_english, "形式化对照", &[])
    ));
    let quotes: Vec<_> = evidence
        .correspondences
        .iter()
        .map(|item| {
            (!item.lean.is_empty())
                .then_some(item.lean_text.as_deref())
                .flatten()
        })
        .collect();
    let quotes = serde_json::to_string(&quotes).map_err(|error| error.to_string())?;
    let whole = whole_quotes(&evidence.statement, &quotes)?;
    let view = view::View::new(
        element("formal-toolbar")?,
        element("formal-chosen")?,
        prose.clone(),
        in_english,
    )?;
    let report = Rc::new(Report {
        window,
        split: element("formal-split")?,
        lean,
        prose,
        rows,
        evidence,
        whole: whole.into_iter().map(|index| index as usize).collect(),
        selection: RefCell::default(),
        active_lines: RefCell::default(),
        hover_lines: RefCell::default(),
        view: RefCell::new(view),
        data,
    });
    element("formal-content")?.remove_attribute("hidden")?;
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
