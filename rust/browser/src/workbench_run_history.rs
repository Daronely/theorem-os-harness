use crate::{browser::Listener, browser_translate::translated};
use js_sys::{Array, Function, JsString, Reflect};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, Event, FocusOptions, HtmlElement, HtmlInputElement, HtmlSelectElement,
    KeyboardEvent,
};

#[wasm_bindgen]
extern "C" {
    type HistoryHooks;

    #[wasm_bindgen(method, structural)]
    fn select(this: &HistoryHooks, id: &str, keyboard: bool);

    #[wasm_bindgen(method, structural)]
    fn icon(this: &HistoryHooks, name: &str) -> Element;

    #[wasm_bindgen(method, structural, js_name = selectionBox)]
    fn selection_box(this: &HistoryHooks, selected: &Element) -> JsValue;

    #[wasm_bindgen(method, structural)]
    fn glide(this: &HistoryHooks, list: &HtmlElement, from: &JsValue, to: &Element);

    #[wasm_bindgen(method, structural)]
    fn arrive(this: &HistoryHooks, row: &Element);
}

#[derive(Clone, Default, Eq, PartialEq)]
struct Criteria {
    query: String,
    filter: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Run {
    id: String,
    title: String,
    task: String,
    model: String,
    source: String,
    environment_id: String,
    environment: String,
    searchable_environment: String,
    category: String,
    waiting: bool,
    tone: String,
    symbol: String,
    label: String,
    created_at: String,
    time: String,
}

fn normalized(text: &str) -> String {
    JsString::from(text)
        .normalize("NFKC")
        .to_lower_case()
        .into()
}

fn search_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

fn matching<'a>(runs: &'a [Run], criteria: &Criteria) -> (Vec<&'a Run>, usize) {
    let query = normalized(&criteria.query);
    let terms: Vec<_> = query
        .split(search_space)
        .filter(|term| !term.is_empty())
        .collect();
    let (mut waiting, others): (Vec<_>, Vec<_>) = runs
        .iter()
        .filter(|run| {
            (criteria.filter == "all" || criteria.filter == run.category)
                && (terms.is_empty() || {
                    let searchable = normalized(
                        &[
                            &run.title,
                            &run.task,
                            &run.model,
                            &run.id,
                            &run.source,
                            &run.searchable_environment,
                        ]
                        .map(String::as_str)
                        .join("\n"),
                    );
                    terms.iter().all(|term| searchable.contains(term))
                })
        })
        .partition(|run| run.waiting);
    let count = waiting.len();
    waiting.extend(others);
    (waiting, count)
}

#[derive(Default)]
struct Records {
    runs: Vec<Run>,
    selected: String,
    arrivals: HashSet<String>,
}

#[derive(Default)]
struct Reading {
    top: f64,
    anchors: Vec<(String, f64)>,
}

struct History {
    document: Document,
    list: HtmlElement,
    count: Element,
    tools: HtmlElement,
    search: HtmlInputElement,
    filter: HtmlSelectElement,
    clear_search: HtmlElement,
    hooks: HistoryHooks,
    translate: Function,
    records: RefCell<Records>,
    visible: RefCell<Vec<String>>,
    criteria: RefCell<Option<Criteria>>,
    reading: RefCell<Reading>,
}

