use super::{Frame, Layout, after_typeset, closest, elements, focus, required, style_number};
use crate::browser::Listener;
use js_sys::Promise;
use std::{cell::Cell, collections::HashMap, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, HtmlButtonElement, HtmlDetailsElement, HtmlElement, KeyboardEvent, MediaQueryList,
    Window,
};

pub(super) struct Mount {
    state: Rc<State>,
    _layout: Layout,
}

struct Step {
    button: HtmlButtonElement,
    id: String,
}

struct Edge {
    node: Element,
    from: usize,
    to: usize,
}

struct State {
    window: Window,
    root: HtmlElement,
    panel: HtmlDetailsElement,
    summary: HtmlElement,
    map: HtmlElement,
    nodes: HtmlElement,
    svg: Element,
    reader: HtmlElement,
    steps: Vec<Step>,
    sections: Vec<HtmlElement>,
    edges: Vec<Edge>,
    previous: HtmlButtonElement,
    next: HtmlButtonElement,
    narrow: MediaQueryList,
    selected: Cell<Option<usize>>,
}

impl State {
    fn size(&self) {
        self.panel.set_open(!self.narrow.matches());
        self.sync_expanded();
    }

    fn sync_expanded(&self) {
        let _ = self.summary.set_attribute(
            "aria-expanded",
            if self.panel.open() { "true" } else { "false" },
        );
    }

    fn reveal_selection(&self) {
        let Some(button) = self
            .selected
            .get()
            .and_then(|index| self.steps.get(index))
            .map(|step| &step.button)
        else {
            return;
        };
        if !self.panel.open() {
            return;
        }
        let map = self.map.get_bounding_client_rect();
        let node = button.get_bounding_client_rect();
        if node.top() < map.top() || node.bottom() > map.bottom() {
            let center = (f64::from(self.map.client_height()) - node.height()) / 2.0;
            let scroll = f64::from(self.map.scroll_top()) + node.top() - map.top() - center;
            self.map.set_scroll_top(scroll.round() as i32);
        }
    }

    fn draw(&self) {
        let width = self.map.client_width();
        if !self.panel.open() || width == 0 {
            return;
        }
        let bounds = self.map.get_bounding_client_rect();
        let legend = required::<HtmlElement>(&self.map, ".proof-route-legend").ok();
        let height =
            self.nodes.offset_height() + legend.map_or(0, |node| node.offset_height()) + 20;
        let _ = self
            .svg
            .set_attribute("viewBox", &format!("0 0 {width} {height}"));
        let _ = self.svg.set_attribute("width", &width.to_string());
        let _ = self.svg.set_attribute("height", &height.to_string());
        let scroll = f64::from(self.map.scroll_top());
        for (index, edge) in self.edges.iter().enumerate() {
            let from = self.steps[edge.from].button.get_bounding_client_rect();
            let to = self.steps[edge.to].button.get_bounding_client_rect();
            let x = from.left() - bounds.left() - 3.0;
            let y1 = from.top() - bounds.top() + from.height() / 2.0 + scroll;
            let y2 = to.top() - bounds.top() + to.height() / 2.0 + scroll;
            let lane = (x - 16.0 - (index % 8) as f64 * 4.0).max(3.0);
            let _ = edge
                .node
                .set_attribute("d", &format!("M{x} {y1} C{lane} {y1},{lane} {y2},{x} {y2}"));
        }
    }

