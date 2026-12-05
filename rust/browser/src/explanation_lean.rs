use crate::formalization_report::Fragment;
use crate::formalization_report::source::{
    build_lean_rows, highlight_ranges, report_lean_rows, span_range, span_scroll_left,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::prelude::*;
use web_sys::Element;

mod scroll;

use scroll::Scroll;

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Lines {
    start: usize,
    end: usize,
}

impl Lines {
    fn contains(self, line: usize) -> bool {
        self.start <= line && line <= self.end
    }

    fn size(self) -> usize {
        self.end.saturating_add(1).saturating_sub(self.start)
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Hash)]
struct Span {
    line: usize,
    start: u32,
    end: u32,
}

#[derive(Default, Deserialize)]
struct Document {
    sections: Vec<Section>,
    problem: Option<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    correspondences: Vec<Link>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section {
    lines: Lines,
    signature: Lines,
    steps: Vec<Step>,
    #[serde(default)]
    unexplained: Vec<usize>,
    #[serde(default)]
    statement_links: Vec<Link>,
}

#[derive(Deserialize)]
struct Step {
    lines: Vec<Lines>,
    #[serde(default)]
    uses: Vec<Citation>,
    #[serde(default)]
    links: Vec<Link>,
}

#[derive(Deserialize)]
struct Citation {
    #[serde(default)]
    spans: Vec<Span>,
}

#[derive(Deserialize)]
struct Link {
    #[serde(default)]
    lean: Vec<Span>,
}

#[derive(Clone, Copy, PartialEq)]
enum Gutter {
    Step(usize),
    Statement,
    Unexplained,
}

#[derive(Serialize)]
struct StepRef {
    section: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    step: Option<usize>,
}

#[derive(Serialize)]
struct LineHit {
    #[serde(flatten)]
    reference: StepRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    statement: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gap: Option<usize>,
}

#[derive(Serialize)]
struct ProsePosition {
    #[serde(rename = "ref")]
    reference: StepRef,
    fraction: f64,
}

impl Document {
    fn section_at(&self, line: usize) -> Option<(usize, &Section)> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.lines.contains(line))
    }

    fn step_at_line(&self, line: usize) -> Option<LineHit> {
        let (section, declaration) = self.section_at(line)?;
        let mark = declaration.gutter(line);
        Some(LineHit {
            reference: StepRef {
                section,
                step: match mark {
                    Some(Gutter::Step(step)) => Some(step),
                    _ => None,
                },
            },
            statement: (mark == Some(Gutter::Statement)).then_some(true),
            gap: (mark == Some(Gutter::Unexplained)).then_some(line),
        })
    }

    fn prose_at(&self, exact: f64) -> Option<ProsePosition> {
        let line = exact.floor();
        let Some((section, declaration)) = (line >= 0.0)
            .then(|| self.section_at(line as usize))
            .flatten()
        else {
            let next = self
                .sections
                .iter()
                .position(|declaration| declaration.lines.start as f64 > line);
            return Some(ProsePosition {
                reference: StepRef {
                    section: next.or_else(|| self.sections.len().checked_sub(1))?,
                    step: None,
                },
                fraction: if next.is_some() { 0.0 } else { 1.0 },
            });
        };
        let line = line as usize;
        let step = declaration.tightest_step(line);
        if step.is_none() && !declaration.signature.contains(line) {
            // On an unquoted proof line, keep the most recent step in view at its end.
            let before = declaration
                .steps
                .iter()
                .enumerate()
                .flat_map(|(step, item)| item.lines.iter().map(move |range| (step, range.end)))
                .filter(|(_, end)| *end > 0 && *end < line)
                .max_by_key(|(_, end)| *end);
            if let Some((step, _)) = before {
                return Some(ProsePosition {
                    reference: StepRef {
                        section,
                        step: Some(step),
                    },
                    fraction: 1.0,
                });
            }
        }
        let span = declaration.anchor_span(step);
        let fraction = ((exact - span.start as f64) / span.size() as f64).clamp(0.0, 1.0);
        Some(ProsePosition {
            reference: StepRef { section, step },
            fraction,
        })
    }
}