#[wasm_bindgen]
pub struct WorkbenchRunHistory {
    history: Rc<History>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchRunHistory {
    #[wasm_bindgen(constructor)]
    pub fn new(list: HtmlElement, hooks: JsValue, translate: Function) -> Result<Self, JsValue> {
        let document = list.owner_document().unwrap();
        let history = Rc::new(History {
            count: required(&document, "#run-count")?,
            tools: required(&document, ".history-tools")?,
            search: required(&document, "#run-search")?,
            filter: required(&document, "#run-filter")?,
            clear_search: required(&document, "#clear-run-search")?,
            document,
            list,
            hooks: hooks.unchecked_into(),
            translate,
            records: RefCell::default(),
            visible: RefCell::default(),
            criteria: RefCell::default(),
            reading: RefCell::default(),
        });
        let listeners = vec![
            history.listen(history.list.clone().into(), "click", History::click)?,
            history.listen(history.list.clone().into(), "keydown", History::key)?,
            history.listen(history.list.clone().into(), "scroll", |history, _| {
                history.remember()
            })?,
            history.listen(history.search.clone().into(), "input", |history, _| {
                history.render()
            })?,
            history.listen(history.filter.clone().into(), "change", |history, _| {
                history.render()
            })?,
            history.listen(
                history.clear_search.clone().into(),
                "click",
                |history, _| {
                    history.search.set_value("");
                    history.render();
                    let _ = history.search.focus();
                },
            )?,
        ];
        Ok(Self {
            history,
            _listeners: listeners,
        })
    }

    pub fn update(
        &self,
        runs: &str,
        selected: String,
        arrivals: Vec<String>,
    ) -> Result<(), JsValue> {
        let runs =
            serde_json::from_str(runs).map_err(|err| js_sys::Error::new(&err.to_string()))?;
        {
            let records = self.history.records.borrow();
            if arrivals.is_empty()
                && records.selected == selected
                && records.runs == runs
                && self
                    .history
                    .criteria
                    .borrow()
                    .as_ref()
                    .is_some_and(|criteria| {
                        criteria.query == self.history.search.value()
                            && criteria.filter == self.history.filter.value()
                    })
            {
                return Ok(());
            }
        }
        self.history.records.replace(Records {
            runs,
            selected,
            arrivals: arrivals.into_iter().collect(),
        });
        self.history.render();
        Ok(())
    }

    pub fn visible_ids(&self) -> Array {
        self.history
            .visible
            .borrow()
            .iter()
            .map(JsValue::from)
            .collect()
    }

    pub fn remember(&self) {
        self.history.remember();
    }

    pub fn restore(&self) {
        self.history.restore();
    }

    pub fn reset_filters(&self) {
        self.history.reset_filters();
    }
}

impl History {
    fn listen(
        self: &Rc<Self>,
        target: web_sys::EventTarget,
        event: &'static str,
        handle: fn(&History, Event),
    ) -> Result<Listener, JsValue> {
        let history = Rc::downgrade(self);
        Listener::new(target, event, move |event| {
            if let Some(history) = history.upgrade() {
                handle(&history, event);
            }
        })
    }

    fn reset_filters(&self) {
        self.search.set_value("");
        self.filter.set_value("all");
    }

    fn click(&self, event: Event) {
        let Some(target) = element_target(&event) else {
            return;
        };
        if closest(&target, "[data-clear-filters]").is_some() {
            self.reset_filters();
            self.render();
            let _ = self.search.focus();
        } else if let Some(id) =
            closest(&target, "[data-run-id]").and_then(|node| node.get_attribute("data-run-id"))
        {
            self.hooks.select(&id, false);
        }
    }

    fn key(&self, event: Event) {
        let Some(event) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        let Some(id) = element_target(event).and_then(|node| node.get_attribute("data-run-id"))
        else {
            return;
        };
        let next = {
            let visible = self.visible.borrow();
            let Some(index) = visible.iter().position(|item| item == &id) else {
                return;
            };
            let count = visible.len();
            let target = match event.key().as_str() {
                "ArrowDown" => (index + 1) % count,
                "ArrowUp" => (index + count - 1) % count,
                "Home" => 0,
                "End" => count - 1,
                _ => return,
            };
            visible[target].clone()
        };
        event.prevent_default();
        self.hooks.select(&next, true);
        if let Some(button) = self
            .rows()
            .get(&next)
            .and_then(|row| child(row, ".run-row"))
            && let Ok(button) = button.dyn_into::<HtmlElement>()
        {
            let _ = button.focus();
        }
    }

    fn rows(&self) -> HashMap<String, Element> {
        children(&self.list)
            .filter_map(|row| Some((row.get_attribute("data-history-id")?, row)))
            .collect()
    }