    fn select(&self, index: usize) {
        let Some(step) = self.steps.get(index) else {
            return;
        };
        if self.selected.replace(Some(index)) == Some(index) {
            return;
        }
        let _ = self.root.set_attribute("data-proof-active", &step.id);
        for (i, node) in self.steps.iter().enumerate() {
            let relation = if i == index {
                let _ = node.button.set_attribute("aria-current", "step");
                "current"
            } else {
                let _ = node.button.remove_attribute("aria-current");
                if self
                    .edges
                    .iter()
                    .any(|edge| edge.from == i && edge.to == index)
                {
                    "input"
                } else if self
                    .edges
                    .iter()
                    .any(|edge| edge.to == i && edge.from == index)
                {
                    "output"
                } else {
                    "other"
                }
            };
            let _ = node.button.set_attribute("data-proof-relation", relation);
        }
        for edge in &self.edges {
            let relation = if edge.to == index {
                "input"
            } else if edge.from == index {
                "output"
            } else {
                "other"
            };
            let _ = edge.node.set_attribute("data-proof-relation", relation);
        }
        for section in &self.sections {
            let active =
                section.get_attribute("data-proof-derivation").as_deref() == Some(&step.id);
            let _ = section.class_list().toggle_with_force("is-reading", active);
        }
        for stage in
            elements::<Element>(&self.root, "[data-proof-overview-steps]").unwrap_or_default()
        {
            let active = stage
                .get_attribute("data-proof-overview-steps")
                .is_some_and(|steps| steps.split(' ').any(|id| id == step.id));
            if active {
                let _ = stage.set_attribute("aria-current", "step");
            } else {
                let _ = stage.remove_attribute("aria-current");
            }
        }
        let count = step
            .button
            .get_attribute("data-proof-route-number")
            .unwrap_or_default();
        let count = format!("{count} / {:02}", self.steps.len());
        let title = step
            .button
            .get_attribute("data-proof-route-title")
            .unwrap_or_default();
        for (selector, text) in [
            ("[data-proof-reading-count]", &count),
            ("[data-proof-reading-title]", &title),
        ] {
            for node in elements::<Element>(&self.root, selector).unwrap_or_default() {
                node.set_text_content(Some(text));
            }
        }
        self.previous.set_disabled(index == 0);
        self.set_destination(&self.previous, index.checked_sub(1), "");
        self.set_destination(&self.next, Some(index + 1), "global-review");
        let label = if index + 1 == self.steps.len() {
            "data-acceptance-label"
        } else {
            "data-next-label"
        };
        if let Some(label) = self.next.get_attribute(label) {
            let _ = self.next.set_attribute("aria-label", &label);
        }
        self.reveal_selection();
    }

    fn set_destination(&self, button: &HtmlButtonElement, index: Option<usize>, fallback: &str) {
        let next = index
            .and_then(|index| self.steps.get(index))
            .and_then(|step| step.button.get_attribute("data-global-scroll"));
        let _ = button.set_attribute("data-global-scroll", next.as_deref().unwrap_or(fallback));
    }

    fn update(&self) {
        if !self.root.is_connected() {
            return;
        }
        let stages = self
            .root
            .closest(".global-workflow")
            .ok()
            .flatten()
            .and_then(|root| required::<HtmlElement>(&root, ".global-workflow-stages").ok());
        let top = stages.map_or(12.0, |stages| {
            style_number(&self.window, &stages, "top")
                + stages.get_bounding_client_rect().height()
                + 1.0
        });
        let reader = if self.narrow.matches() {
            &self.summary
        } else {
            &self.reader
        };
        let clearance = top + reader.get_bounding_client_rect().height() + 20.0;
        let style = self.root.style();
        let _ = style.set_property("--proof-reader-top", &format!("{top}px"));
        let _ = style.set_property("--proof-heading-clearance", &format!("{clearance}px"));
        if let Some(first) = self.sections.first() {
            let threshold = style_number(&self.window, first, "scroll-margin-top") + 6.0;
            let selected = self
                .sections
                .iter()
                .take_while(|section| section.get_bounding_client_rect().top() <= threshold)
                .count()
                .saturating_sub(1);
            self.select(selected);
        }
        self.draw();
    }

    fn keydown(&self, event: &web_sys::Event) {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        let name = key.key();
        if name == "Escape" && self.narrow.matches() && self.panel.open() {
            event.prevent_default();
            self.panel.set_open(false);
            focus(&self.summary);
            return;
        }
        let Some(button) = closest::<HtmlButtonElement>(event, "[data-proof-route-step]") else {
            return;
        };
        let Some(index) = self.steps.iter().position(|step| step.button == button) else {
            return;
        };
        let last = self.steps.len() - 1;
        let next = match name.as_str() {
            "Home" => 0,
            "End" => last,
            "ArrowUp" => index.saturating_sub(1),
            "ArrowDown" => (index + 1).min(last),
            _ => return,
        };
        event.prevent_default();
        let _ = self.steps[next].button.focus();
    }
}

