use crate::{
    browser::Listener,
    markup_text::{escape_html as escape, text},
};
use js_sys::{Function, JSON, Object, Promise, Reflect, encode_uri_component};
use serde::Deserialize;
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, Event, FocusOptions, HtmlElement, HtmlInputElement, MouseEvent,
    ScrollIntoViewOptions, ScrollLogicalPosition, Url, UrlSearchParams, Window,
};

const KINDS: [(&str, &str, &str); 8] = [
    ("problem", "题目", "Problems"),
    ("conversation", "对话", "Conversations"),
    ("lemma", "定理与引理", "Theorems and lemmas"),
    ("route", "研究路线", "Routes"),
    ("library", "数学库", "Library"),
    (
        "history",
        "历史推导与检查",
        "Historical reasoning and checks",
    ),
    ("decision", "讨论与评审", "Discussions and reviews"),
    ("stage", "阶段结论", "Stage conclusions"),
];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    id: String,
    kind: String,
    title: String,
    excerpt: String,
    href: String,
    context: String,
    updated_at: String,
    version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Results {
    items: Vec<Hit>,
    total: u64,
    counts: HashMap<String, u64>,
    next_offset: Option<u32>,
}

#[derive(Deserialize)]
struct Saved {
    item: Lemma,
}

#[derive(Deserialize)]
struct Lemma {
    name: String,
    description: String,
    #[serde(rename = "type")]
    signature: String,
    declaration: String,
}

struct Search {
    window: Window,
    root: Element,
    english: bool,
    request: Function,
    mount: Function,
    stamp: Function,
    query: String,
    kind: String,
    offset: u32,
    result_url: String,
    results: Option<Results>,
    query_read: Option<AbortController>,
    record_read: Option<AbortController>,
}

#[wasm_bindgen]
pub struct WorkspaceSearchPanel {
    state: Rc<RefCell<Search>>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl WorkspaceSearchPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        request: Function,
        mount: Function,
        stamp: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let query = params.get("q").unwrap_or_default();
        let kind = params
            .get("kind")
            .filter(|value| label(english, value).is_some())
            .unwrap_or_default();
        let offset = params
            .get("offset")
            .and_then(|offset| offset.trim().parse::<f64>().ok())
            .filter(|offset| (0.0..=100_000.0).contains(offset) && offset.fract() == 0.0)
            .unwrap_or_default() as u32;
        root.set_inner_html(&shell(english));
        select(&root, "#workspace-query")?
            .dyn_into::<HtmlInputElement>()?
            .set_value(&query);
        let state = Rc::new(RefCell::new(Search {
            window,
            root: root.clone(),
            english,
            request,
            mount,
            stamp,
            query,
            kind,
            offset,
            result_url: String::new(),
            results: None,
            query_read: None,
            record_read: None,
        }));
        let submit = Listener::new(root.clone().into(), "submit", {
            let state = state.clone();
            move |event| {
                event.prevent_default();
                report(submit(&state));
            }
        })?;
        let click = Listener::new(root.into(), "click", {
            let state = state.clone();
            move |event| report(click(&state, &event))
        })?;
        if let Some(record) = params.get("history").filter(|value| !value.is_empty()) {
            let view = state.borrow();
            view.call_mount(
                &select(&view.root, "[data-search-history]")?,
                "history",
                &record,
            )?;
        }
        if let Some(record) = params.get("record").filter(|value| !value.is_empty()) {
            load_record(&state, &record)?;
        }
        refresh(&state)?;
        Ok(Self {
            state,
            _listeners: [submit, click],
        })
    }
}

impl Drop for WorkspaceSearchPanel {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        abort(&mut state.query_read);
        abort(&mut state.record_read);
        let _ = state.unmount(&state.root);
        state.root.set_text_content(None);
    }
}

fn label(english: bool, kind: &str) -> Option<&'static str> {
    KINDS
        .iter()
        .find(|(key, _, _)| *key == kind)
        .map(|(_, zh, en)| text(english, zh, en))
}

