mod document;
mod problem;
mod section;
mod status;

use crate::{
    archive_chrome::lucide_icon,
    browser_prose::Prose,
    rich_prose::{Range, linked, segments},
    workbench_messages::translate,
};
use js_sys::{Function, JSON, Object, Reflect};
use serde_json::Value;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use web_sys::{Document, Element};

pub(crate) struct ExplanationView {
    context: Context,
    host: Element,
    chosen: Element,
    status: status::Status,
    document: Option<(JsValue, document::ReadingDocument)>,
    routes: document::RouteCallbacks,
}

fn value(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn index(value: &JsValue) -> Option<usize> {
    value.as_f64().map(|n| n as usize)
}

fn indices(value: &JsValue) -> Vec<usize> {
    js_sys::try_iter(value)
        .ok()
        .flatten()
        .into_iter()
        .flatten()
        .filter_map(|item| index(&item.ok()?))
        .collect()
}

fn encode(value: &JsValue) -> Result<Value, JsValue> {
    let text = JSON::stringify(value)?.as_string().unwrap_or_default();
    serde_json::from_str(&text).map_err(|error| JsValue::from_str(&error.to_string()))
}

fn count(value: &Value) -> usize {
    value.as_u64().unwrap_or_default() as usize
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn title(declaration: &Value) -> &str {
    declaration["title"]
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| string(&declaration["name"]))
}

fn list_attr(indices: &[usize]) -> String {
    indices
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone)]
struct Context {
    dom: Document,
    english: bool,
    prose: Rc<Prose>,
}

impl Context {
    fn t(&self, key: &str, args: &[&str]) -> String {
        translate(self.english, key, args)
    }

    fn node(&self, tag: &str, class: &str) -> Result<Element, JsValue> {
        let element = self.dom.create_element(tag)?;
        if !class.is_empty() {
            element.set_class_name(class);
        }
        Ok(element)
    }

    fn add(&self, parent: &Element, tag: &str, class: &str) -> Result<Element, JsValue> {
        let element = self.node(tag, class)?;
        parent.append_child(&element)?;
        Ok(element)
    }

    fn label(&self, parent: &Element, text: &str) -> Result<(), JsValue> {
        parent.append_child(&self.dom.create_text_node(text))?;
        Ok(())
    }

    fn icon(&self, parent: &Element, name: &str) -> Result<(), JsValue> {
        if let Some(svg) = lucide_icon(&self.dom, name)? {
            parent.append_child(&svg)?;
        }
        Ok(())
    }

    fn rich(&self, parent: &Element, text: &str) -> Result<(), JsValue> {
        self.prose.append(parent, &segments(text))
    }

    fn action(&self, parent: &Element, class: &str, action: &str) -> Result<Element, JsValue> {
        let button = self.add(parent, "button", class)?;
        button.set_attribute("type", "button")?;
        button.set_attribute("data-action", action)?;
        Ok(button)
    }

    fn linked(
        &self,
        parent: &Element,
        text: &str,
        links: &[Value],
        section: usize,
        step: Option<usize>,
    ) -> Result<(), JsValue> {
        if links.is_empty() {
            return self.rich(parent, text);
        }
        let links = links
            .iter()
            .map(|link| Range {
                start: count(&link["start"]),
                end: count(&link["end"]),
            })
            .collect::<Vec<_>>();
        for run in linked(text, &links, &[]) {
            if let Some(index) = run.link {
                let target = self.add(parent, "span", "explain-link")?;
                target.set_attribute("role", "button")?;
                target.set_attribute("tabindex", "0")?;
                target.set_attribute("title", &self.t("在 Lean 中标出", &[]))?;
                target.set_attribute("data-action", "link")?;
                target.set_attribute("data-link", &index.to_string())?;
                target.set_attribute("data-section", &section.to_string())?;
                if let Some(step) = step {
                    target.set_attribute("data-step", &step.to_string())?;
                } else {
                    target.set_attribute("data-statement", "")?;
                }
                self.prose.append(&target, &run.segments)?;
            } else {
                self.prose.append(parent, &run.segments)?;
            }
        }
        Ok(())
    }

