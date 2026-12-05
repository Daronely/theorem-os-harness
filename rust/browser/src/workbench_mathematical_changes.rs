mod markup;
mod model;

use crate::{
    archive_export::download_archive_text, browser::Listener, markup_text::escape_html as escape,
};
use js_sys::Function;
use markup::{Markup, iso_time};
use model::{CATEGORIES, Observation, State};
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, FocusOptions, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
};

#[wasm_bindgen]
pub struct WorkbenchMathematicalChanges {
    view: Rc<View>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchMathematicalChanges {
    #[wasm_bindgen(constructor)]
    pub fn new(
        run_id: &str,
        translator: Function,
        observed_time: Function,
        append_reference: Function,
    ) -> Result<Self, JsValue> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("Missing workbench document")?;
        let root: HtmlElement = document.create_element("section")?.dyn_into()?;
        root.set_class_name("collab-math-changes");
        let markup = Markup {
            translate: &translator,
            observed_time: &observed_time,
        };
        let t = |key| escape(&markup.t(key, &[]));
        let run_id = escape(run_id);
        let mut categories = format!(r#"<option value="">{}</option>"#, t("全部类型"));
        for (value, label) in CATEGORIES {
            write!(
                categories,
                r#"<option value="{value}">{}</option>"#,
                t(label)
            )
            .unwrap();
        }
        root.set_inner_html(&format!(
            r#"<div class="collab-section-heading"><h3 tabindex="-1" data-math-heading>{}</h3><span class="collab-help" data-math-count></span></div>
            <p class="collab-help collab-math-coverage" data-math-coverage></p>
            <div class="collab-math-filters">
              <label for="math-category-{run_id}">{}<select id="math-category-{run_id}" data-math-category>{categories}</select></label>
              <label for="math-task-{run_id}">{}<select id="math-task-{run_id}" data-math-task></select></label>
              <label for="math-query-{run_id}">{}<input id="math-query-{run_id}" type="search" data-math-query placeholder="{}"></label>
              <button type="button" class="button" data-math-clear>{}</button>
            </div>
            <div class="collab-math-layout">
              <div class="collab-math-list" data-math-list tabindex="0" aria-label="{}"></div>
              <div class="collab-math-detail" data-math-detail></div>
            </div>
            <div class="collab-math-actions">
              <button type="button" class="button" data-math-reference>{}</button>
              <button type="button" class="button" data-math-download>{}</button>
              <p class="collab-help" data-math-status role="status"></p>
            </div>"#,
            t("数学变化"), t("变化类型"), t("关联任务"), t("检索"), t("搜索版本、路线或阻塞机制"),
            t("清除筛选"), t("本次观察保留的数学变化"), t("加入指导草稿"), t("下载所选记录"),
        ));
        let view = Rc::new(View {
            list: node(&root, "[data-math-list]")?,
            detail: node(&root, "[data-math-detail]")?,
            heading: node(&root, "[data-math-heading]")?,
            count: node(&root, "[data-math-count]")?,
            coverage: node(&root, "[data-math-coverage]")?,
            category: node(&root, "[data-math-category]")?,
            task: node(&root, "[data-math-task]")?,
            query: node(&root, "[data-math-query]")?,
            reference: node(&root, "[data-math-reference]")?,
            download: node(&root, "[data-math-download]")?,
            status: node(&root, "[data-math-status]")?,
            root,
            translator,
            observed_time,
            append_reference,
            state: RefCell::default(),
            rows: RefCell::default(),
            tasks_markup: RefCell::default(),
            detail_markup: RefCell::default(),
        });
        view.render()?;
        let mut listeners = Vec::new();
        for (field, target, event) in [
            (Filter::Category, view.category.clone().into(), "change"),
            (Filter::Task, view.task.clone().into(), "change"),
            (Filter::Query, view.query.clone().into(), "input"),
        ] {
            let view = Rc::clone(&view);
            listeners.push(Listener::new(target, event, move |_| {
                report(view.change_filter(field))
            })?);
        }
        let weak = Rc::downgrade(&view);
        listeners.push(Listener::new(
            view.root.clone().into(),
            "click",
            move |event| {
                if let Some(view) = weak.upgrade()
                    && let Some(target) = event
                        .target()
                        .and_then(|node| node.dyn_into::<Element>().ok())
                    && let Ok(Some(button)) = target.closest("button")
                {
                    report(view.clicked(&button));
                }
            },
        )?);
        Ok(Self {
            view,
            _listeners: listeners,
        })
    }

    #[wasm_bindgen(getter)]
    pub fn element(&self) -> HtmlElement {
        self.view.root.clone()
    }

    pub fn update(&self, json: &str) -> Result<(), JsValue> {
        let observation = Observation::decode(json, &self.view.translator)
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        let mut state = self.view.state.borrow_mut();
        if state
            .observation
            .as_ref()
            .is_some_and(|current| current.sequence > observation.sequence)
        {
            return Ok(());
        }
        state.observation = Some(observation);
        if state.selected.is_empty() {
            state.select_filtered();
        }
        drop(state);
        self.view.render()
    }

    pub fn show_for_task(&self, id: &str) -> Result<(), JsValue> {
        let mut state = self.view.state.borrow_mut();
        state.task = id.to_owned();
        state.category.clear();
        state.query.clear();
        drop(state);
        self.view.filter()?;
        focus(&self.view.heading);
        self.view.root.scroll_into_view();
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Filter {
    Category,
    Task,
    Query,
}

struct Row {
    node: Element,
    button: HtmlButtonElement,
    markup: String,
}

struct View {
    root: HtmlElement,
    heading: HtmlElement,
    list: HtmlElement,
    detail: HtmlElement,
    count: Element,
    coverage: Element,
    category: HtmlSelectElement,
    task: HtmlSelectElement,
    query: HtmlInputElement,
    reference: HtmlButtonElement,
    download: HtmlButtonElement,
    status: Element,
    translator: Function,
    observed_time: Function,
    append_reference: Function,
    state: RefCell<State>,
    rows: RefCell<HashMap<String, Row>>,
    tasks_markup: RefCell<String>,
    detail_markup: RefCell<String>,
}

impl View {
    fn markup(&self) -> Markup<'_> {
        Markup {
            translate: &self.translator,
            observed_time: &self.observed_time,
        }
    }

    fn change_filter(&self, field: Filter) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        match field {
            Filter::Category => state.category = self.category.value(),
            Filter::Task => state.task = self.task.value(),
            Filter::Query => state.query = self.query.value(),
        }
        drop(state);
        self.filter()
    }

    fn filter(&self) -> Result<(), JsValue> {
        self.state.borrow_mut().select_filtered();
        self.render()?;
        self.list.set_scroll_top(0);
        Ok(())
    }

    fn clicked(&self, button: &Element) -> Result<(), JsValue> {
        if let Some(key) = button.get_attribute("data-math-key") {
            self.state.borrow_mut().selected = key;
            self.render()?;
        } else if button.has_attribute("data-math-clear") {
            let mut state = self.state.borrow_mut();
            state.category.clear();
            state.task.clear();
            state.query.clear();
            drop(state);
            self.filter()?;
        } else if button.has_attribute("data-math-reference") {
            self.reference_selected()?;
        } else if button.has_attribute("data-math-download") {
            self.download_selected()?;
        }
        Ok(())
    }

    fn render(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let markup = self.markup();
        let items: Vec<_> = state.filtered().collect();
        let t = |key| markup.t(key, &[]);
        let total = state
            .observation
            .as_ref()
            .map_or(0, |observation| observation.records.len());
        set_text(
            &self.count,
            &markup.t(
                "{0} / {1} 条记录",
                &[&items.len().to_string(), &total.to_string()],
            ),
        );
        let coverage = state.observation.as_ref().map_or_else(
            || t("正在等待运行时数学变化观测。"),
            |observation| {
                let range = match observation.times() {
                    (Some(oldest), Some(newest)) => markup.t("；{0} 至 {1}", &[&markup.time(oldest), &markup.time(newest)]),
                    _ => String::new(),
                };
                markup.t(
                    "本次观察保留 {0} 条，运行时上限 {1} 条{2}。此处未提供完整历史覆盖；没有新记录不表示研究停滞。",
                    &[&total.to_string(), &observation.retained_change_limit.to_string(), &range],
                )
            },
        );
        set_text(&self.coverage, &coverage);
        let mut tasks = format!(r#"<option value="">{}</option>"#, escape(&t("全部任务")));
        for task in state.task_ids() {
            let task = escape(task);
            write!(tasks, r#"<option value="{task}">{task}</option>"#).unwrap();
        }
        replace_markup(&self.task, &self.tasks_markup, tasks);
        if self.category.value() != state.category {
            self.category.set_value(&state.category);
        }
        if self.task.value() != state.task {
            self.task.set_value(&state.task);
        }
        if self.query.value() != state.query {
            self.query.set_value(&state.query);
        }
        self.render_rows(&items, &state.selected, total)?;
        let selected = state.selected();
        self.reference.set_disabled(selected.is_none());
        self.download.set_disabled(selected.is_none());
        let detail = match (state.observation.as_ref(), selected) {
            (Some(observation), Some(receipt)) => markup.details(observation, receipt),
            _ if !state.selected.is_empty() => {
                markup.help("所选记录已不在本次观察的保留窗口中，未切换到其他记录。")
            }
            _ => markup.help("选择一条变化查看前后内容。"),
        };
        self.render_detail(detail)?;
        Ok(())
    }

    fn render_rows(
        &self,
        items: &[&model::Receipt],
        selected: &str,
        total: usize,
    ) -> Result<(), JsValue> {
        let mut rows = self.rows.borrow_mut();
        let markup = self.markup();
        if items.is_empty() {
            if !rows.is_empty() || self.list.first_element_child().is_none() {
                rows.clear();
            }
            let empty = markup.help(if total > 0 {
                "没有匹配的变化记录"
            } else {
                "本次观察尚无保留的数学变化记录"
            });
            if self.list.inner_html() != empty {
                self.list.set_inner_html(&empty);
            }
            return Ok(());
        }

        let top = self.list.scroll_top();
        let anchor = (top > 0)
            .then(|| {
                let edge = self.list.get_bounding_client_rect().top();
                let children = self.list.children();
                (0..children.length())
                    .filter_map(|index| children.item(index))
                    .find_map(|node| {
                        let bounds = node.get_bounding_client_rect();
                        (bounds.bottom() > edge).then_some((node, bounds.top()))
                    })
            })
            .flatten();
        if rows.is_empty() {
            self.list.set_text_content(None);
        }

        let document = self
            .list
            .owner_document()
            .ok_or("Missing mathematical changes document")?;
        let mut old = std::mem::take(&mut *rows);
        // Retained rows keep their DOM nodes while new observations enter the bounded window.
        let mut cursor = self.list.first_element_child();
        for receipt in items {
            let mut row = match old.remove(&receipt.key) {
                Some(row) => row,
                None => {
                    let node = document.create_element("article")?;
                    node.set_class_name("collab-math-row");
                    node.set_attribute("data-math-row", &receipt.key)?;
                    let button: HtmlButtonElement =
                        document.create_element("button")?.dyn_into()?;
                    button.set_type("button");
                    button.set_attribute("data-math-key", &receipt.key)?;
                    button.set_attribute("data-focus-key", &format!("math-{}", receipt.key))?;
                    node.append_child(&button)?;
                    Row {
                        node,
                        button,
                        markup: String::new(),
                    }
                }
            };
            let active = receipt.key == selected;
            let class_name = if active {
                "collab-math-choice selected"
            } else {
                "collab-math-choice"
            };
            if row.button.class_name() != class_name {
                row.button.set_class_name(class_name);
                row.button
                    .set_attribute("aria-pressed", if active { "true" } else { "false" })?;
            }
            let next_markup = markup.row(receipt);
            if row.markup != next_markup {
                row.button.set_inner_html(&next_markup);
                row.markup = next_markup;
            }
            if cursor.as_ref() != Some(&row.node) {
                self.list.insert_before(&row.node, cursor.as_deref())?;
            }
            cursor = row.node.next_element_sibling();
            rows.insert(receipt.key.clone(), row);
        }
        for row in old.into_values() {
            row.node.remove();
        }
        if let Some((anchor, original)) = anchor.filter(|(node, _)| node.is_connected()) {
            let delta = anchor.get_bounding_client_rect().top() - original;
            if delta.abs() > 0.5 {
                self.list
                    .set_scroll_top(self.list.scroll_top() + delta.round() as i32);
            }
        }
        Ok(())
    }

    fn render_detail(&self, markup: String) -> Result<(), JsValue> {
        if *self.detail_markup.borrow() == markup {
            return Ok(());
        }
        let active = self
            .root
            .owner_document()
            .and_then(|doc| doc.active_element())
            .filter(|node| self.detail.contains(Some(node)));
        let key = active.and_then(|node| node.get_attribute("data-focus-key"));
        let open = self
            .detail
            .query_selector_all("details[open][data-detail-key]")?;
        let open: Vec<_> = (0..open.length())
            .filter_map(|index| {
                open.item(index)?
                    .dyn_into::<Element>()
                    .ok()?
                    .get_attribute("data-detail-key")
            })
            .collect();
        let top = self.detail.scroll_top();
        let left = self.detail.scroll_left();
        replace_markup(&self.detail, &self.detail_markup, markup);
        for key in open {
            if let Some(node) = self.detail.query_selector(&format!(
                r#"[data-detail-key="{}"]"#,
                web_sys::css::escape(&key)
            ))? {
                node.set_attribute("open", "")?;
            }
        }
        if let Some(key) = key
            && let Some(node) = self.detail.query_selector(&format!(
                r#"[data-focus-key="{}"]"#,
                web_sys::css::escape(&key)
            ))?
            && let Ok(node) = node.dyn_into::<HtmlElement>()
        {
            focus(&node);
        }
        self.detail.set_scroll_top(top);
        self.detail.set_scroll_left(left);
        Ok(())
    }

    fn reference_selected(&self) -> Result<(), JsValue> {
        let markup = self.markup();
        let message = {
            let state = self.state.borrow();
            let (Some(observation), Some(receipt)) = (&state.observation, state.selected()) else {
                return Ok(());
            };
            let before = receipt.raw["beforeDigest"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| markup.t("无（观察基线）", &[]));
            markup.t(
                "[数学变化记录 · 历史观察，未重新执行 Lean]\nWeb 研究：{0}\nSolver 研究：{1}\n记录时间：{2}\n{3}\n变化前快照：{4}\n变化后快照：{5}\n依据观察 #{6} · {7}",
                &[
                    &observation.web_run_id, &observation.solver_run_id, &iso_time(receipt.at),
                    &receipt.summary, &before, receipt.raw["afterDigest"].as_str().unwrap_or_default(),
                    &observation.sequence.to_string(), &observation.state_digest,
                ],
            )
        };
        let added = self
            .append_reference
            .call1(&JsValue::UNDEFINED, &message.into())?
            .as_bool()
            == Some(true);
        let status = if added {
            "所选变化的身份与摘要已加入本地指导草稿，尚未发送。"
        } else {
            "指导草稿长度不足以容纳完整引用，未加入；请缩短草稿后重试。"
        };
        set_text(&self.status, &markup.t(status, &[]));
        Ok(())
    }

    fn download_selected(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let (Some(observation), Some(receipt)) = (&state.observation, state.selected()) else {
            return Ok(());
        };
        let name = format!(
            "theoremos-{}-mathematical-change-{}.json",
            observation.web_run_id, receipt.at
        );
        let mut raw = serde_json::to_string_pretty(&observation.evidence(receipt))
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        raw.push('\n');
        download_archive_text(&name, &raw, "application/json")?;
        set_text(
            &self.status,
            &self.markup().t(
                "已导出所选原始记录及观察归属；保留窗口范围随文件保存。",
                &[],
            ),
        );
        Ok(())
    }
}

fn node<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .and_then(|node| node.dyn_into().ok())
        .ok_or_else(|| {
            js_sys::Error::new(&format!("Missing mathematical changes node: {selector}")).into()
        })
}

fn set_text(node: &Element, value: &str) {
    if node.text_content().as_deref() != Some(value) {
        node.set_text_content(Some(value));
    }
}

fn replace_markup(node: &Element, current: &RefCell<String>, next: String) {
    let mut current = current.borrow_mut();
    if *current != next {
        node.set_inner_html(&next);
        *current = next;
    }
}

fn focus(node: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = node.focus_with_options(&options);
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        web_sys::console::error_1(&error);
    }
}