fn select(root: &Element, selector: &str) -> Result<Element, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(selector))
}

fn hide(node: &Element, hidden: bool) {
    node.unchecked_ref::<HtmlElement>().set_hidden(hidden);
}

fn abort(read: &mut Option<AbortController>) {
    if let Some(read) = read.take() {
        read.abort();
    }
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

fn submit(state: &Rc<RefCell<Search>>) -> Result<(), JsValue> {
    {
        let mut state = state.borrow_mut();
        let input = select(&state.root, "#workspace-query")?.dyn_into::<HtmlInputElement>()?;
        state.query = input
            .value()
            .trim_matches(crate::rich_prose::whitespace)
            .to_owned();
        state.offset = 0;
        state.update_url("q", &state.query, &["offset", "record", "history"])?;
        abort(&mut state.record_read);
        state.replace("[data-search-record]", "")?;
        state.replace("[data-search-history]", "")?;
    }
    refresh(state)
}

fn click(state: &Rc<RefCell<Search>>, event: &Event) -> Result<(), JsValue> {
    let Some(target) = event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
    else {
        return Ok(());
    };
    if let Some(kind) = target
        .closest("[data-search-kind]")?
        .and_then(|node| node.get_attribute("data-search-kind"))
    {
        {
            let mut state = state.borrow_mut();
            state.kind = kind;
            state.offset = 0;
            state.update_url("kind", &state.kind, &["offset"])?;
        }
        return refresh(state);
    }
    if target.closest("[data-search-retry]")?.is_some() {
        return refresh(state);
    }
    if let Some(button) = target.closest("[data-search-page]")? {
        {
            let mut state = state.borrow_mut();
            state.offset =
                if button.get_attribute("data-search-page").as_deref() == Some("previous") {
                    state.offset.saturating_sub(40)
                } else if let Some(next) = state
                    .results
                    .as_ref()
                    .and_then(|results| results.next_offset)
                {
                    next
                } else {
                    return Ok(());
                };
            let value = (state.offset > 0)
                .then(|| state.offset.to_string())
                .unwrap_or_default();
            state.update_url("offset", &value, &[])?;
        }
        return refresh(state);
    }
    if let Some(hit) = target
        .closest("[data-search-hit]")?
        .and_then(|node| node.get_attribute("data-search-hit"))
        && event.dyn_ref::<MouseEvent>().is_some_and(|mouse| {
            mouse.button() == 0
                && !mouse.ctrl_key()
                && !mouse.meta_key()
                && !mouse.shift_key()
                && !mouse.alt_key()
        })
    {
        let history = state.borrow().window.history()?;
        let next = Object::new();
        let previous = history.state()?;
        if let Some(previous) = previous.dyn_ref::<Object>() {
            Object::assign(&next, previous);
        }
        Reflect::set(&next, &"workspaceSearchHit".into(), &hit.into())?;
        history.replace_state_with_url(&next, "", None)?;
    }
    Ok(())
}

async fn read<T: serde::de::DeserializeOwned>(
    request: Function,
    url: &str,
    signal: &web_sys::AbortSignal,
) -> Result<T, JsValue> {
    let promise = request.call2(&JsValue::UNDEFINED, &url.into(), signal)?;
    let result = JsFuture::from(Promise::resolve(&promise)).await?;
    serde_json::from_str(&String::from(JSON::stringify(&result)?))
        .map_err(|error| JsValue::from_str(&error.to_string()))
}

fn refresh(state: &Rc<RefCell<Search>>) -> Result<(), JsValue> {
    let (request, url, signal) = {
        let mut state = state.borrow_mut();
        abort(&mut state.query_read);
        state.filters()?;
        hide(
            &select(&state.root, "[data-search-prompt]")?,
            !state.query.is_empty(),
        );
        state.set_error(&JsValue::UNDEFINED)?;
        if state.query.is_empty() {
            state.results = None;
            state.render_results()?;
            return Ok(());
        }
        let params = UrlSearchParams::new()?;
        params.set("q", &state.query);
        params.set("kind", &state.kind);
        params.set("offset", &state.offset.to_string());
        let url = format!(
            "/api/research/workspace/search?{}",
            String::from(params.to_string())
        );
        if state.result_url != url {
            state.results = None;
            state.render_results()?;
        }
        hide(
            &select(&state.root, "[data-search-loading]")?,
            state.results.is_some(),
        );
        let controller = AbortController::new()?;
        let signal = controller.signal();
        state.query_read = Some(controller);
        (state.request.clone(), url, signal)
    };
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = read::<Results>(request, &url, &signal).await;
        if signal.aborted() {
            return;
        }
        if let Some(state) = weak.upgrade() {
            let mut state = state.borrow_mut();
            state.query_read = None;
            let response = (|| {
                match result {
                    Ok(results) => {
                        state.result_url = url;
                        state.results = Some(results);
                    }
                    Err(error) => {
                        let status = Reflect::get(&error, &"status".into())
                            .ok()
                            .and_then(|value| value.as_f64());
                        if matches!(status, Some(401.0 | 403.0 | 404.0)) {
                            state.results = None;
                        }
                        state.set_error(&error)?;
                    }
                }
                state.render_results()?;
                hide(&select(&state.root, "[data-search-loading]")?, true);
                state.restore_hit()
            })();
            report(response);
        }
    });
    Ok(())
}