    fn remember(&self) {
        if self.list.get_client_rects().length() == 0 {
            return;
        }
        let list_top =
            self.list.get_bounding_client_rect().top() + f64::from(self.list.client_top());
        let mut above = Vec::new();
        let mut anchors = Vec::new();
        for row in children(&self.list) {
            let Some(id) = row.get_attribute("data-history-id") else {
                continue;
            };
            let rect = row.get_bounding_client_rect();
            let anchor = (id, rect.top() - list_top);
            if anchors.is_empty() && rect.bottom() <= list_top {
                above.push(anchor);
            } else {
                anchors.push(anchor);
            }
        }
        anchors.extend(above.into_iter().rev());
        self.reading.replace(Reading {
            top: scroll_top(&self.list),
            anchors,
        });
    }

    fn restore(&self) {
        if self.list.get_client_rects().length() == 0 {
            return;
        }
        let top = {
            let reading = self.reading.borrow();
            if reading.top == 0.0 {
                0.0
            } else {
                let rows = self.rows();
                reading
                    .anchors
                    .iter()
                    .find_map(|(id, offset)| {
                        Some(
                            scroll_top(&self.list) + rows.get(id)?.get_bounding_client_rect().top()
                                - self.list.get_bounding_client_rect().top()
                                - f64::from(self.list.client_top())
                                - offset,
                        )
                    })
                    .unwrap_or(reading.top)
            }
        };
        let _ = Reflect::set(self.list.as_ref(), &"scrollTop".into(), &top.into());
        self.remember();
    }

    fn render(&self) {
        let criteria = Criteria {
            query: self.search.value(),
            filter: self.filter.value(),
        };
        let filtered =
            !criteria.query.trim_matches(search_space).is_empty() || criteria.filter != "all";
        let mut records = self.records.borrow_mut();
        let arrivals = std::mem::take(&mut records.arrivals);
        let (runs, waiting) = matching(&records.runs, &criteria);
        let selected = &records.selected;
        let all = records.runs.len();
        let ids: Vec<_> = runs.iter().map(|run| run.id.clone()).collect();
        let same_criteria = self.criteria.borrow().as_ref() == Some(&criteria);
        let did_render = self.criteria.replace(Some(criteria.clone())).is_some();
        let prior = self.visible.replace(ids);
        patch_text(
            &self.count,
            &if filtered {
                format!("{}/{all}", runs.len())
            } else {
                all.to_string()
            },
        );
        self.clear_search.set_hidden(criteria.query.is_empty());
        self.tools.set_hidden(all == 0 && !filtered);
        let uniform = records.runs.first().is_none_or(|first| {
            records
                .runs
                .iter()
                .all(|run| run.model == first.model && run.environment_id == first.environment_id)
        });
        attribute_flag(&self.list, "data-uniform", uniform);
        if same_criteria {
            self.remember();
        } else {
            self.reading.replace(Reading::default());
        }
        let chosen = same_criteria
            .then(|| child(&self.list, ".run-row.selected"))
            .flatten();
        let previous_id = chosen
            .as_ref()
            .and_then(|node| node.get_attribute("data-run-id"));
        let from = chosen
            .as_ref()
            .filter(|_| previous_id.as_ref() != Some(selected))
            .map(|node| self.hooks.selection_box(node));
        let focused = self
            .document
            .active_element()
            .filter(|node| self.list.contains(Some(node)));
        let focused_index = focused
            .as_ref()
            .and_then(|node| node.get_attribute("data-run-id"))
            .and_then(|id| prior.iter().position(|item| item == &id))
            .unwrap_or(0);
        let rows = self.rows();
        let tabbable = if runs.iter().any(|run| &run.id == selected) {
            Some(selected)
        } else {
            runs.first().map(|run| &run.id)
        };
        let mut desired = Vec::new();
        let mut selected_button = None;
        let mut arrived = Vec::new();
        if runs.is_empty() {
            desired.push(self.empty(filtered));
        }
        for (index, run) in runs.into_iter().enumerate() {
            if waiting > 0 && index == 0 {
                desired.push(self.heading("waiting", "等你处理", Some(waiting)));
            }
            if waiting > 0 && index == waiting {
                desired.push(self.heading("others", "其他运行", None));
            }
            let row = rows
                .get(&run.id)
                .cloned()
                .unwrap_or_else(|| self.row(&run.id));
            let button = self.patch_row(&row, run, &run.id == selected, tabbable == Some(&run.id));
            if &run.id == selected {
                selected_button = Some(button);
            }
            if arrivals.contains(&run.id) {
                arrived.push(row.clone());
            }
            desired.push(row);
        }
        // Remove stale rows before walking the desired order so a surviving row need not move.
        let visible = self.visible.borrow();
        let ids: HashSet<_> = visible.iter().map(String::as_str).collect();
        for current in children(&self.list).collect::<Vec<_>>() {
            let keep = if let Some(id) = current.get_attribute("data-history-id") {
                ids.contains(id.as_str())
            } else {
                desired.contains(&current)
            };
            if !keep {
                current.remove();
            }
        }
        let mut cursor = self.list.first_element_child();
        for row in &desired {
            if cursor.as_ref() != Some(row) {
                let _ = self.list.insert_before(row, cursor.as_deref());
            }
            cursor = row.next_element_sibling();
        }
        self.restore();
        let unfold = did_render && same_criteria && scroll_top(&self.list) == 0.0;
        if unfold {
            for row in &arrived {
                self.hooks.arrive(row);
            }
        }
        if (!unfold || arrived.is_empty())
            && let (Some(from), Some(selected)) =
                (from.filter(|from| !from.is_undefined()), selected_button)
        {
            self.hooks.glide(&self.list, &from, &selected);
        }
        if let Some(focused) = focused
            && self.document.active_element().as_ref() != Some(&focused)
            && self.list.get_client_rects().length() != 0
        {
            let fallback = || {
                visible
                    .get(focused_index.min(visible.len().saturating_sub(1)))
                    .and_then(|id| {
                        desired
                            .iter()
                            .find(|row| row.get_attribute("data-history-id").as_ref() == Some(id))
                    })
                    .and_then(|row| child(row, ".run-row"))
                    .unwrap_or_else(|| self.search.clone().into())
            };
            let target = if focused.is_connected() {
                focused
            } else {
                fallback()
            };
            if let Ok(target) = target.dyn_into::<HtmlElement>() {
                let options = FocusOptions::new();
                options.set_prevent_scroll(true);
                let _ = target.focus_with_options(&options);
            }
        }
    }

