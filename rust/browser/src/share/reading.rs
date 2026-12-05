mod data;
mod markup;
mod route;

use super::{Address, Page, Share};
use crate::{
    archive_markup::escape_html as esc, browser::Listener, solution_route_ui::SolutionRouteView,
};
use data::Explanation;
pub(super) use data::Reading;
use js_sys::Function;
use markup::Markup;
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, Element, FocusOptions, HtmlElement, HtmlSelectElement, ScrollBehavior,
    ScrollIntoViewOptions, ScrollLogicalPosition,
};

pub(super) struct ReadingPage {
    _click: Listener,
    _change: Listener,
}

struct View {
    share: Rc<Share>,
    share_id: String,
    english: bool,
    rich: Function,
    translate: Function,
    labels_zh: Function,
    labels_en: Function,
    doc: Document,
    body: HtmlElement,
    selected: Cell<usize>,
    showing_route: Cell<bool>,
    graph: RefCell<Option<SolutionRouteView>>,
    open: Closure<dyn FnMut(String)>,
}

impl View {
    fn label<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn language(&self) -> &str {
        self.label("zh", "en")
    }

    fn explanation(&self) -> Option<&serde_json::Value> {
        self.share
            .reading
            .as_ref()?
            .explanations
            .get(self.selected.get())
    }

    fn math(&self, root: &HtmlElement, values: &[String]) -> Result<(), JsValue> {
        let nodes = root.query_selector_all("[data-reading-rich]")?;
        for index in 0..nodes.length() {
            let Some(node) = nodes
                .item(index)
                .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            else {
                continue;
            };
            if let Some(text) = node
                .get_attribute("data-reading-rich")
                .and_then(|value| value.parse::<usize>().ok())
                .and_then(|index| values.get(index))
            {
                self.rich.call2(&JsValue::UNDEFINED, &node, &text.into())?;
            }
        }
        Ok(())
    }

    fn render(&self, route: bool) -> Result<(), JsValue> {
        self.showing_route.set(route);
        for (mode, active) in [("reading", !route), ("route", route)] {
            if let Some(button) = self
                .doc
                .query_selector(&format!("[data-share-reading-view='{mode}']"))?
            {
                button.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
            }
        }
        *self.graph.borrow_mut() = None;
        self.body.set_text_content(None);
        self.body.remove_attribute("class")?;
        self.body.remove_attribute("lang")?;
        self.body.remove_attribute("translate")?;
        if route {
            return self.show_route();
        }
        self.body.set_class_name("share-reading-prose");
        let mut markup = Markup::new(self.english);
        if let Some(explanation) = self.explanation() {
            let explanation: Explanation = serde_json::from_value(explanation.clone())
                .map_err(|error| JsValue::from_str(&error.to_string()))?;
            self.body.set_lang(&explanation.language);
            self.body.set_attribute("translate", "no")?;
            markup.explanation(&explanation, &self.share.proof);
        } else {
            markup.recorded(self.share.reading.as_ref());
        }
        self.body.set_inner_html(&markup.html);
        self.math(&self.body, &markup.rich)
    }

    fn show_route(&self) -> Result<(), JsValue> {
        let model = if let Some(document) = self.explanation() {
            let language = document["language"].as_str().unwrap_or("zh");
            let target = document["target"].as_str().unwrap_or_default();
            let id = format!("share:{}:{language}:{target}", self.share_id);
            let labels = if language == "en" {
                &self.labels_en
            } else {
                &self.labels_zh
            };
            crate::explanation_solution_route::build(document, &self.share.proof, &id, labels)
                .to_string()
        } else {
            route::recorded(
                &self.share,
                self.language(),
                format!("share:{}:recorded", self.share_id),
                &self.translate,
            )
            .to_string()
        };
        let host: HtmlElement = self.doc.create_element("div")?.unchecked_into();
        host.set_class_name("solution-route-host");
        self.body.append_child(&host)?;
        let callback: Function = self.open.as_ref().unchecked_ref::<Function>().clone();
        let graph = SolutionRouteView::new(
            host,
            &model,
            false,
            None,
            Some(callback),
            Some(self.rich.clone()),
        )?;
        *self.graph.borrow_mut() = Some(graph);
        Ok(())
    }

    fn open(&self, route: bool) {
        if self.render(route).is_err() && route {
            self.body.set_text_content(None);
            if let Ok(button) = self.doc.create_element("button") {
                let _ = button.set_attribute("type", "button");
                let _ = button.set_attribute("data-reading-retry", "");
                button.set_class_name("button");
                button.set_text_content(Some(
                    self.label("重新加载解题路线", "Reload the solution route"),
                ));
                let _ = self.body.append_child(&button);
            }
        }
    }