fn load_record(state: &Rc<RefCell<Search>>, id: &str) -> Result<(), JsValue> {
    let controller = AbortController::new()?;
    let signal = controller.signal();
    let request = {
        let mut state = state.borrow_mut();
        state.record_read = Some(controller);
        state.request.clone()
    };
    let url = format!(
        "/api/research/workspace/knowledge/{}",
        String::from(encode_uri_component(id))
    );
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = read::<Saved>(request, &url, &signal).await;
        if signal.aborted() {
            return;
        }
        if let Some(state) = weak.upgrade() {
            let mut state = state.borrow_mut();
            state.record_read = None;
            let markup = match result {
                Ok(Saved { item }) => format!(
                    r#"<section class="workspace-saved-lemma"><h3>{}</h3><div data-search-mount="prose">{}</div><div data-search-mount="prose">{}</div><pre><code>{}</code></pre></section>"#,
                    escape(&item.name),
                    escape(&item.description),
                    escape(&item.signature),
                    escape(&item.declaration),
                ),
                Err(error) => format!(
                    r#"<p class="research-error" role="alert">{}</p>"#,
                    escape(&state.message(&error))
                ),
            };
            report(state.replace("[data-search-record]", &markup));
        }
    });
    Ok(())
}

impl Search {
    fn update_url(&self, key: &str, value: &str, delete: &[&str]) -> Result<(), JsValue> {
        let url = Url::new(&self.window.location().href()?)?;
        let params = url.search_params();
        if value.is_empty() {
            params.delete(key);
        } else {
            params.set(key, value);
        }
        for key in delete {
            params.delete(key);
        }
        self.window
            .history()?
            .replace_state_with_url(&JsValue::NULL, "", Some(&url.href()))
    }

    fn call_mount(&self, node: &Element, kind: &str, content: &str) -> Result<(), JsValue> {
        self.mount
            .call3(&JsValue::UNDEFINED, node, &kind.into(), &content.into())?;
        Ok(())
    }

    fn unmount(&self, node: &Element) -> Result<(), JsValue> {
        if node.has_attribute("data-search-mount") {
            self.call_mount(node, "clear", "")?;
        }
        let slots = node.query_selector_all("[data-search-mount]")?;
        for index in 0..slots.length() {
            if let Some(slot) = slots
                .get(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                self.call_mount(&slot, "clear", "")?;
            }
        }
        Ok(())
    }