    fn row(&self, id: &str) -> Element {
        let row = self.document.create_element("div").unwrap();
        attribute(&row, "role", "listitem");
        attribute(&row, "data-history-id", id);
        row.set_inner_html(concat!(
            r#"<button type="button" class="run-row"><span class="run-row-title" translate="no"></span>"#,
            r#"<span class="run-row-meta"><span class="run-row-model"></span><span class="run-environment"></span></span>"#,
            r#"<span class="run-row-bottom"><span class="badge"><span data-history-label></span></span><time></time></span></button>"#,
        ));
        attribute(&row.first_element_child().unwrap(), "data-run-id", id);
        row
    }

    fn patch_row(&self, row: &Element, run: &Run, selected: bool, tabbable: bool) -> Element {
        let button = row.first_element_child().unwrap();
        attribute(
            &button,
            "class",
            if selected {
                "run-row selected"
            } else {
                "run-row"
            },
        );
        attribute(
            &button,
            "aria-pressed",
            if selected { "true" } else { "false" },
        );
        attribute(&button, "tabindex", if tabbable { "0" } else { "-1" });
        attribute(&button, "title", &run.title);
        for (selector, text) in [
            (".run-row-title", run.title.as_str()),
            (".run-row-model", &run.model),
            (".run-environment", &run.environment),
            ("[data-history-label]", &run.label),
            ("time", &run.time),
        ] {
            patch_text(&child(&button, selector).unwrap(), text);
        }
        attribute(
            &child(&button, "time").unwrap(),
            "datetime",
            &run.created_at,
        );
        attribute(
            &child(&button, ".badge").unwrap(),
            "class",
            &format!("badge {}", run.tone),
        );
        self.icon(&child(&button, ".badge").unwrap(), &run.symbol);
        button
    }