impl Section {
    fn tightest_step(&self, line: usize) -> Option<usize> {
        self.steps
            .iter()
            .enumerate()
            .filter(|(_, step)| step.lines.iter().any(|range| range.contains(line)))
            .min_by_key(|(_, step)| step.lines.iter().map(|range| range.size()).sum::<usize>())
            .map(|(index, _)| index)
    }

    fn gutter(&self, line: usize) -> Option<Gutter> {
        if let Some(step) = self.tightest_step(line) {
            Some(Gutter::Step(step))
        } else if self.unexplained.contains(&line) {
            Some(Gutter::Unexplained)
        } else if self.signature.contains(line) {
            Some(Gutter::Statement)
        } else {
            None
        }
    }

    fn ref_lines(&self, step: Option<usize>, statement: bool) -> &[Lines] {
        if statement {
            return std::slice::from_ref(&self.signature);
        }
        self.quoted_lines(step)
            .unwrap_or_else(|| std::slice::from_ref(&self.lines))
    }

    fn quoted_lines(&self, step: Option<usize>) -> Option<&[Lines]> {
        step.and_then(|step| self.steps.get(step))
            .map(|step| step.lines.as_slice())
            .filter(|lines| !lines.is_empty())
    }

    fn anchor_span(&self, step: Option<usize>) -> Lines {
        if step.is_some() {
            return match self.quoted_lines(step) {
                Some([first, .., last]) => Lines {
                    start: first.start,
                    end: last.end,
                },
                Some([line]) => *line,
                _ => self.lines,
            };
        }
        let mut span = self.signature;
        if let Some(first) = self
            .steps
            .iter()
            .flat_map(|step| &step.lines)
            .map(|range| range.start)
            .min()
        {
            span.end = span.start.max(span.end.min(first.saturating_sub(1)));
        }
        span
    }
}

#[wasm_bindgen]
pub struct ExplanationLean {
    rows: Vec<Element>,
    document: Rc<Document>,
    scroll: Option<Scroll>,
    fragment: Option<Fragment>,
    marked: HashMap<&'static str, Vec<usize>>,
}

#[wasm_bindgen]
impl ExplanationLean {
    #[wasm_bindgen(constructor)]
    pub fn new(host: &Element) -> Self {
        let children = host.children();
        Self {
            rows: (0..children.length())
                .filter_map(|index| children.item(index))
                .collect(),
            document: Rc::default(),
            scroll: None,
            fragment: None,
            marked: HashMap::new(),
        }
    }

