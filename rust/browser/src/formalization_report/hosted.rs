use super::{
    Correspondence, Fragment, Pane, Selection, Span,
    source::{build_lean_rows, highlight_spans},
    target,
    view::View,
};
use crate::browser::Listener;
use js_sys::{JSON, Reflect};
use std::{cell::RefCell, collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, HtmlElement, KeyboardEvent, ScrollIntoViewOptions, ScrollLogicalPosition,
    Window,
};

#[derive(Default)]
struct Evidence {
    digest: String,
    report: JsValue,
    confirmed: bool,
    correspondences: Vec<Correspondence>,
    rows: Vec<Element>,
}

struct Reader {
    window: Window,
    review: Element,
    split: Element,
    prose: Element,
    evidence: RefCell<Evidence>,
    selection: RefCell<Selection>,
    code: Element,
    view: RefCell<View>,
}

fn get(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

impl Reader {
    fn spans(&self, indices: &[usize]) -> Vec<Span> {
        let evidence = self.evidence.borrow();
        let mut seen = HashSet::new();
        let mut spans: Vec<_> = indices
            .iter()
            .filter_map(|&index| evidence.correspondences.get(index))
            .flat_map(|item| item.lean.iter().copied())
            .filter(|span| seen.insert(*span))
            .collect();
        spans.sort_by_key(|span| (span.line, span.start));
        spans
    }

    fn row(&self, line: usize) -> Option<Element> {
        self.evidence
            .borrow()
            .rows
            .get(line.checked_sub(1)?)
            .cloned()
    }

    fn narrow(&self) -> bool {
        self.window
            .match_media("(max-width: 900px)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }

    fn draw(&self) -> Result<(), JsValue> {
        let evidence = self.evidence.borrow();
        let selection = self.selection.borrow();
        self.view
            .borrow_mut()
            .draw(&evidence.report, &selection, evidence.confirmed)?;
        self.split.set_attribute(
            "data-pane",
            match selection.pane {
                Pane::Lean => "lean",
                Pane::Prose => "prose",
            },
        )?;

        let spans = self.spans(&selection.active);
        let lines: HashSet<_> = spans.iter().map(|span| span.line).collect();
        for (index, row) in evidence.rows.iter().enumerate() {
            row.class_list()
                .toggle_with_force("is-active", lines.contains(&(index + 1)))?;
        }
        highlight_spans("explain-use", &evidence.rows, &spans)
    }

    fn click(&self, event: Event) -> Result<(), JsValue> {
        if self.evidence.borrow().report.is_undefined()
            || self
                .window
                .get_selection()?
                .is_some_and(|text| !text.is_collapsed())
        {
            return Ok(());
        }
        let Some(target) = target(&event) else {
            return Ok(());
        };
        let action = target.closest("[data-action]")?;
        let row = target
            .closest(".lean-row")?
            .and_then(|node| node.get_attribute("data-line")?.parse::<usize>().ok());
        let mut selection = self.selection.borrow_mut();
        match action
            .as_ref()
            .and_then(|node| node.get_attribute("data-action"))
            .as_deref()
        {
            Some("download-statement") => return self.view.borrow().download(),
            Some("pane") => {
                selection.pane = if action
                    .and_then(|node| node.get_attribute("data-pane"))
                    .as_deref()
                    == Some("lean")
                {
                    Pane::Lean
                } else {
                    Pane::Prose
                };
            }
            Some("correspondence") => {
                let mut fragment = Fragment::from_element(action.as_ref().expect("action element"));
                selection.active = if let Some(previous) = &selection.fragment
                    && fragment.key == previous.key
                {
                    fragment.level = previous.level;
                    fragment.advance()
                } else {
                    fragment.levels[0].clone()
                };
                if self.narrow() && !self.spans(&selection.active).is_empty() {
                    selection.pane = Pane::Lean;
                }
                selection.fragment = Some(fragment);
            }
            Some("wider") => {
                let Some(fragment) = selection.fragment.as_mut() else {
                    return Ok(());
                };
                selection.active = fragment.advance();
            }
            _ if row.is_some() => {
                selection.active = self
                    .evidence
                    .borrow()
                    .correspondences
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        item.lean
                            .iter()
                            .any(|span| Some(span.line) == row)
                            .then_some(index)
                    })
                    .collect();
                selection.fragment = None;
                if self.narrow() && !selection.active.is_empty() {
                    selection.pane = Pane::Prose;
                }
            }
            _ => return Ok(()),
        }
        let reveal = if row.is_some() {
            selection
                .active
                .first()
                .map(|index| {
                    self.prose
                        .query_selector(&format!(r#"[data-item="{index}"]"#))
                })
                .transpose()?
                .flatten()
        } else {
            self.spans(&selection.active)
                .first()
                .and_then(|span| self.row(span.line))
        };
        drop(selection);
        self.draw()?;
        if let Some(node) = reveal {
            // The view keeps correspondence items mounted when the selection changes.
            let options = ScrollIntoViewOptions::new();
            options.set_block(ScrollLogicalPosition::Nearest);
            node.scroll_into_view_with_scroll_into_view_options(&options);
        }
        Ok(())
    }
}

pub(crate) struct HostedReportNavigation {
    reader: Rc<Reader>,
    _listeners: [Listener; 2],
}

impl HostedReportNavigation {
    pub(crate) fn update(&self, item: &JsValue) -> Result<(), JsValue> {
        let report = get(item, "report");
        let digest = get(&report, "evidenceSha256")
            .as_string()
            .unwrap_or_default();
        let mut evidence = self.reader.evidence.borrow_mut();
        if evidence.digest != digest || evidence.report.is_undefined() != report.is_undefined() {
            let correspondences = if report.is_undefined() {
                Vec::new()
            } else {
                let raw = String::from(JSON::stringify(&get(&report, "correspondences"))?);
                serde_json::from_str(&raw).map_err(|e| JsValue::from_str(&e.to_string()))?
            };
            let statement = get(&report, "statement").as_string();
            evidence.rows = build_lean_rows(&self.reader.code, statement.as_deref())?;
            evidence.correspondences = correspondences;
            evidence.digest = digest;
            let mut selection = self.reader.selection.borrow_mut();
            selection.active.clear();
            selection.fragment = None;
        }
        evidence.report = report;
        evidence.confirmed =
            get(item, "status") == "confirmed" && get(item, "confirmation") != "automatic";
        drop(evidence);
        self.reader.draw()
    }
    pub(crate) fn mount(review: Element, english: bool) -> Result<Self, JsValue> {
        let element = |selector: &str| {
            review
                .query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let window = web_sys::window().ok_or("Missing browser window")?;
        let split = element("#formalize-split")?;
        let prose = element("#formalize-prose")?;
        let code = element("#formalize-code")?;
        let view = View::new(
            element("#formalize-report-toolbar")?,
            element("#formalize-chosen")?,
            prose.clone(),
            english,
        )?;
        let reader = Rc::new(Reader {
            window,
            review,
            split,
            prose,
            code,
            view: RefCell::new(view),
            evidence: RefCell::default(),
            selection: RefCell::default(),
        });
        let click = Listener::new(reader.review.clone().into(), "click", {
            let reader = Rc::clone(&reader);
            move |event| {
                if let Err(error) = reader.click(event) {
                    wasm_bindgen::throw_val(error);
                }
            }
        })?;
        let keyboard = Listener::new(reader.prose.clone().into(), "keydown", |event| {
            let key = event.unchecked_ref::<KeyboardEvent>().key();
            if matches!(key.as_str(), "Enter" | " ")
                && let Some(element) =
                    target(&event).and_then(|element| element.dyn_into::<HtmlElement>().ok())
                && element
                    .matches(r#"[role="button"][data-action]"#)
                    .unwrap_or(false)
            {
                event.prevent_default();
                element.click();
            }
        })?;
        Ok(Self {
            reader,
            _listeners: [click, keyboard],
        })
    }
}
