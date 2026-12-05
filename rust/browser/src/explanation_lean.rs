use js_sys::{Array, Function, Reflect};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement, Range};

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

#[derive(Deserialize, Serialize)]
struct Span {
    line: usize,
    start: u32,
    end: u32,
}

#[derive(Default, Deserialize)]
struct Document {
    sections: Vec<Section>,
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
    document: Document,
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
            document: Document::default(),
            marked: HashMap::new(),
        }
    }

    pub fn set_document(&mut self, document: &str) -> Result<(), JsValue> {
        self.document = if document.is_empty() {
            Document::default()
        } else {
            serde_json::from_str(document).map_err(|error| JsValue::from_str(&error.to_string()))?
        };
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
        self.highlight_text(&spans);
        Ok(())
    }

    pub fn linked_spans(&self, element: &Element, citation: bool) -> String {
        let spans = self.spans(element, citation);
        serde_json::to_string(spans).expect("spans have numeric offsets")
    }

    pub fn span_scroll_left(&self, scroll: &HtmlElement, line: u32, start: u32, end: u32) -> f64 {
        let span = Span {
            line: line as usize,
            start,
            end,
        };
        let (Some(range), Some(gutter)) = (
            self.span_range(&span),
            self.rows.first().and_then(|row| row.children().item(1)),
        ) else {
            return 0.0;
        };
        let bounds = range.get_bounding_client_rect();
        let pane = scroll.get_bounding_client_rect();
        let room = 16.0;
        let left = gutter.get_bounding_client_rect().right() + room;
        let right = pane.left() + f64::from(scroll.client_width()) - room;
        let x = f64::from(scroll.scroll_left());
        if bounds.left() >= left && bounds.right() <= right {
            return x;
        }
        let target = if bounds.left() < left || bounds.width() > right - left {
            left
        } else {
            right - bounds.width()
        };
        (x + bounds.left() - target).max(0.0)
    }
}

impl ExplanationLean {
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

    fn span_range(&self, span: &Span) -> Option<Range> {
        let row = self.rows.get(span.line.checked_sub(1)?)?;
        let text = row.children().item(2)?;
        let document = row.owner_document()?;
        let walker = document
            .create_tree_walker_with_what_to_show(&text, 4)
            .ok()?;
        let range = document.create_range().ok()?;
        let mut offset = 0;
        let mut started = false;
        while let Some(node) = walker.next_node().ok()? {
            let length = node.node_value()?.encode_utf16().count() as u32;
            let next = offset + length;
            if !started && span.start < next {
                range
                    .set_start(&node, span.start.checked_sub(offset)?)
                    .ok()?;
                started = true;
            }
            if started && span.end <= next {
                range.set_end(&node, span.end.checked_sub(offset)?).ok()?;
                return Some(range);
            }
            offset = next;
        }
        None
    }

    fn highlight_text(&self, spans: &[Span]) {
        let _ = (|| -> Option<()> {
            let global = js_sys::global();
            let constructor = property(&global, "Highlight")?
                .dyn_into::<Function>()
                .ok()?;
            let registry = property(&property(&global, "CSS")?, "highlights")?;
            let ranges = Array::new();
            for span in spans {
                if let Some(range) = self.span_range(span) {
                    ranges.push(&range);
                }
            }
            let name = JsValue::from_str("explain-use");
            if ranges.length() == 0 {
                let delete = property(&registry, "delete")?.dyn_into::<Function>().ok()?;
                delete.call1(&registry, &name).ok()?;
            } else {
                let highlight = Reflect::construct(&constructor, &ranges).ok()?;
                let set = property(&registry, "set")?.dyn_into::<Function>().ok()?;
                set.call2(&registry, &name, &highlight).ok()?;
            }
            Some(())
        })();
    }
}

fn property(object: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(object, &JsValue::from_str(name)).ok()
}