    fn icon(&self, host: &Element, name: &str) {
        if host.get_attribute("data-history-icon").as_deref() == Some(name) {
            return;
        }
        let previous = host.has_attribute("data-history-icon");
        attribute(host, "data-history-icon", name);
        let icon = self.hooks.icon(name);
        if previous {
            host.first_element_child().unwrap().remove();
        }
        let _ = host.prepend_with_node_1(&icon);
    }

    fn heading(&self, group: &str, label: &str, count: Option<usize>) -> Element {
        let selector = format!(r#"[data-history-group="{group}"]"#);
        let row = child(&self.list, &selector).unwrap_or_else(|| {
            let row = self.document.create_element("div").unwrap();
            attribute(&row, "class", "history-group");
            attribute(&row, "data-history-group", group);
            attribute(&row, "aria-hidden", "true");
            row.set_inner_html(if count.is_some() {
                r#"<span></span><span class="count"></span>"#
            } else {
                "<span></span>"
            });
            row
        });
        patch_text(
            &row.first_element_child().unwrap(),
            &translated(&self.translate, label, &[]),
        );
        if let Some(count) = count {
            patch_text(&row.last_element_child().unwrap(), &count.to_string());
        }
        row
    }

    fn empty(&self, filtered: bool) -> Element {
        let row = child(&self.list, "[data-history-empty]").unwrap_or_else(|| {
            let row = self.document.create_element("div").unwrap();
            attribute(&row, "class", "empty-state compact");
            attribute(&row, "data-history-empty", "");
            attribute(&row, "role", "status");
            row.set_inner_html("<p></p>");
            row
        });
        let (icon, label) = if filtered {
            ("search", "没有匹配的运行")
        } else {
            ("clock-3", "暂无运行记录")
        };
        self.icon(&row, icon);
        patch_text(
            &child(&row, "p").unwrap(),
            &translated(&self.translate, label, &[]),
        );
        match (filtered, child(&row, "[data-clear-filters]")) {
            (true, None) => {
                let button = self.document.create_element("button").unwrap();
                attribute(&button, "class", "text-button");
                attribute(&button, "type", "button");
                attribute(&button, "data-clear-filters", "");
                patch_text(&button, &translated(&self.translate, "清除筛选", &[]));
                let _ = row.append_child(&button);
            }
            (false, Some(button)) => button.remove(),
            _ => (),
        }
        row
    }
}

fn required<T: JsCast>(document: &Document, selector: &str) -> Result<T, JsValue> {
    document
        .query_selector(selector)?
        .and_then(|node| node.dyn_into().ok())
        .ok_or_else(|| {
            js_sys::Error::new(&format!("Missing run history control: {selector}")).into()
        })
}

fn child(root: &Element, selector: &str) -> Option<Element> {
    root.query_selector(selector).ok().flatten()
}

fn closest(root: &Element, selector: &str) -> Option<Element> {
    root.closest(selector).ok().flatten()
}

fn element_target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn children(node: &Element) -> impl Iterator<Item = Element> {
    std::iter::successors(node.first_element_child(), Element::next_element_sibling)
}

fn attribute(node: &Element, key: &str, value: &str) {
    if node.get_attribute(key).as_deref() != Some(value) {
        let _ = node.set_attribute(key, value);
    }
}

fn attribute_flag(node: &Element, key: &str, value: bool) {
    if node.has_attribute(key) != value {
        let _ = node.toggle_attribute_with_force(key, value);
    }
}

fn patch_text(node: &Element, value: &str) {
    if node.text_content().as_deref() != Some(value) {
        node.set_text_content(Some(value));
    }
}

fn scroll_top(element: &HtmlElement) -> f64 {
    Reflect::get(element.as_ref(), &"scrollTop".into())
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or_default()
}
