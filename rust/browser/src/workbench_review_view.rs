use crate::{browser::Listener, browser_translate::translated, markup_text::escape_html as escape};
use js_sys::{Function, JsString};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, Event, FocusOptions, HtmlElement, HtmlInputElement, HtmlSelectElement,
    ScrollIntoViewOptions, ScrollLogicalPosition,
};

const STATES: [(&str, &str); 7] = [
    ("pending", "等待回译"),
    ("translating", "独立回译中"),
    ("translated", "回译完成，等待比较"),
    ("reviewing", "声明比较中"),
    ("accepted", "审阅接受"),
    ("changes_requested", "请求修改"),
    ("superseded", "已被替代"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    web_run_id: String,
    solver_run_id: String,
    sequence: u64,
    observed_at: String,
    state_digest: String,
    evidence: String,
    acceptance: String,
    statement_reviews: Vec<Value>,
    review: Option<Candidate>,
    tasks: Vec<Contract>,
    #[serde(default)]
    history: Vec<Contract>,
}

#[derive(Deserialize)]
struct Contract {
    id: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskReference {
    task_id: String,
    task_digest: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Statement {
    id: Option<String>,
    task_id: String,
    version: String,
    status: String,
    snapshot_digest: Option<String>,
    environment_digest: Option<String>,
    commit: Option<String>,
    worker_id: Option<String>,
    assignment_id: Option<String>,
    intended_statement: String,
    lean_statement: String,
    premises: Option<Value>,
    translation: Option<Value>,
    dependencies: Option<Vec<TaskReference>>,
    summary: Option<String>,
}

impl Statement {
    fn key(&self) -> String {
        json!([
            self.id,
            self.task_id,
            self.version,
            self.snapshot_digest,
            self.environment_digest,
            self.commit
        ])
        .to_string()
    }

    fn binding(&self) -> Value {
        let mut value =
            json!({"taskId": self.task_id, "version": self.version, "status": self.status});
        for (key, value_to_insert) in [
            ("id", &self.id),
            ("snapshotDigest", &self.snapshot_digest),
            ("environmentDigest", &self.environment_digest),
            ("commit", &self.commit),
        ] {
            if let Some(text) = value_to_insert {
                value[key] = json!(text);
            }
        }
        add_excerpt(&mut value, self.summary.as_deref());
        value
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    commit: String,
    source_digest: String,
    status: String,
    worker_id: Option<String>,
    assignment_id: Option<String>,
    summary: Option<String>,
}

impl Candidate {
    fn binding(&self) -> Value {
        let mut value = json!({"commit": self.commit, "sourceDigest": self.source_digest, "status": self.status});
        if let Some(id) = &self.assignment_id {
            value["assignmentId"] = json!(id);
        }
        add_excerpt(&mut value, self.summary.as_deref());
        value
    }
}

fn add_excerpt(value: &mut Value, summary: Option<&str>) {
    if let Some(summary) = summary {
        value["summaryExcerpt"] = json!(String::from_utf16_lossy(
            &summary.encode_utf16().take(180).collect::<Vec<_>>()
        ));
    }
}

impl Observation {
    fn historical(&self, id: &str, version: &str) -> Option<bool> {
        if version.is_empty() {
            return None;
        }
        let contains = |tasks: &[Contract]| {
            tasks
                .iter()
                .any(|task| task.id == id && task.version == version)
        };
        if contains(&self.tasks) {
            Some(false)
        } else {
            contains(&self.history).then_some(true)
        }
    }

    fn provenance(&self, review: Value) -> String {
        pretty(&json!({
            "webRunId": self.web_run_id,
            "solverRunId": self.solver_run_id,
            "observationRef": {"sequence": self.sequence, "stateDigest": self.state_digest},
            "observedAt": self.observed_at,
            "evidence": self.evidence,
            "acceptance": self.acceptance,
            "review": review,
        }))
    }
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).expect("JSON values serialize as JSON")
}

struct SavedReview {
    review: Statement,
    key: String,
    search: JsString,
}

#[derive(Default)]
struct RunResult {
    status: String,
    verdict: Option<String>,
    description: String,
}

struct Reading {
    element: Element,
    identity: String,
    rows: HashMap<String, (Row, Element)>,
}

#[derive(PartialEq)]
struct Row {
    html: String,
    text: Vec<String>,
}

impl Row {
    fn markup(html: String) -> Self {
        Self {
            html,
            text: Vec::new(),
        }
    }

    fn code(key: &str, text: String) -> Self {
        Self {
            html: code(key),
            text: vec![text],
        }
    }

    fn expandable(title: &str, key: &str, text: String) -> Self {
        Self {
            html: format!(
                r#"<details class="collab-detail" data-detail-key="{}"><summary>{}</summary>{}</details>"#,
                escape(key),
                escape(title),
                code(key),
            ),
            text: vec![text],
        }
    }
}

fn code(key: &str) -> String {
    let key = escape(key);
    format!(
        r#"<pre class="collab-code" tabindex="0" data-review-text-key="{key}" data-focus-key="review-text-{key}"></pre>"#
    )
}

fn active_focus(container: &Element) -> Option<(Element, String)> {
    let active = container.owner_document()?.active_element()?;
    if !container.contains(Some(&active)) {
        return None;
    }
    let key = active.get_attribute("data-focus-key")?;
    Some((active, key))
}

fn restore_focus(container: &Element, focus: Option<(Element, String)>) {
    if let Some((before, key)) = focus
        && !before.is_connected()
        && let Some(after) = optional_element(
            container,
            &format!(r#"[data-focus-key="{}"]"#, web_sys::css::escape(&key)),
        )
        .and_then(|element| element.dyn_into::<HtmlElement>().ok())
    {
        focus_element(&after);
    }
}

fn focus_element(element: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = element.focus_with_options(&options);
}

fn optional_element(root: &Element, selector: &str) -> Option<Element> {
    root.query_selector(selector).ok().flatten()
}

impl Reading {
    fn new(element: Element) -> Self {
        Self {
            element,
            identity: String::new(),
            rows: HashMap::new(),
        }
    }

    fn show(&mut self, identity: &str, rows: Vec<(String, Row)>) -> Result<(), JsValue> {
        let same_identity = self.identity == identity;
        let left = self.element.scroll_left();
        let top = self.element.scroll_top();
        let focus = active_focus(&self.element);
        let document = self
            .element
            .owner_document()
            .ok_or_else(|| error("Review document is unavailable"))?;
        let mut old = std::mem::take(&mut self.rows);
        if !same_identity {
            self.element.set_text_content(None);
            old.clear();
            self.identity = identity.to_owned();
        }
        let keys: HashSet<_> = rows.iter().map(|(key, _)| key.as_str()).collect();
        old.retain(|key, (_, node)| {
            let keep = keys.contains(key.as_str());
            if !keep {
                node.remove();
            }
            keep
        });
        let mut position = self.element.first_element_child();
        for (key, row) in rows {
            let previous = old.remove(&key);
            let node = match previous {
                Some((cached, ref node)) if cached == row => node.clone(),
                previous => {
                    let temp = document.create_element("div")?;
                    temp.set_inner_html(&row.html);
                    let node = temp
                        .first_element_child()
                        .ok_or_else(|| error("Missing review row"))?;
                    let blocks = node.query_selector_all("[data-review-text-key]")?;
                    if node.has_attribute("data-review-text-key") {
                        node.set_text_content(row.text.first().map(String::as_str));
                    } else {
                        for (index, text) in row.text.iter().enumerate() {
                            if let Some(block) = blocks.item(index as u32) {
                                block.set_text_content(Some(text));
                            }
                        }
                    }
                    if let Some((_, before)) = previous {
                        if before.has_attribute("open")
                            && before.get_attribute("data-detail-key")
                                == node.get_attribute("data-detail-key")
                        {
                            node.set_attribute("open", "")?;
                        }
                        if position.as_ref() == Some(&before) {
                            position = before.next_element_sibling();
                        }
                        before.remove();
                    }
                    node
                }
            };
            if position.as_ref() != Some(&node) {
                self.element.insert_before(&node, position.as_deref())?;
            }
            position = node.next_element_sibling();
            self.rows.insert(key, (row, node));
        }
        if same_identity {
            restore_focus(&self.element, focus);
            self.element.set_scroll_top(top);
            self.element.set_scroll_left(left);
        } else {
            self.element.set_scroll_top(0);
            self.element.set_scroll_left(0);
        }
        Ok(())
    }
}

fn error(text: &str) -> JsValue {
    js_sys::Error::new(text).into()
}

fn child<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| error(&format!("Missing review view element {selector}")))?
        .dyn_into::<T>()
        .map_err(|_| error(&format!("Invalid review view element {selector}")))
}

struct ReviewView {
    root: HtmlElement,
    heading: HtmlElement,
    task: HtmlSelectElement,
    status: HtmlSelectElement,
    query: HtmlInputElement,
    count: Element,
    list: RefCell<Reading>,
    detail: RefCell<Reading>,
    selected_status: Element,
    reference: Element,
    message: Element,
    candidate_status: Element,
    candidate: RefCell<Reading>,
    verdict: Element,
    description: Element,
    translate: Function,
    localize: Function,
    append: Function,
    state: RefCell<State>,
}

#[derive(Default)]
struct State {
    observation: Option<Observation>,
    reviews: Vec<SavedReview>,
    result: RunResult,
    selected: String,
    current_task: String,
    task_options: Vec<String>,
}

impl State {
    fn filtered(&self, status: &str, query: &str) -> Vec<&SavedReview> {
        let terms = String::from(JsString::from(query.trim()).to_locale_lower_case(None));
        self.reviews
            .iter()
            .filter(|item| {
                (self.current_task.is_empty() || item.review.task_id == self.current_task)
                    && (status.is_empty() || item.review.status == status)
                    && (terms.is_empty() || item.search.includes(&terms, 0))
            })
            .collect()
    }

    fn selected(&self) -> Option<&SavedReview> {
        let mut matches = self.reviews.iter().filter(|item| item.key == self.selected);
        let item = matches.next()?;
        matches.next().is_none().then_some(item)
    }
}

#[wasm_bindgen]
pub struct WorkbenchReviewView {
    view: Rc<ReviewView>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchReviewView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        run_id: &str,
        translate: Function,
        localize: Function,
        append: Function,
    ) -> Result<Self, JsValue> {
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or_else(|| error("Review document is unavailable"))?;
        let root: HtmlElement = document.create_element("section")?.dyn_into()?;
        root.set_class_name("collab-reviews");
        let t = |key| escape(&translated(&translate, key, &[]));
        let run_id = escape(run_id);
        let statuses = STATES
            .iter()
            .map(|(value, label)| format!(r#"<option value="{value}">{}</option>"#, t(label)))
            .collect::<String>();
        root.set_inner_html(&format!(
            r#"<div class="collab-section-heading">
              <h3 tabindex="-1" data-review-heading>{heading}</h3>
              <span class="collab-help" data-review-count></span>
            </div>
            <div class="collab-review-verdicts">
              <article>
                <p class="collab-help" data-review-candidate-status role="status"></p>
                <div data-review-candidate></div>
              </article>
              <article data-review-acceptance>
                <h4>{acceptance}</h4>
                <strong class="collab-review-verdict"></strong>
                <p></p>
                <p class="collab-help">{separation}</p>
              </article>
            </div>
            <div class="collab-review-statements"><h4>{statements}</h4><p class="collab-help">{context}</p></div>
            <div class="collab-review-filters">
              <label for="review-task-{run_id}">{task}<select id="review-task-{run_id}" data-review-task></select></label>
              <label for="review-status-{run_id}">{status}<select id="review-status-{run_id}" data-review-status>
                <option value="">{all_status}</option>{statuses}
              </select></label>
              <label for="review-query-{run_id}">{search}<input id="review-query-{run_id}" data-review-query type="search" placeholder="{placeholder}"></label>
              <button type="button" class="button" data-review-clear>{clear}</button>
            </div>
            <div class="collab-review-layout">
              <div class="collab-review-list" data-review-list tabindex="0" aria-label="{list}"></div>
              <div class="collab-review-detail" data-review-detail></div>
            </div>
            <p class="collab-help" data-review-selected-status role="status"></p>
            <div class="collab-review-actions">
              <button type="button" class="button" data-review-reference>{reference}</button>
              <p class="collab-help" data-review-status-message role="status"></p>
            </div>"#,
            heading = t("原意与 Lean"),
            acceptance = t("完整原题 · 独立验收"),
            separation = t("声明审阅与候选 Reviewer 接受均不替代完整原题的独立 Lean 验收。此处沿用运行的最终验收结果。"),
            statements = t("声明与原意对照"),
            context = t("独立回译后比较原意与形式声明。审阅可在声明快照不变时复用到新任务版本；接受结论本身不表示重新审阅。"),
            task = t("任务"),
            status = t("审阅状态"),
            all_status = t("全部状态"),
            search = t("检索"),
            placeholder = t("搜索声明、回译或审阅身份"),
            clear = t("清除筛选"),
            list = t("本次观察的声明审阅"),
            reference = t("加入指导草稿"),
        ));
        let acceptance: Element = child(&root, "[data-review-acceptance]")?;
        let review = Rc::new(ReviewView {
            heading: child(&root, "[data-review-heading]")?,
            task: child(&root, "[data-review-task]")?,
            status: child(&root, "[data-review-status]")?,
            query: child(&root, "[data-review-query]")?,
            count: child(&root, "[data-review-count]")?,
            list: RefCell::new(Reading::new(child(&root, "[data-review-list]")?)),
            detail: RefCell::new(Reading::new(child(&root, "[data-review-detail]")?)),
            selected_status: child(&root, "[data-review-selected-status]")?,
            reference: child(&root, "[data-review-reference]")?,
            message: child(&root, "[data-review-status-message]")?,
            candidate_status: child(&root, "[data-review-candidate-status]")?,
            candidate: RefCell::new(Reading::new(child(&root, "[data-review-candidate]")?)),
            verdict: child(&acceptance, "strong")?,
            description: child(&acceptance, "p")?,
            root,
            translate,
            localize,
            append,
            state: RefCell::new(State::default()),
        });
        review.render()?;
        let input = delegate(&review, "input", |view, event| {
            if event
                .target()
                .is_some_and(|target| target == *view.query.as_ref())
            {
                view.filter()?;
            }
            Ok(())
        })?;
        let change = delegate(&review, "change", |view, event| {
            let Some(target) = event.target() else {
                return Ok(());
            };
            if target == *view.task.as_ref() {
                view.state.borrow_mut().current_task = view.task.value();
                view.filter()?;
            } else if target == *view.status.as_ref() {
                view.filter()?;
            }
            Ok(())
        })?;
        let click = delegate(&review, "click", |view, event| {
            let Some(target) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
            else {
                return Ok(());
            };
            if target.closest("[data-review-clear]")?.is_some() {
                view.reset_filters("");
                view.filter()?;
            } else if let Some(button) = target.closest("[data-review-key]")? {
                view.state.borrow_mut().selected =
                    button.get_attribute("data-review-key").unwrap_or_default();
                view.render()?;
            } else if target.closest("[data-review-reference]")?.is_some() {
                view.reference(false);
            } else if target
                .closest("[data-review-candidate-reference]")?
                .is_some()
            {
                view.reference(true);
            }
            Ok(())
        })?;
        Ok(Self {
            view: review,
            _listeners: vec![input, change, click],
        })
    }

    #[wasm_bindgen(getter)]
    pub fn element(&self) -> HtmlElement {
        self.view.root.clone()
    }
}

#[wasm_bindgen]
impl WorkbenchReviewView {
    pub fn update(
        &self,
        observation: &str,
        status: &str,
        verdict: Option<String>,
        description: &str,
    ) -> Result<(), JsValue> {
        let mut next: Observation =
            serde_json::from_str(observation).map_err(|reason| error(&reason.to_string()))?;
        let mut state = self.view.state.borrow_mut();
        if state
            .observation
            .as_ref()
            .is_some_and(|old| old.sequence > next.sequence)
        {
            return Ok(());
        }
        let mut reviews = Vec::with_capacity(next.statement_reviews.len());
        for value in std::mem::take(&mut next.statement_reviews) {
            let search = JsString::from(value.to_string()).to_locale_lower_case(None);
            let review: Statement =
                serde_json::from_value(value).map_err(|reason| error(&reason.to_string()))?;
            reviews.push(SavedReview {
                key: review.key(),
                review,
                search,
            });
        }
        let mut tasks = reviews
            .iter()
            .map(|item| item.review.task_id.clone())
            .collect::<Vec<_>>();
        if !state.current_task.is_empty() {
            tasks.push(state.current_task.clone());
        }
        tasks.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
        tasks.dedup();
        if state.task_options != tasks {
            state.task_options = tasks;
            self.view.render_task_options(&state);
        }
        state.reviews = reviews;
        state.observation = Some(next);
        state.result = RunResult {
            status: status.to_owned(),
            verdict,
            description: description.to_owned(),
        };
        if state.selected.is_empty() {
            state.selected = state
                .filtered(&self.view.status.value(), &self.view.query.value())
                .first()
                .map(|item| item.key.clone())
                .unwrap_or_default();
        }
        drop(state);
        self.view.render()
    }

    pub fn show_for_task(&self, id: &str) -> Result<(), JsValue> {
        self.view.reset_filters(id);
        self.view.filter()?;
        focus_element(&self.view.heading);
        let options = ScrollIntoViewOptions::new();
        options.set_block(ScrollLogicalPosition::Nearest);
        self.view
            .root
            .scroll_into_view_with_scroll_into_view_options(&options);
        Ok(())
    }
}

fn delegate(
    view: &Rc<ReviewView>,
    event_type: &'static str,
    action: impl Fn(&ReviewView, Event) -> Result<(), JsValue> + 'static,
) -> Result<Listener, JsValue> {
    let view = view.clone();
    Listener::new(view.root.clone().into(), event_type, move |event| {
        if let Err(reason) = action(&view, event) {
            web_sys::console::error_1(&reason);
        }
    })
}

fn help(value: &str) -> String {
    format!(r#"<p class="collab-help">{}</p>"#, escape(value))
}

fn row(key: &str, markup: String) -> (String, Row) {
    (key.into(), Row::markup(markup))
}

fn heading(level: u8, title: &str) -> String {
    format!("<h{level}>{}</h{level}>", escape(title))
}

impl ReviewView {
    fn t(&self, key: &str, values: &[&str]) -> String {
        translated(&self.translate, key, values)
    }

    fn localize(&self, value: &str) -> String {
        self.localize
            .call1(&JsValue::UNDEFINED, &JsValue::from_str(value))
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| value.to_owned())
    }

    fn status_label(&self, status: &str) -> String {
        STATES
            .iter()
            .find(|(value, _)| *value == status)
            .map_or_else(|| status.to_owned(), |(_, label)| self.t(label, &[]))
    }

    fn reset_filters(&self, task: &str) {
        let mut state = self.state.borrow_mut();
        state.current_task = task.to_owned();
        if !task.is_empty() && !state.task_options.iter().any(|value| value == task) {
            state.task_options.push(task.to_owned());
            self.render_task_options(&state);
        }
        self.task.set_value(task);
        self.status.set_value("");
        self.query.set_value("");
    }

    fn filter(&self) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        let choices = state.filtered(&self.status.value(), &self.query.value());
        if !choices.iter().any(|item| item.key == state.selected) {
            state.selected = choices
                .first()
                .map(|item| item.key.clone())
                .unwrap_or_default();
        }
        drop(state);
        self.render()?;
        self.list.borrow().element.set_scroll_top(0);
        Ok(())
    }

    fn render_task_options(&self, state: &State) {
        let mut html = format!(
            r#"<option value="">{}</option>"#,
            escape(&self.t("全部任务", &[]))
        );
        for task in &state.task_options {
            let task = escape(task);
            let _ = write!(html, r#"<option value="{task}">{task}</option>"#);
        }
        self.task.set_inner_html(&html);
        self.task.set_value(&state.current_task);
    }

    fn render(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        if self.task.options().length() == 0 {
            self.render_task_options(&state);
        }
        let choices = state.filtered(&self.status.value(), &self.query.value());
        self.count.set_text_content(Some(&self.t(
            "{0} / {1} 条声明审阅",
            &[&choices.len().to_string(), &state.reviews.len().to_string()],
        )));
        self.list
            .borrow_mut()
            .show("list", self.choices(&state, &choices))?;
        let detail = match (state.selected(), state.observation.as_ref()) {
            (Some(item), Some(observation)) => {
                self.selected_status
                    .set_text_content(Some(&self.selection_status(&item.review)));
                self.reference.remove_attribute("disabled")?;
                self.details(item, observation)
            }
            _ => {
                self.selected_status.set_text_content(None);
                self.reference.set_attribute("disabled", "")?;
                let label = if state.selected.is_empty() {
                    "选择一份声明审阅，查看原意、形式声明与回译。"
                } else {
                    "所选审阅身份已不在本次观察中，或旧记录身份不足以区分；未切换到其他记录。"
                };
                vec![row("unselected", help(&self.t(label, &[])))]
            }
        };
        self.detail.borrow_mut().show(&state.selected, detail)?;
        self.render_candidate(
            state
                .observation
                .as_ref()
                .and_then(|item| item.review.as_ref()),
        )?;
        self.render_result(&state.result)
    }

    fn choices(&self, state: &State, choices: &[&SavedReview]) -> Vec<(String, Row)> {
        if choices.is_empty() {
            let label = if !state.current_task.is_empty()
                && !state
                    .reviews
                    .iter()
                    .any(|item| item.review.task_id == state.current_task)
            {
                self.t("任务 {0} 尚无已保存的声明审阅。", &[&state.current_task])
            } else if !state.reviews.is_empty() {
                self.t("没有匹配的声明审阅", &[])
            } else {
                self.t("本次观察尚无声明审阅记录；无法据此判断是否需要审阅。", &[])
            };
            return vec![row("empty", help(&label))];
        }
        let mut occurrences = HashMap::new();
        choices.iter().map(|item| {
            let review = &item.review;
            let occurrence = occurrences.entry(&item.key).or_insert(0);
            let row_key = format!("{}#{occurrence}", item.key);
            *occurrence += 1;
            let key = escape(&item.key);
            let selected = state.selected == item.key;
            let status = escape(&self.status_label(&review.status));
            let history = state.observation.as_ref().and_then(|obs| obs.historical(&review.task_id, &review.version));
            let suffix = if history == Some(true) { escape(&self.t(" · 历史合同", &[])) } else { String::new() };
            let id = review.id.as_deref().filter(|id| !id.is_empty())
                .map(|id| format!(r#" data-review-id="{}""#, escape(id))).unwrap_or_default();
            let summary = self.summary(review.summary.as_deref(), "尚无审阅结论");
            (row_key, Row::markup(format!(
                r#"<button type="button" class="collab-review-choice{}" data-review-key="{key}"{id} data-focus-key="review-{key}" aria-pressed="{selected}"><span>{status}{suffix}</span><strong>{}</strong><code>{}</code><small>{}</small></button>"#,
                if selected { " selected" } else { "" }, escape(&review.task_id), escape(&review.version), escape(&summary),
            )))
        }).collect()
    }

    fn selection_status(&self, review: &Statement) -> String {
        let note = match review.status.as_str() {
            "superseded" => self.t("此审阅已被替代，保留供追溯。", &[]),
            "accepted" => self.t(
                "已接受的是此声明快照；新任务版本只有在原意和形式声明快照不变时才能沿用审阅。",
                &[],
            ),
            "changes_requested" => self.t("此记录请求修改；具体原因见保存的摘要。", &[]),
            "pending" | "translating" | "translated" | "reviewing" => {
                let old_summary = if review
                    .summary
                    .as_ref()
                    .is_some_and(|summary| !summary.is_empty())
                {
                    self.t("恢复后可能保留先前摘要。", &[])
                } else {
                    String::new()
                };
                self.t("当前状态尚未接受审阅。{0}", &[&old_summary])
            }
            _ => self.t("回译保存后仍需完成声明比较。", &[]),
        };
        self.t(
            "所选声明审阅状态：{0}。{1} 完整原题以独立验收为准。",
            &[&self.status_label(&review.status), &note],
        )
    }

    fn task_link(
        &self,
        observation: &Observation,
        id: &str,
        version: Option<&str>,
        key: &str,
    ) -> String {
        let version = version.filter(|value| !value.is_empty());
        let rendered = match version.and_then(|version| observation.historical(id, version)) {
            Some(historical) => format!(
                r#"<button type="button" class="text-button collab-reference" data-collab-task="{}" data-task-version="{}" data-focus-key="review-task-{}">{} · {} →</button>"#,
                escape(id),
                escape(version.unwrap_or_default()),
                escape(key),
                escape(id),
                escape(&self.t(
                    if historical {
                        "历史合同"
                    } else {
                        "任务合同"
                    },
                    &[]
                )),
            ),
            None => format!(
                "<span>{} · {}</span>",
                escape(id),
                escape(&self.t(
                    if version.is_some() {
                        "合同未保留"
                    } else {
                        "版本未记录"
                    },
                    &[]
                ))
            ),
        };
        let version = version.map_or_else(|| self.t("未记录", &[]), str::to_owned);
        format!(
            r#"<div class="collab-review-task-ref">{rendered}<code>{}</code></div>"#,
            escape(&version)
        )
    }

    fn summary(&self, summary: Option<&str>, missing: &str) -> String {
        summary
            .filter(|summary| !summary.is_empty())
            .map_or_else(|| self.t(missing, &[]), |summary| self.localize(summary))
    }

    fn facts<'a>(&self, facts: impl IntoIterator<Item = (&'a str, Option<&'a str>)>) -> String {
        let mut html = String::from(r#"<dl class="collab-facts">"#);
        let missing = self.t("未记录", &[]);
        for (key, value) in facts {
            let _ = write!(
                html,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                escape(&self.t(key, &[])),
                escape(value.unwrap_or(&missing))
            );
        }
        html.push_str("</dl>");
        html
    }

    fn details(&self, item: &SavedReview, observation: &Observation) -> Vec<(String, Row)> {
        let key = &item.key;
        let review = &item.review;
        let t = |label| self.t(label, &[]);
        let key_for = |suffix| format!("{key}-{suffix}");
        let mut rows = vec![
            row("title", heading(4, &review.task_id)),
            row(
                "task",
                self.task_link(observation, &review.task_id, Some(&review.version), key),
            ),
        ];
        if [
            &review.id,
            &review.snapshot_digest,
            &review.environment_digest,
            &review.commit,
        ]
        .iter()
        .any(|field| field.as_ref().is_none_or(|value| value.is_empty()))
        {
            rows.push(row(
                "identity-notice",
                format!(
                    r#"<p class="collab-notice">{}</p>"#,
                    escape(&t("旧记录未保存完整审阅身份，缺失字段保持未知。")),
                ),
            ));
        }
        rows.push((
            "comparison".into(),
            Row {
                html: format!(
                    r#"<div class="collab-review-comparison"><div>{}{}</div><div>{}{}</div></div>"#,
                    heading(5, &t("原始数学意图")),
                    code(&key_for("intent")),
                    heading(5, &t("Lean 形式声明")),
                    code(&key_for("lean")),
                ),
                text: vec![
                    review.intended_statement.clone(),
                    review.lean_statement.clone(),
                ],
            },
        ));
        let missing = || t("未记录");
        rows.push((
            "premises".into(),
            Row::expandable(
                &t("审阅前提"),
                &key_for("premises"),
                review.premises.as_ref().map_or_else(missing, raw_text),
            ),
        ));
        rows.push(row("translation-title", heading(5, &t("独立回译"))));
        match review.translation.as_ref() {
            Some(value) if value.get("mathematics").is_some() => {
                rows.push((
                    "translation".into(),
                    Row::code(&key_for("translation"), raw_text(&value["mathematics"])),
                ));
                for (suffix, field, title) in [
                    ("assumptions", "assumptions", "回译中的假设"),
                    ("definitions", "definitions", "回译中的定义"),
                    ("translation-refs", "evidenceRefs", "回译原始引用"),
                ] {
                    rows.push((
                        suffix.into(),
                        Row::expandable(
                            &t(title),
                            &key_for(suffix),
                            value
                                .get(field)
                                .filter(|value| !value.is_null())
                                .map_or_else(missing, raw_text),
                        ),
                    ));
                }
                rows.push(row(
                    "translation-note",
                    help(&t("引用按回译原文保存，未据此关联检查回执。")),
                ));
            }
            Some(value) => {
                rows.push((
                    "translation".into(),
                    Row::code(&key_for("translation"), raw_text(value)),
                ));
                rows.push(row(
                    "translation-note",
                    help(&t("旧记录未提供结构化回译，按原文展示。")),
                ));
            }
            None => rows.push(row("translation-empty", help(&t("尚无已保存的独立回译。")))),
        }
        rows.push(row("summary-title", heading(5, &t("保存的审阅摘要"))));
        rows.push((
            "summary".into(),
            Row::code(
                &key_for("summary"),
                self.summary(review.summary.as_deref(), "尚无摘要"),
            ),
        ));
        let dependencies = match review.dependencies.as_deref() {
            None => help(&missing()),
            Some([]) => help(&t("记录中无依赖")),
            Some(dependencies) => dependencies
                .iter()
                .enumerate()
                .map(|(index, task)| {
                    self.task_link(
                        observation,
                        &task.task_id,
                        task.task_digest.as_deref(),
                        &format!("{key}-dependency-{index}"),
                    )
                })
                .collect(),
        };
        rows.push(row("identity", format!(
            r#"<details class="collab-detail" data-detail-key="{}"><summary>{}</summary>{}{}{}{dependencies}</details>"#,
            escape(&key_for("identity")), escape(&t("审阅身份")),
            self.facts([
                ("审阅 ID", review.id.as_deref()),
                ("声明快照摘要", review.snapshot_digest.as_deref()),
                ("快照 commit", review.commit.as_deref()),
                ("审阅环境摘要", review.environment_digest.as_deref()),
                ("执行 Agent", review.worker_id.as_deref()),
                ("分配 ID", review.assignment_id.as_deref()),
            ]),
            help(&t("声明快照供语义一致性审阅；其摘要不用于关联普通证明源码或 Lean 检查。快照 commit 表示采集来源，不要求与复用后的集成提交相同。")),
            heading(5, &t("固定版本依赖")),
        )));
        rows
    }

    fn render_candidate(&self, candidate: Option<&Candidate>) -> Result<(), JsValue> {
        let t = |label| self.t(label, &[]);
        let mut rows = vec![row("title", heading(4, &t("最近记录的候选审阅")))];
        let Some(candidate) = candidate else {
            rows.push(row("empty", help(&t("本次观察尚无候选审阅记录。"))));
            self.candidate_status.set_text_content(None);
            return self.candidate.borrow_mut().show("", rows);
        };
        let key = json!([candidate.commit, candidate.source_digest]).to_string();
        let status = match candidate.status.as_str() {
            "pending" => t("等待候选审阅"),
            "running" => t("候选审阅中"),
            "accepted" => t("审阅接受"),
            "changes_requested" => t("请求修改"),
            value => value.to_owned(),
        };
        let context = if matches!(candidate.status.as_str(), "pending" | "running")
            && candidate
                .summary
                .as_ref()
                .is_some_and(|value| !value.is_empty())
        {
            t("当前状态尚未接受审阅；恢复后可能保留先前摘要。")
        } else {
            String::new()
        };
        self.candidate_status.set_text_content(Some(&self.t(
            "{0}。{1} 固定到记录中的候选 commit 与源码摘要；不表示当前源码已验收。",
            &[&status, &context],
        )));
        rows.push(row("summary-title", heading(5, &t("保存的审阅摘要"))));
        rows.push((
            "summary".into(),
            Row::code(
                &format!("{key}-candidate-summary"),
                self.summary(candidate.summary.as_deref(), "尚无候选审阅摘要"),
            ),
        ));
        rows.push(row("identity", format!(
            r#"<details class="collab-detail" data-detail-key="{}-candidate-identity"><summary>{}</summary>{}</details>"#,
            escape(&key), escape(&t("候选身份与分配")),
            self.facts([
                ("候选 commit", Some(candidate.commit.as_str())),
                ("候选源码摘要", Some(candidate.source_digest.as_str())),
                ("执行 Agent", candidate.worker_id.as_deref()),
                ("分配 ID", candidate.assignment_id.as_deref()),
            ]),
        )));
        rows.push(row("reference", format!(
            r#"<button type="button" class="button" data-review-candidate-reference data-focus-key="review-candidate-reference">{}</button>"#,
            escape(&t("候选审阅加入指导草稿")),
        )));
        self.candidate.borrow_mut().show(&key, rows)
    }

    fn render_result(&self, result: &RunResult) -> Result<(), JsValue> {
        let (label, suffix) = match (result.status.as_str(), result.verdict.as_deref()) {
            ("completed", Some("evaluated_passed")) => ("验收通过", " collab-accepted"),
            (_, Some("evaluated_failed" | "evaluated_rejected")) => {
                ("验收未通过", " collab-rejected")
            }
            ("" | "queued" | "running", _) => ("尚未验收通过", ""),
            _ => ("没有验收结果", ""),
        };
        self.verdict
            .set_class_name(&format!("collab-review-verdict{suffix}"));
        self.verdict.set_text_content(Some(&self.t(label, &[])));
        let description = if result.status.is_empty() {
            self.t("等待运行结果。", &[])
        } else {
            result.description.clone()
        };
        self.description.set_text_content(Some(&description));
        Ok(())
    }

    fn reference(&self, candidate: bool) {
        let (kind, label, provenance) = {
            let state = self.state.borrow();
            let Some(observation) = state.observation.as_ref() else {
                return;
            };
            if candidate {
                let Some(review) = observation.review.as_ref() else {
                    return;
                };
                (
                    "候选审阅",
                    "固定候选审阅引用（结论只属于所列 commit 与源码摘要，完整原题以独立验收为准）\n{0}",
                    observation.provenance(review.binding()),
                )
            } else {
                let Some(item) = state.selected() else { return };
                (
                    "声明审阅",
                    "声明审阅引用（记录材料，完整原题以独立验收为准）\n{0}",
                    observation.provenance(item.review.binding()),
                )
            }
        };
        let reference = self.t(label, &[&provenance]);
        let added = self
            .append
            .call1(&JsValue::UNDEFINED, &JsValue::from_str(&reference))
            .ok()
            .and_then(|result| result.as_bool())
            .unwrap_or(false);
        let notice = if added {
            self.t("{0}已加入本地指导草稿，尚未发送。", &[&self.t(kind, &[])])
        } else {
            self.t(
                "指导草稿长度不足以容纳完整引用，未加入；请缩短草稿后重试。",
                &[],
            )
        };
        self.message.set_text_content(Some(&notice));
    }
}

fn raw_text(value: &Value) -> String {
    value.as_str().map_or_else(|| pretty(value), str::to_owned)
}