    fn replace(&self, selector: &str, markup: &str) -> Result<(), JsValue> {
        let target = select(&self.root, selector)?;
        self.unmount(&target)?;
        target.set_inner_html(markup);
        let slots = target.query_selector_all("[data-search-mount]")?;
        for index in 0..slots.length() {
            if let Some(slot) = slots
                .get(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let kind = slot.get_attribute("data-search-mount").unwrap_or_default();
                let value = slot.text_content().unwrap_or_default();
                slot.set_text_content(None);
                self.call_mount(&slot, &kind, &value)?;
            }
        }
        Ok(())
    }

    fn message(&self, error: &JsValue) -> String {
        Reflect::get(error, &"message".into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| {
                text(
                    self.english,
                    "请求失败，请重试。",
                    "Request failed. Please retry.",
                )
                .to_owned()
            })
    }

    fn set_error(&self, error: &JsValue) -> Result<(), JsValue> {
        let node = select(&self.root, "[data-search-error]")?;
        let message = (!error.is_undefined()).then(|| self.message(error));
        node.set_text_content(message.as_deref());
        hide(&node, message.is_none());
        hide(
            &select(&self.root, "[data-search-retry]")?,
            message.is_none(),
        );
        Ok(())
    }

    fn filters(&self) -> Result<(), JsValue> {
        for kind in std::iter::once("").chain(KINDS.map(|(key, _, _)| key)) {
            let button = select(&self.root, &format!("[data-search-kind='{kind}']"))?;
            button.set_attribute(
                "aria-pressed",
                if kind == self.kind { "true" } else { "false" },
            )?;
            let label = label(self.english, kind).unwrap_or(text(self.english, "全部", "All"));
            let count = self
                .results
                .as_ref()
                .and_then(|results| results.counts.get(kind));
            let caption = count
                .map(|count| format!("{label} ({count})"))
                .unwrap_or_else(|| label.to_owned());
            if button.text_content().as_deref() != Some(&caption) {
                button.set_text_content(Some(&caption));
            }
        }
        Ok(())
    }

    fn render_results(&self) -> Result<(), JsValue> {
        self.filters()?;
        let count = select(&self.root, "[data-search-count]")?;
        let previous = select(&self.root, "[data-search-page=previous]")?;
        let next = select(&self.root, "[data-search-page=next]")?;
        let pager = select(&self.root, "[data-search-pagination]")?;
        let empty = select(&self.root, "[data-search-empty]")?;
        if let Some(results) = &self.results {
            let mut summary = if self.english {
                format!("{} results", results.total)
            } else {
                format!("找到 {} 条记录", results.total)
            };
            if self.offset > 0 {
                let _ = write!(
                    summary,
                    " · {}–{}",
                    self.offset + 1,
                    self.offset as usize + results.items.len()
                );
            }
            count.set_text_content(Some(&summary));
            let mut html = String::new();
            for item in &results.items {
                let _ = write!(
                    html,
                    r#"<article class="workspace-result"><div class="workspace-result-meta"><span>{}</span><span data-search-mount="inline">{}</span>"#,
                    label(self.english, &item.kind).unwrap_or_default(),
                    escape(&item.context),
                );
                if !item.updated_at.is_empty() {
                    let stamp = self
                        .stamp
                        .call1(&JsValue::UNDEFINED, &item.updated_at.as_str().into())?
                        .as_string()
                        .unwrap_or_default();
                    let _ = write!(
                        html,
                        r#"<time datetime="{}">{}</time>"#,
                        escape(&item.updated_at),
                        escape(&stamp)
                    );
                }
                let id = escape(&item.id);
                let _ = write!(
                    html,
                    r#"</div><h3><a id="workspace-search-{id}" href="{}" data-search-hit="{id}" data-search-mount="inline">{}</a></h3><div data-search-mount="prose">{}</div>"#,
                    escape(&item.href),
                    escape(&item.title),
                    escape(&item.excerpt),
                );
                if let Some(version) = item
                    .version
                    .as_deref()
                    .filter(|version| !version.is_empty())
                {
                    let _ = write!(
                        html,
                        "<details><summary>{}</summary><code>{}</code></details>",
                        text(self.english, "版本", "Version"),
                        escape(version)
                    );
                }
                html.push_str("</article>");
            }
            self.replace(".workspace-results", &html)?;
            hide(&count, false);
            hide(&empty, !results.items.is_empty());
            hide(&previous, self.offset == 0);
            hide(&next, results.next_offset.is_none());
            hide(&pager, false);
        } else {
            self.replace(".workspace-results", "")?;
            hide(&count, true);
            hide(&empty, true);
            hide(&pager, true);
        }
        Ok(())
    }