    fn jump(&self, id: &str) {
        if let Some(node) = self
            .doc
            .get_element_by_id(id)
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            let options = ScrollIntoViewOptions::new();
            options.set_block(ScrollLogicalPosition::Start);
            options.set_behavior(ScrollBehavior::Instant);
            node.scroll_into_view_with_scroll_into_view_options(&options);
            let focus = FocusOptions::new();
            focus.set_prevent_scroll(true);
            let _ = node.focus_with_options(&focus);
        }
    }

    fn open_step(&self, target: &str) {
        let mut parts = target.split(':');
        let kind = parts.next();
        let Some(section) = parts.next().and_then(|index| index.parse::<usize>().ok()) else {
            return;
        };
        let id = match (kind, parts.next(), parts.next()) {
            (Some("section"), None, _) => format!("share-declaration-{section}"),
            (Some("step"), Some(step), None) => {
                let Ok(step) = step.parse::<usize>() else {
                    return;
                };
                format!("share-derivation-{section}-{step}")
            }
            _ => return,
        };
        self.open(false);
        self.jump(&id);
    }
}

pub(super) fn mount(
    page: &Page,
    share: Rc<Share>,
    address: &Address,
) -> Result<ReadingPage, JsValue> {
    let host = page.el("share-reading-host");
    let title = page.label("证明思路", "Read the proof");
    let views = page.label("阅读方式", "Reading view");
    let reading_button = page.label("逐步阅读", "Step by step");
    let route_button = page.label("路线图", "Route map");
    let mut html = format!(
        "<section class='share-reading' aria-labelledby='share-reading-heading' data-share-reading>\
        <div class='share-reading-heading'><h2 id='share-reading-heading' tabindex='-1'>{title}</h2>\
        <div class='source-switch' role='group' aria-label='{views}'>\
        <button type='button' data-share-reading-view='reading'>{reading_button}</button>\
        <button type='button' data-share-reading-view='route'>{route_button}</button></div></div>"
    );
    let mut intro = Markup::new(page.english);
    let mut selected = 0;
    if let Some(reading) = &share.reading {
        intro.assumptions(&reading.conditions);
        html.push_str(&intro.html);
        let current_language = if page.english { "en" } else { "zh" };
        selected = reading
            .explanations
            .iter()
            .position(|doc| doc["language"] == current_language)
            .unwrap_or(0);
        if reading.explanations.len() > 1 {
            let label = page.label("选择已有讲解", "Recorded explanation");
            write!(
                html,
                "<label class='share-reading-select'>{label}<select data-share-explanation>"
            )
            .unwrap();
            for (index, document) in reading.explanations.iter().enumerate() {
                let language = if document["language"] == "zh" {
                    page.t("中文", &[])
                } else {
                    "English".to_owned()
                };
                let target = document["target"].as_str().unwrap_or_default();
                write!(
                    html,
                    "<option value='{index}'{}>{} · {}</option>",
                    if index == selected { " selected" } else { "" },
                    esc(target),
                    esc(&language)
                )
                .unwrap();
            }
            html.push_str("</select></label>");
        }
    }
    html.push_str("<div data-share-reading-body></div></section>");
    host.set_inner_html(&html);
    let body = host
        .query_selector("[data-share-reading-body]")?
        .ok_or("Missing proof reading container")?
        .unchecked_into();
    let share_id = match address {
        Address::Public(id) | Address::Private(id) => id.clone(),
    };
    let view = Rc::new_cyclic(|weak: &Weak<View>| {
        let weak = weak.clone();
        View {
            share,
            share_id,
            english: page.english,
            rich: page.render_rich.clone(),
            translate: page.translate.clone(),
            labels_zh: page.labels_zh.clone(),
            labels_en: page.labels_en.clone(),
            doc: page.doc.clone(),
            body,
            selected: Cell::new(selected),
            showing_route: Cell::new(false),
            graph: RefCell::default(),
            open: Closure::new(move |target: String| {
                if let Some(view) = weak.upgrade() {
                    // Let the route viewer return from its event handler before dropping it.
                    spawn_local(async move { view.open_step(&target) });
                }
            }),
        }
    });
    view.math(&host, &intro.rich)?;
    view.render(false)?;
    let click = Listener::new(host.clone().into(), "click", {
        let view = view.clone();
        move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|node| node.closest("button").ok().flatten())
            else {
                return;
            };
            if let Some(mode) = button.get_attribute("data-share-reading-view") {
                view.open(mode == "route");
            } else if let Some(id) = button.get_attribute("data-reading-jump") {
                view.jump(&id);
            } else if button.has_attribute("data-reading-retry") {
                view.open(true);
            }
        }
    })?;
    let change = Listener::new(host.into(), "change", {
        let view = view.clone();
        move |event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
                .filter(|select| select.has_attribute("data-share-explanation"))
            else {
                return;
            };
            if let Ok(selected) = select.value().parse() {
                view.selected.set(selected);
                view.open(view.showing_route.get());
            }
        }
    })?;
    Ok(ReadingPage {
        _click: click,
        _change: change,
    })
}