impl Mount {
    pub(super) fn new(window: Window, root: HtmlElement, ready: Promise) -> Result<Self, JsValue> {
        let panel = required::<HtmlDetailsElement>(&root, ".proof-route-panel")?;
        let summary = required(&panel, "summary")?;
        let map = required::<HtmlElement>(&panel, ".proof-route-map")?;
        let nodes = required::<HtmlElement>(&panel, ".proof-route-nodes")?;
        let svg = required(&map, ".proof-route-edges")?;
        let reader = required(&root, ".proof-reading-bar")?;
        let steps: Vec<_> = elements::<HtmlButtonElement>(&panel, "[data-proof-route-step]")?
            .into_iter()
            .filter_map(|button| {
                Some(Step {
                    id: button.get_attribute("data-proof-route-step")?,
                    button,
                })
            })
            .collect();
        let indexes: HashMap<_, _> = steps
            .iter()
            .enumerate()
            .map(|(i, step)| (step.id.as_str(), i))
            .collect();
        let edges = elements::<Element>(&map, "[data-proof-edge]")?
            .into_iter()
            .filter_map(|node| {
                let from = *indexes.get(node.get_attribute("data-from")?.as_str())?;
                let to = *indexes.get(node.get_attribute("data-to")?.as_str())?;
                Some(Edge { node, from, to })
            })
            .collect();
        let sections = elements(&root, "[data-proof-derivation]")?;
        let previous = required(&root, r#"[data-proof-reader="previous"]"#)?;
        let next = required(&root, r#"[data-proof-reader="next"]"#)?;
        let narrow = window
            .match_media("(max-width: 1100px)")?
            .ok_or("Missing proof reader media query")?;
        let document = window.document().ok_or("Missing archive document")?;
        let state = Rc::new(State {
            window,
            root,
            panel,
            summary,
            map,
            nodes,
            svg,
            reader,
            steps,
            sections,
            edges,
            previous,
            next,
            narrow,
            selected: Cell::new(None),
        });
        let update = state.clone();
        let frame = Frame::new(state.window.clone(), move || update.update());
        let listeners = vec![
            Listener::new(state.root.clone().into(), "click", {
                let state = state.clone();
                let frame = frame.clone();
                move |event| {
                    if closest::<Element>(&event, "[data-global-scroll]")
                        .and_then(|node| node.get_attribute("data-global-scroll"))
                        .is_some_and(|id| id.starts_with("proof-derivation-"))
                    {
                        frame.schedule();
                        if state.narrow.matches() {
                            state.panel.set_open(false);
                        }
                    }
                }
            })?,
            Listener::new(state.panel.clone().into(), "toggle", {
                let state = state.clone();
                let frame = frame.clone();
                move |_| {
                    state.sync_expanded();
                    state.reveal_selection();
                    frame.schedule();
                }
            })?,
            Listener::new(state.panel.clone().into(), "keydown", {
                let state = state.clone();
                move |event| state.keydown(&event)
            })?,
            Listener::new(state.narrow.clone().into(), "change", {
                let state = state.clone();
                let frame = frame.clone();
                move |_| {
                    state.size();
                    frame.schedule();
                }
            })?,
        ];
        let watched = std::iter::once(state.nodes.clone())
            .chain(state.sections.iter().cloned())
            .map(Element::from);
        let layout = Layout::new(&state.window, &frame, watched, listeners)?;
        state.select(0);
        state.size();
        state.update();
        let pending = Rc::downgrade(&frame);
        after_typeset(&document, ready, move || {
            if let Some(frame) = pending.upgrade() {
                frame.schedule();
            }
        });
        Ok(Self {
            state,
            _layout: layout,
        })
    }

    pub(super) fn root(&self) -> &Element {
        self.state.root.as_ref()
    }
}