    fn restore_hit(&self) -> Result<(), JsValue> {
        let state = self.window.history()?.state()?;
        let Some(hit) = Reflect::get(&state, &"workspaceSearchHit".into())
            .ok()
            .and_then(|hit| hit.as_string())
        else {
            return Ok(());
        };
        let Some(element) = self
            .root
            .owner_document()
            .and_then(|doc| doc.get_element_by_id(&format!("workspace-search-{hit}")))
        else {
            return Ok(());
        };
        let focus = FocusOptions::new();
        focus.set_prevent_scroll(true);
        element
            .unchecked_ref::<HtmlElement>()
            .focus_with_options(&focus)?;
        let scroll = ScrollIntoViewOptions::new();
        scroll.set_block(ScrollLogicalPosition::Center);
        element.scroll_into_view_with_scroll_into_view_options(&scroll);
        Ok(())
    }
}

fn shell(english: bool) -> String {
    let t = |zh, en| text(english, zh, en);
    let mut filters = format!(
        r#"<button type="button" class="text-button" data-search-kind="">{}</button>"#,
        t("全部", "All"),
    );
    for (kind, zh, en) in KINDS {
        let _ = write!(
            filters,
            r#"<button type="button" class="text-button" data-search-kind="{kind}">{}</button>"#,
            t(zh, en)
        );
    }
    format!(
        r#"<div data-search-history data-search-mount="history"></div>
<section class="research-panel">
<div class="research-section-head"><div><h2>{title}</h2><p>{description}</p></div></div>
<form class="workspace-search" role="search"><label class="sr-only" for="workspace-query">{keyword}</label>
<input id="workspace-query" type="search" maxlength="128" placeholder="{placeholder}">
<button class="button button-primary" type="submit">{search}</button></form>
<div class="workspace-filters" role="group" aria-label="{kinds}">{filters}</div>
<p class="research-error" role="alert" data-search-error hidden></p>
<button type="button" class="button" data-search-retry hidden>{retry}</button>
<p role="status" data-search-loading hidden>{loading}</p>
<p class="workspace-result-count" role="status" data-search-count hidden></p>
<div class="workspace-results"></div>
<p class="research-empty" data-search-empty hidden>{empty}</p>
<div class="research-actions" data-search-pagination hidden>
<button class="button" type="button" data-search-page="previous" hidden>{previous}</button>
<button class="button" type="button" data-search-page="next" hidden>{next}</button></div>
<p class="research-empty" data-search-prompt hidden>{prompt}</p>
<div data-search-record></div>
</section>"#,
        title = t("搜索研究记录", "Search your research"),
        description = t(
            "查找题目、对话、历史推导、评审意见、阶段结论和 Library。",
            "Find problems, conversations, historical reasoning, reviews, stage conclusions and Library releases."
        ),
        keyword = t("关键词", "Keywords"),
        placeholder = t(
            "输入定理名、推导中的一句话或一个数学概念",
            "A theorem name, a phrase from a derivation, or a mathematical concept"
        ),
        search = t("搜索", "Search"),
        kinds = t("结果类型", "Result type"),
        retry = t("重新读取", "Try again"),
        loading = t("正在查找…", "Searching…"),
        empty = t(
            "没有找到匹配记录，试试更短的关键词或其他结果类型。",
            "No matches. Try a shorter phrase or another result type."
        ),
        previous = t("上一页", "Previous"),
        next = t("下一页", "Next"),
        prompt = t(
            "输入关键词，从你有权查看的记录中查找。",
            "Enter a query to search the records you can access."
        ),
    )
}