    fn lines(&self, ranges: &[Value]) -> String {
        let label = ranges
            .iter()
            .map(|range| {
                let start = count(&range["start"]);
                let end = count(&range["end"]);
                if start == end {
                    start.to_string()
                } else {
                    format!("{start}–{end}")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.t("第 {0} 行", &[&label])
    }

    fn fact(
        &self,
        parent: &Element,
        label: &str,
        value: &str,
        mono: bool,
        wide: bool,
    ) -> Result<Element, JsValue> {
        let fact = self.add(parent, "div", if wide { "explain-fact-wide" } else { "" })?;
        self.add(&fact, "dt", "")?
            .set_text_content(Some(&self.t(label, &[])));
        let result = self.add(&fact, "dd", if mono { "mono" } else { "" })?;
        result.set_text_content(Some(value));
        Ok(result)
    }

    fn tokens(&self, value: usize) -> String {
        let scaled = |divisor| value as f64 / divisor;
        match (self.english, value) {
            (true, 1_000_000..) => format!("{:.1}M", scaled(1_000_000.0)),
            (true, 10_000..) => format!("{}K", scaled(1_000.0).round()),
            (false, 100_000_000..) => format!("{:.1} 亿", scaled(100_000_000.0)),
            (false, 1_000_000..) => format!("{} 万", scaled(10_000.0).round()),
            (false, 10_000..) => {
                let text = format!("{:.1}", scaled(10_000.0));
                format!("{} 万", text.strip_suffix(".0").unwrap_or(&text))
            }
            _ => value.to_string(),
        }
    }
}

impl ExplanationView {
    pub(crate) fn new(
        english: bool,
        route_open: Function,
        route_select: Function,
        target_open: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing explanation window")?;
        let dom = window.document().ok_or("Missing explanation document")?;
        let host = dom
            .get_element_by_id("explain-prose")
            .ok_or("Missing explanation pane")?;
        let chosen = dom
            .get_element_by_id("explain-chosen")
            .ok_or("Missing chosen fragment pane")?;
        // Folded chapters keep their detached nodes, including formulas awaiting KaTeX.
        let prose = Prose::workbench(window, dom.clone())?;
        prose.preserve_detached();
        Ok(Self {
            context: Context {
                prose,
                dom,
                english,
            },
            host,
            chosen,
            document: None,
            status: status::Status::default(),
            routes: document::RouteCallbacks {
                toggle: route_open,
                select: route_select,
                open: target_open,
            },
        })
    }

    pub(crate) fn draw(&mut self, view: &JsValue) -> Result<(), JsValue> {
        let source = value(view, "document");
        let approved = value(&value(view, "explanation"), "status")
            .as_string()
            .as_deref()
            == Some("approved");
        if !approved || source.is_null() || source.is_undefined() {
            if self.document.take().is_some() {
                self.context.prose.clear_pending();
                self.host.set_text_content(None);
                self.chosen.set_text_content(None);
            }
            return self.status.draw(&self.context, &self.host, view);
        }
        if !self
            .document
            .as_ref()
            .is_some_and(|(existing, _)| Object::is(existing, &source))
        {
            self.status = status::Status::default();
            self.context.prose.clear_pending();
            let mounted = document::ReadingDocument::mount(
                &self.context,
                &self.host,
                &self.chosen,
                encode(&source)?,
                &value(&value(view, "overview"), "run"),
                &self.routes,
                view,
            )?;
            self.document = Some((source, mounted));
        }
        self.document
            .as_mut()
            .unwrap()
            .1
            .update(&self.context, view)?;
        let _ = self.context.prose.settle();
        Ok(())
    }
}