    pub fn mount(host: &Element, proof: &str, offline: bool) -> Result<Self, JsValue> {
        let rows = if offline {
            report_lean_rows(host, proof)?
        } else {
            build_lean_rows(host, Some(proof))?
        };
        let document = Rc::new(Document::default());
        let scroll = Scroll::mount(host, rows.first().cloned(), document.clone())?;
        Ok(Self {
            rows,
            document,
            scroll: Some(scroll),
            fragment: None,
            marked: HashMap::new(),
        })
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn refresh_contents(&self) -> Result<(), JsValue> {
        if let Some(scroll) = &self.scroll {
            scroll.refresh_contents()?;
        }
        Ok(())
    }

    pub fn section_at_reading_position(&self) -> Option<u32> {
        self.scroll.as_ref()?.section_at_reading_position()
    }

    pub fn contents_visible(&self) -> bool {
        self.scroll.as_ref().is_some_and(Scroll::contents_visible)
    }

    pub fn queue_contents_position(&self) {
        if let Some(scroll) = &self.scroll {
            scroll.queue_contents_position();
        }
    }

    pub fn reveal_contents_item(&self, list: &Element, item: &Element) {
        scroll::reveal_contents_item(list, item);
    }

    pub fn set_scroll_sync(&self, enabled: bool) {
        if let Some(scroll) = &self.scroll {
            scroll.set_sync(enabled);
        }
    }

    pub fn reset_scroll_driver(&self) {
        if let Some(scroll) = &self.scroll {
            scroll.reset_driver();
        }
    }

    pub fn hold_scroll_sync(&self) {
        if let Some(scroll) = &self.scroll {
            scroll.hold();
        }
    }

    pub fn align_lean(&self) {
        if let Some(scroll) = &self.scroll {
            scroll.align_lean();
        }
    }

    pub fn reveal_line(
        &self,
        line: usize,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Result<(), JsValue> {
        if let Some(scroll) = &self.scroll
            && let Some(row) = line.checked_sub(1).and_then(|index| self.rows.get(index))
        {
            let left = start.zip(end).map_or(0.0, |(start, end)| {
                span_scroll_left(scroll.lean(), &self.rows, line, start, end)
            });
            scroll.reveal(row, left);
        }
        Ok(())
    }

    pub fn set_document(&mut self, document: &str) -> Result<(), JsValue> {
        self.document = Rc::new(if document.is_empty() {
            Document::default()
        } else {
            serde_json::from_str(document).map_err(|error| JsValue::from_str(&error.to_string()))?
        });
        if let Some(scroll) = &self.scroll {
            scroll.set_document(self.document.clone());
        }
        self.paint_gutter();
        let quoted: Vec<_> = self
            .document
            .sections
            .iter()
            .flat_map(|item| &item.steps)
            .flat_map(|step| step.lines.iter().copied())
            .collect();
        self.mark("is-quoted", &quoted);
        Ok(())
    }

    pub fn step_at_line(&self, line: usize) -> Option<String> {
        let hit = self.document.step_at_line(line)?;
        Some(serde_json::to_string(&hit).expect("Lean line references have numeric positions"))
    }

    pub fn ref_start(&self, section: usize, step: Option<usize>, statement: bool) -> Option<usize> {
        Some(
            self.document
                .sections
                .get(section)?
                .ref_lines(step, statement)
                .first()?
                .start,
        )
    }

    pub fn anchor_span(&self, section: usize, step: Option<usize>) -> Option<String> {
        let span = self.document.sections.get(section)?.anchor_span(step);
        Some(serde_json::to_string(&span).expect("Lean line spans have numeric positions"))
    }

    pub fn prose_at(&self, exact: f64) -> Option<String> {
        let position = self.document.prose_at(exact)?;
        Some(serde_json::to_string(&position).expect("prose anchors have numeric positions"))
    }

    pub fn select(
        &mut self,
        section: Option<u32>,
        step: Option<u32>,
        statement: bool,
        gap: Option<u32>,
    ) {
        let declaration = section.and_then(|index| self.document.sections.get(index as usize));
        let section_lines =
            declaration.map_or_else(Vec::new, |declaration| vec![declaration.lines]);
        let active = declaration.map_or_else(Vec::new, |declaration| {
            if let Some(gap) = gap {
                return vec![Lines {
                    start: gap as usize,
                    end: gap as usize,
                }];
            }
            declaration
                .ref_lines(step.map(|step| step as usize), statement)
                .to_vec()
        });
        self.mark("is-section", &section_lines);
        self.mark("is-active", &active);
    }

    pub fn hover(&mut self, section: Option<u32>, step: Option<u32>, statement: bool) {
        let lines = section
            .and_then(|index| self.document.sections.get(index as usize))
            .map_or_else(Vec::new, |declaration| {
                declaration
                    .ref_lines(step.map(|step| step as usize), statement)
                    .to_vec()
            });
        self.mark("is-hover", &lines);
    }

    pub fn select_fragment(&mut self, element: &Element) -> Vec<u32> {
        let mut fragment = Fragment::from_element(element);
        let indices = fragment.choose(self.fragment.as_ref());
        self.fragment = Some(fragment);
        indices.into_iter().map(|index| index as u32).collect()
    }

    pub fn wider_fragment(&mut self) -> Option<Vec<u32>> {
        Some(
            self.fragment
                .as_mut()?
                .advance()
                .into_iter()
                .map(|index| index as u32)
                .collect(),
        )
    }

    pub fn fragment_step(&self) -> Option<String> {
        serde_json::to_string(&self.fragment.as_ref()?.step()).ok()
    }

    pub fn reset_fragment(&mut self) {
        self.fragment = None;
    }

    pub fn original_spans(&self, indices: Vec<u32>) -> String {
        self.correspondence_spans(indices.into_iter().map(|index| index as usize))
    }

    pub fn fragment_spans(&self, element: &Element) -> String {
        let fragment = Fragment::from_element(element);
        self.correspondence_spans(fragment.shown(self.fragment.as_ref()).iter().copied())
    }

    pub fn highlight(&mut self, spans: &str) -> Result<(), JsValue> {
        let spans: Vec<Span> =
            serde_json::from_str(spans).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let lines: Vec<_> = spans
            .iter()
            .map(|span| Lines {
                start: span.line,
                end: span.line,
            })
            .collect();
        self.mark("is-use", &lines);
        let _ = highlight_ranges(
            "explain-use",
            spans
                .iter()
                .filter_map(|span| span_range(&self.rows, span.line, span.start, span.end)),
        );
        Ok(())
    }

    pub fn linked_spans(&self, element: &Element, citation: bool) -> String {
        let spans = self.spans(element, citation);
        serde_json::to_string(spans).expect("spans have numeric offsets")
    }
}

impl ExplanationLean {
    fn correspondence_spans(&self, indices: impl Iterator<Item = usize>) -> String {
        let Some(problem) = &self.document.problem else {
            return String::from("[]");
        };
        let mut seen = HashSet::new();
        let mut spans: Vec<_> = indices
            .filter_map(|index| problem.correspondences.get(index))
            .flat_map(|pair| pair.lean.iter().copied())
            .filter(|span| seen.insert(*span))
            .collect();
        spans.sort_by_key(|span| (span.line, span.start));
        serde_json::to_string(&spans).expect("spans have numeric offsets")
    }

    fn paint_gutter(&self) {
        let mut marks = vec![None; self.rows.len()];
        for section in &self.document.sections {
            let mut previous = if section.lines.start == 0 {
                section.gutter(0)
            } else {
                None
            };
            for line in section.lines.start.max(1)..=section.lines.end.min(self.rows.len()) {
                let mark = section.gutter(line);
                if let Some(kind) = mark {
                    marks[line - 1] = Some((kind, mark != previous));
                }
                previous = mark;
            }
        }
        for (row, mark) in self.rows.iter().zip(marks) {
            let Some(gutter) = row.children().item(1) else {
                continue;
            };
            let (kind, first) = match mark {
                Some((Gutter::Step(_), first)) => (" is-step", first),
                Some((Gutter::Statement, first)) => (" is-statement", first),
                Some((Gutter::Unexplained, first)) => (" is-unexplained", first),
                None => ("", false),
            };
            let first_class = if first { " is-first" } else { "" };
            gutter.set_class_name(&format!("lean-mark{kind}{first_class}"));
            match mark {
                Some((Gutter::Step(step), true)) => {
                    gutter.set_text_content(Some(&(step + 1).to_string()))
                }
                _ => gutter.set_text_content(Some("")),
            }
        }
    }

    fn mark(&mut self, class: &'static str, lines: &[Lines]) {
        let next: Vec<_> = lines
            .iter()
            .flat_map(|line| line.start.max(1)..=line.end.min(self.rows.len()))
            .map(|line| line - 1)
            .collect();
        if self.marked.get(class) == Some(&next) {
            return;
        }
        if let Some(previous) = self.marked.remove(class) {
            for index in previous {
                let _ = self.rows[index].class_list().remove_1(class);
            }
        }
        for &index in &next {
            let _ = self.rows[index].class_list().add_1(class);
        }
        self.marked.insert(class, next);
    }

    fn spans(&self, element: &Element, citation: bool) -> &[Span] {
        let index = |key| element.get_attribute(key)?.parse::<usize>().ok();
        let Some(section) =
            index("data-section").and_then(|section| self.document.sections.get(section))
        else {
            return &[];
        };
        let step = || index("data-step").and_then(|step| section.steps.get(step));
        if citation {
            return step()
                .and_then(|step| index("data-use").and_then(|i| step.uses.get(i)))
                .map_or(&[], |citation| citation.spans.as_slice());
        }
        let links = if element.has_attribute("data-statement") {
            Some(&section.statement_links)
        } else {
            step().map(|step| &step.links)
        };
        links
            .and_then(|links| index("data-link").and_then(|i| links.get(i)))
            .map_or(&[], |link| link.lean.as_slice())
    }
}
