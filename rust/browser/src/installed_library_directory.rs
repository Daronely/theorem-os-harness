use crate::{
    browser::Listener, browser_prose::Prose, markup_text::escape_html as escape,
    research_page::field, research_transport::ResearchTransport,
};
use js_sys::{Function, JSON, encode_uri_component};
use serde::Deserialize;
use std::{
    cell::RefCell,
    cmp::Reverse,
    collections::{BTreeSet, HashMap},
    fmt::Write,
    rc::Rc,
    sync::LazyLock,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, HtmlSelectElement, RequestInit, ScrollIntoViewOptions,
    ScrollLogicalPosition, UrlSearchParams, Window,
};

#[derive(Deserialize)]
struct Labels {
    zh: Label,
    en: Label,
}
#[derive(Deserialize)]
struct Label {
    title: String,
    description: String,
}
static LABELS: LazyLock<HashMap<String, Labels>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../resources/theorem-os-library/module-labels.json"
    ))
    .expect("bundled module labels")
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Topics {
    aliases: HashMap<String, Vec<String>>,
    concepts: HashMap<String, Vec<String>>,
    module_concepts: HashMap<String, Vec<String>>,
    filler: Vec<String>,
}
static TOPICS: LazyLock<Topics> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../resources/theorem-os-library/search-topics.json"
    ))
    .expect("bundled mathematical topics")
});
static WORDS: LazyLock<Vec<(&str, Option<&str>)>> = LazyLock::new(|| {
    let mut words: Vec<_> = TOPICS
        .concepts
        .iter()
        .flat_map(|(concept, phrases)| {
            phrases
                .iter()
                .map(|phrase| (phrase.as_str(), Some(concept.as_str())))
        })
        .chain(TOPICS.filler.iter().map(|phrase| (phrase.as_str(), None)))
        .collect();
    words.sort_by_key(|(phrase, _)| Reverse(phrase.chars().count()));
    words
});

struct QueryTopics {
    normalized: String,
    concepts: BTreeSet<&'static str>,
    unknown: bool,
}
impl QueryTopics {
    fn new(query: &str) -> Self {
        let normalized = query
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let mut remaining = normalized.as_str();
        let mut concepts = BTreeSet::new();
        let mut unknown = false;
        loop {
            remaining = remaining
                .trim_start_matches(|ch: char| ch.is_whitespace() || ",，。?？、".contains(ch));
            if remaining.is_empty() {
                break;
            }
            if let Some((tail, concept)) = WORDS.iter().find_map(|(phrase, concept)| {
                let tail = remaining.strip_prefix(*phrase)?;
                let needs_boundary = phrase.bytes().next_back().is_some_and(ascii_word);
                let continues_word = tail
                    .bytes()
                    .next()
                    .is_some_and(|byte| ascii_word(byte) || byte == b'_');
                (!needs_boundary || !continues_word).then_some((tail, *concept))
            }) {
                if let Some(concept) = concept {
                    concepts.insert(concept);
                }
                remaining = tail;
            } else {
                unknown = true;
                let skipped = remaining
                    .bytes()
                    .take_while(|byte| ascii_word(*byte) || matches!(byte, b'_' | b'.'))
                    .count();
                let count = if skipped > 0 {
                    skipped
                } else {
                    remaining.chars().next().unwrap().len_utf8()
                };
                remaining = &remaining[count..];
            }
        }
        Self {
            normalized,
            concepts,
            unknown,
        }
    }

    fn describes(&self, name: &str) -> bool {
        TOPICS
            .aliases
            .get(name)
            .is_some_and(|aliases| aliases.contains(&self.normalized))
            || (!self.unknown
                && !self.concepts.is_empty()
                && TOPICS.module_concepts.get(name).is_some_and(|allowed| {
                    self.concepts
                        .iter()
                        .all(|concept| allowed.iter().any(|word| word == concept))
                }))
    }

    fn suggestions(&self) -> impl Iterator<Item = (&'static str, &'static str)> {
        let mut ranked = [
            (
                "尾概率 独立",
                "independent tail bounds",
                &["tail", "independent", "chernoff", "hoeffding"][..],
            ),
            (
                "递推数列求和",
                "recurrence sums",
                &["recurrence", "sequence", "sum"],
            ),
            ("拉格朗日插值", "Lagrange interpolation", &["interpolation"]),
            (
                "柯西不等式",
                "Cauchy-Schwarz inequality",
                &["cauchy", "amgm"],
            ),
            (
                "最长公共子序列",
                "longest common subsequence",
                &["editDistance", "subsequence"],
            ),
            ("相对熵", "relative entropy", &["divergence"]),
        ];
        ranked.sort_by_key(|(_, _, words)| {
            Reverse(
                words
                    .iter()
                    .filter(|word| self.concepts.contains(*word))
                    .count(),
            )
        });
        ranked.into_iter().take(3).map(|(zh, en, _)| (zh, en))
    }
}

fn ascii_word(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

#[derive(Clone, Deserialize, PartialEq)]
struct Filters {
    query: String,
    area: String,
    environment: String,
    offset: usize,
    links: String,
}
impl Filters {
    fn request_url(&self) -> String {
        format!(
            "/api/research/library/installed?q={}&area={}&environment={}&offset={}&limit=24",
            encode(&self.query),
            encode(&self.area),
            encode(&self.environment),
            self.offset
        )
    }

    fn module_href(
        &self,
        file: &str,
        digest: &str,
        declaration: Option<&str>,
        interface_query: bool,
    ) -> Result<String, JsValue> {
        let filters = UrlSearchParams::new_with_str(&self.links)?;
        let parameters = UrlSearchParams::new()?;
        for key in [
            "q",
            "type",
            "collection",
            "area",
            "author",
            "environment",
            "mine",
            "offset",
            "workbenchChat",
            "workbenchRun",
            "workbenchEdit",
        ] {
            if let Some(value) = filters.get(key).filter(|value| !value.is_empty()) {
                parameters.set(key, &value);
            }
        }
        parameters.set("type", "mathematics");
        parameters.set("collection", "lean");
        parameters.set("source", "installed");
        parameters.set("module", file);
        parameters.set("catalogDigest", digest);
        if interface_query && !self.query.is_empty() {
            parameters.set("interfaceQuery", &self.query);
        }
        let hash = declaration
            .map(|name| format!("#declaration-{}", encode(name)))
            .unwrap_or_default();
        Ok(format!(
            "library.html?{}{hash}",
            String::from(parameters.to_string())
        ))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Directory {
    library: Library,
    areas: Vec<String>,
    items: Vec<Module>,
    total: usize,
    offset: usize,
    limit: usize,
    next_offset: Option<usize>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Library {
    catalog_digest: String,
    environment: String,
    toolchain: String,
    module_count: usize,
    declaration_count: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Module {
    name: String,
    file: String,
    area: String,
    import: String,
    entry_count: usize,
    matching_interface_count: usize,
    matching_interfaces: Vec<InterfaceMatch>,
    preview: Vec<Preview>,
}
#[derive(Deserialize)]
struct InterfaceMatch {
    name: String,
    summary: Summary,
}
#[derive(Deserialize)]
struct Summary {
    zh: String,
    en: String,
}
#[derive(Deserialize)]
struct Preview {
    name: String,
    #[serde(rename = "type")]
    lean_type: String,
}

fn encode(value: &str) -> String {
    encode_uri_component(value).into()
}

fn module_anchor(file: &str) -> String {
    format!("installed-module-{file}")
}

fn lean_name(name: &str) -> String {
    name.split_inclusive(['.', '_'])
        .map(escape)
        .collect::<Vec<_>>()
        .join("<wbr>")
}

fn readable_name(name: &str) -> String {
    let mut name = name.rsplit('.').next().unwrap_or(name).chars().peekable();
    let mut title = String::new();
    let mut last = None::<char>;
    while let Some(current) = name.next() {
        if current.is_ascii_uppercase()
            && last.is_some_and(|last| {
                last.is_ascii_lowercase()
                    || last.is_ascii_digit()
                    || (last.is_ascii_uppercase()
                        && name.peek().is_some_and(char::is_ascii_lowercase))
            })
        {
            title.push(' ');
        }
        title.push(current);
        last = Some(current);
    }
    title
}

struct State {
    filters: Option<Filters>,
    directory: Option<Directory>,
    request: Option<AbortController>,
    error: Option<String>,
}

struct Panel {
    window: Window,
    root: Element,
    transport: ResearchTransport,
    english: bool,
    action: Function,
    prose: Rc<Prose>,
    state: RefCell<State>,
}

impl Panel {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn field_label<'a>(&self, area: &'a str) -> &'a str {
        match area {
            "Algebra" => self.text("代数", "Algebra"),
            "Analysis" => self.text("分析", "Analysis"),
            "BooleanCube" => self.text("布尔立方体", "Boolean cube"),
            "Combinatorics" => self.text("组合数学", "Combinatorics"),
            "Geometry" => self.text("几何", "Geometry"),
            "InformationTheory" => self.text("信息论", "Information theory"),
            "LinearAlgebra" => self.text("线性代数", "Linear algebra"),
            "NumberTheory" => self.text("数论", "Number theory"),
            "Probability" => self.text("概率", "Probability"),
            "RepresentationTheory" => self.text("表示论", "Representation theory"),
            _ => area,
        }
    }

    fn update(self: &Rc<Self>, filters: Filters) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        if state.filters.as_ref() == Some(&filters) {
            return Ok(());
        }
        let same_request = state.filters.as_ref().is_some_and(|old| {
            old.query == filters.query
                && old.area == filters.area
                && old.environment == filters.environment
                && old.offset == filters.offset
        });
        state.filters = Some(filters);
        if !same_request {
            if let Some(previous) = state.request.take() {
                previous.abort();
            }
            state.directory = None;
            state.error = None;
        }
        drop(state);
        if same_request {
            self.render()
        } else {
            self.fetch()
        }
    }

    fn fetch(self: &Rc<Self>) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        if state.request.is_some() {
            return Ok(());
        }
        let Some(url) = state.filters.as_ref().map(Filters::request_url) else {
            return Ok(());
        };
        let controller = AbortController::new()?;
        let signal = controller.signal();
        state.request = Some(controller);
        drop(state);
        self.render()?;
        let weak = Rc::downgrade(self);
        let transport = self.transport.clone();
        spawn_local(async move {
            let result = loop {
                let options = RequestInit::new();
                options.set_signal(Some(&signal));
                let result = transport
                    .request(url.clone(), options.unchecked_into())
                    .await;
                if result
                    .as_ref()
                    .is_err_and(|error| field(error, "name") == "AbortError")
                    && !signal.aborted()
                    && transport.is_bound()
                {
                    continue;
                }
                break result.and_then(|value| {
                    let json = JSON::stringify(&value)?;
                    serde_json::from_str::<Directory>(&String::from(json))
                        .map_err(|error| error.to_string().into())
                });
            };
            let Some(panel) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            let mut state = panel.state.borrow_mut();
            state.request = None;
            match result {
                Ok(directory) => {
                    state.directory = Some(directory);
                    state.error = None;
                }
                Err(error) => {
                    if matches!(
                        field(&error, "status").as_f64().map(|status| status as u16),
                        Some(401 | 403 | 404)
                    ) {
                        state.directory = None;
                    }
                    state.error = Some(
                        field(&error, "message")
                            .as_string()
                            .or_else(|| error.as_string())
                            .unwrap_or_else(|| {
                                panel
                                    .text("请求失败，请重试。", "Request failed. Please retry.")
                                    .to_owned()
                            }),
                    );
                }
            }
            drop(state);
            if let Err(cause) = panel.render() {
                web_sys::console::error_1(&cause);
            }
        });
        Ok(())
    }

    fn render(&self) -> Result<(), JsValue> {
        let state = self.state.borrow();
        let mut html = format!(
            r#"<div class="research-installed-summary"><div><h2 id="installed-library-heading">{}</h2>"#,
            self.text("现有 Lean 库", "Existing Lean library"),
        );
        if let Some(directory) = &state.directory {
            write!(
                html,
                "<p><strong>{}</strong> {} · <strong>{}</strong> {}</p>",
                directory.library.module_count,
                self.text("个模块", "modules"),
                directory.library.declaration_count,
                self.text("个接口", "interfaces")
            )
            .unwrap();
        }
        html.push_str("</div>");
        if let Some(directory) = &state.directory {
            write!(
                html,
                "<span>{} · {}</span>",
                escape(&directory.library.environment),
                escape(&directory.library.toolchain)
            )
            .unwrap();
        }
        html.push_str("</div>");
        if let Some(error) = &state.error {
            write!(html, r#"<p class="research-error" role="alert">{}</p><button type="button" class="button" data-installed-reload>{}</button>"#,
                escape(error), self.text("重新读取 Lean 库", "Reload Lean library")).unwrap();
        }
        if state.directory.is_none() && state.request.is_some() {
            write!(
                html,
                r#"<p class="research-status" role="status">{}</p>"#,
                self.text("正在读取 Lean 库…", "Loading Lean library…")
            )
            .unwrap();
        }
        let mut prose = Vec::new();
        if let (Some(filters), Some(directory)) = (&state.filters, &state.directory) {
            self.render_results(
                &mut html,
                &mut prose,
                filters,
                directory,
                state.request.is_some(),
            )?;
        }
        self.root.set_inner_html(&html);
        let nodes = self
            .root
            .query_selector_all("[data-installed-interface-description]")?;
        for (index, summary) in prose.into_iter().enumerate() {
            if let Some(node) = nodes
                .item(index as u32)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                self.prose.render_route(&node, summary, true)?;
            }
        }
        if let Some(directory) = &state.directory {
            let hash = self.window.location().hash()?;
            if hash.starts_with("#installed-module-")
                && let Some(module) = directory
                    .items
                    .iter()
                    .find(|module| hash == format!("#{}", encode(&module_anchor(&module.file))))
                && let Some(document) = self.root.owner_document()
                && let Some(node) = document.get_element_by_id(&module_anchor(&module.file))
            {
                let options = ScrollIntoViewOptions::new();
                options.set_block(ScrollLogicalPosition::Center);
                node.scroll_into_view_with_scroll_into_view_options(&options);
            }
        }
        Ok(())
    }

    fn render_results<'a>(
        &self,
        html: &mut String,
        prose: &mut Vec<&'a str>,
        filters: &Filters,
        directory: &'a Directory,
        loading: bool,
    ) -> Result<(), JsValue> {
        let all = self.text("全部领域", "All fields");
        write!(
            html,
            r#"<div class="research-installed-layout"><aside class="research-installed-fields">
            <span class="research-installed-fields-label">{}</span>
            <label class="research-mobile-field-picker"><span>{}</span>
            <select data-installed-field-select><option value=""{}>{all}</option>"#,
            self.text("研究领域", "Research fields"),
            self.text("数学领域", "Fields of mathematics"),
            attr(filters.area.is_empty(), "selected")
        )
        .unwrap();
        if !filters.area.is_empty() && !directory.areas.contains(&filters.area) {
            write!(
                html,
                r#"<option value="{}" selected>{}</option>"#,
                escape(&filters.area),
                escape(&filters.area)
            )
            .unwrap();
        }
        for area in &directory.areas {
            write!(
                html,
                r#"<option value="{}"{}>{}</option>"#,
                escape(area),
                attr(filters.area == *area, "selected"),
                escape(self.field_label(area))
            )
            .unwrap();
        }
        write!(html, r#"</select></label><div class="research-installed-areas" role="group" aria-label="{}">"#,
            self.text("Lean 库领域", "Lean library fields")).unwrap();
        for area in std::iter::once("").chain(directory.areas.iter().map(String::as_str)) {
            write!(
                html,
                r#"<button type="button" data-installed-area="{}" aria-pressed="{}">{}</button>"#,
                escape(area),
                filters.area == area,
                escape(if area.is_empty() {
                    all
                } else {
                    self.field_label(area)
                })
            )
            .unwrap();
        }
        html.push_str(r#"</div></aside><div class="research-installed-results"><div class="research-installed-result-tools"><p class="research-installed-result-count" role="status">"#);
        if directory.total == 0 {
            html.push_str(self.text("当前筛选没有匹配模块。", "No modules match these filters."));
        } else {
            write!(
                html,
                "{} {} {} {}–{}",
                self.text("匹配", "Matched"),
                directory.total,
                self.text("个模块，当前显示", "modules; showing"),
                directory.offset + 1,
                directory.offset + directory.items.len()
            )
            .unwrap();
        }
        html.push_str("</p>");
        if !filters.query.is_empty()
            || !filters.area.is_empty()
            || !filters.environment.is_empty()
            || filters.offset != 0
        {
            write!(
                html,
                r#"<button class="text-button" type="button" data-installed-reset>{}</button>"#,
                self.text("清除筛选", "Clear filters")
            )
            .unwrap();
        }
        html.push_str(r#"</div><div class="research-installed-modules">"#);
        let topics = QueryTopics::new(&filters.query);
        let tokens: Vec<_> = topics.normalized.split_whitespace().collect();
        for module in &directory.items {
            self.render_card(html, prose, module, directory, filters, &topics, &tokens)?;
        }
        html.push_str("</div>");
        if directory.items.is_empty() {
            write!(
                html,
                r#"<div class="research-empty">
                <p>{}</p><p>{}</p><div class="research-installed-query-suggestions">"#,
                self.text(
                    "可调整关键词、领域或证明环境。",
                    "Try another keyword, field or proof environment."
                ),
                self.text("试试相关数学主题：", "Try a related mathematical topic:")
            )
            .unwrap();
            for (zh, en) in topics.suggestions() {
                let value = escape(self.text(zh, en));
                write!(html, r#"<button type="button" class="text-button" data-installed-library-query="{value}">{value} →</button>"#).unwrap();
            }
            html.push_str("</div></div>");
        }
        if directory.total > 0 && (directory.offset > 0 || directory.next_offset.is_some()) {
            let limit = directory.limit.max(1);
            write!(html, r#"<nav class="research-installed-pagination" aria-label="{}">
                <button class="button" type="button" data-installed-offset="{}"{}>{}</button>
                <span>{} / {}</span>
                <button class="button" type="button" data-installed-offset="{}"{}>{}</button></nav>"#,
                self.text("Lean 库分页", "Lean library pages"), directory.offset.saturating_sub(limit),
                attr(loading || directory.offset == 0, "disabled"), self.text("上一页", "Previous page"),
                directory.offset / limit + 1, directory.total.div_ceil(limit), directory.next_offset.unwrap_or_default(),
                attr(loading || directory.next_offset.is_none(), "disabled"), self.text("下一页", "Next page"),
            ).unwrap();
        }
        write!(html, r#"<p class="research-field-note">{}</p></div></div>"#, self.text(
            "模块随证明环境提供。用于具体题目时，研究会检查适用性、依赖和证明。",
            "Modules are supplied with the proof environment. Research checks their applicability, dependencies and proof for each problem.",
        )).unwrap();
        Ok(())
    }

    fn render_card<'a>(
        &self,
        html: &mut String,
        prose: &mut Vec<&'a str>,
        module: &'a Module,
        directory: &Directory,
        filters: &Filters,
        topics: &QueryTopics,
        tokens: &[&str],
    ) -> Result<(), JsValue> {
        let labels = LABELS.get(&module.name);
        let label = labels.map(|labels| if self.english { &labels.en } else { &labels.zh });
        let title = label
            .map(|label| label.title.clone())
            .unwrap_or_else(|| readable_name(&module.name));
        let matches = (!tokens.is_empty()
            && !topics.describes(&module.name)
            && ![module.name.as_str(), module.file.as_str()]
                .into_iter()
                .chain(labels.into_iter().flat_map(|labels| {
                    [
                        labels.zh.title.as_str(),
                        labels.zh.description.as_str(),
                        labels.en.title.as_str(),
                        labels.en.description.as_str(),
                    ]
                }))
                .any(|value| {
                    let value = value.to_lowercase();
                    tokens.iter().all(|token| value.contains(token))
                }))
        .then(|| module.matching_interfaces.first())
        .flatten();
        let digest = &directory.library.catalog_digest;
        let href = filters.module_href(
            &module.file,
            digest,
            matches.map(|entry| entry.name.as_str()),
            false,
        )?;
        write!(html, r#"<article class="research-installed-row" id="{}" data-installed-library-module="{}">
            <div class="research-installed-row-heading"><h3 class="research-installed-title">
            <a data-installed-library-open="{}" href="{}" aria-label="{} · {}"><span>{}</span></a></h3>
            <div class="research-installed-row-meta"><span>{}</span><a href="{}">{} {} →</a></div></div>"#,
            escape(&module_anchor(&module.file)), escape(&module.file), escape(&module.name), escape(&href),
            escape(&title), escape(&module.name), escape(&title), escape(self.field_label(&module.area)), escape(&href),
            module.entry_count, self.text("个接口", "interfaces")).unwrap();
        if let Some(label) = label {
            write!(
                html,
                r#"<p class="research-installed-module-description">{}</p>"#,
                escape(&label.description)
            )
            .unwrap();
        }
        if matches.is_some() {
            write!(
                html,
                r#"<div class="research-installed-preview" data-installed-library-matches>
                <span class="research-installed-preview-label">{} · {}</span>"#,
                self.text("匹配的接口", "Matching interfaces"),
                module.matching_interface_count
            )
            .unwrap();
            for entry in &module.matching_interfaces {
                write!(html, r#"<div><a data-installed-library-match="{}" href="{}">{}</a>
                    <div class="research-installed-module-description" data-installed-interface-description></div></div>"#,
                    escape(&entry.name), escape(&filters.module_href(&module.file, digest, Some(&entry.name), true)?),
                    lean_name(&entry.name)).unwrap();
                prose.push(self.text(&entry.summary.zh, &entry.summary.en));
            }
            html.push_str("</div>");
        }
        write!(html, r#"<details class="research-installed-module-tools"><summary>{}</summary>
            <code class="research-installed-module-name">{}</code><div class="research-installed-import-row">
            <code class="research-installed-import">{}</code><div class="research-installed-copy">
            <button type="button" class="text-button" data-installed-library-copy="import" data-installed-copy-value="{}" aria-label="{}{}">{}</button>
            <span role="status" hidden></span></div></div><div class="research-installed-preview">"#,
            self.text("导入与接口预览", "Import and interfaces"), escape(&module.name), escape(&module.import), escape(&module.import),
            self.text("复制导入语句：", "Copy import: "), escape(&module.name), self.text("复制 import", "Copy import")).unwrap();
        if !module.preview.is_empty() {
            write!(
                html,
                r#"<span class="research-installed-preview-label">{}</span>"#,
                if matches.is_some() {
                    self.text("匹配的接口", "Matching interfaces")
                } else {
                    self.text("接口预览", "Interface preview")
                }
            )
            .unwrap();
        }
        for entry in module.preview.iter().take(2) {
            write!(
                html,
                r#"<div><a href="{}">{}</a><pre>{}</pre></div>"#,
                escape(&filters.module_href(&module.file, digest, Some(&entry.name), false)?),
                lean_name(&entry.name),
                escape(&entry.lean_type)
            )
            .unwrap();
        }
        html.push_str("</div></details></article>");
        Ok(())
    }

    fn copy(&self, button: Element, value: String) -> Result<(), JsValue> {
        let Some(status) = button.next_element_sibling() else {
            return Ok(());
        };
        button.set_attribute("disabled", "")?;
        status.set_attribute("hidden", "")?;
        let clipboard = self.window.navigator().clipboard();
        let copied = self.text("导入语句已复制。", "Import copied.").to_owned();
        let failed = self
            .text(
                "复制失败，请选中导入语句手动复制。",
                "Copy failed. Select the import statement and copy it manually.",
            )
            .to_owned();
        spawn_local(async move {
            let success = !clipboard.is_undefined()
                && JsFuture::from(clipboard.write_text(&value)).await.is_ok();
            if button.is_connected() {
                status.set_text_content(Some(if success { &copied } else { &failed }));
                let _ = status
                    .set_attribute("data-copy-state", if success { "copied" } else { "failed" });
                let _ = status.remove_attribute("hidden");
                let _ = button.remove_attribute("disabled");
            }
        });
        Ok(())
    }
}

fn attr(enabled: bool, name: &str) -> String {
    if enabled {
        format!(" {name}")
    } else {
        String::new()
    }
}

#[wasm_bindgen]
pub struct InstalledLibraryDirectoryPanel {
    _listeners: [Listener; 2],
    panel: Rc<Panel>,
}

#[wasm_bindgen]
impl InstalledLibraryDirectoryPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        action: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing document")?;
        let host = document.create_element("section")?;
        host.set_class_name("research-installed-directory");
        host.set_attribute("data-installed-library-directory", "")?;
        host.set_attribute("aria-labelledby", "installed-library-heading")?;
        root.append_child(&host)?;
        let panel = Rc::new(Panel {
            prose: Prose::workbench(window.clone(), document)?,
            window,
            root: host,
            transport: transport.clone(),
            english,
            action,
            state: RefCell::new(State {
                filters: None,
                directory: None,
                request: None,
                error: None,
            }),
        });
        let view = panel.clone();
        let click = Listener::new(panel.root.clone().into(), "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
                .and_then(|node| node.closest("button").ok().flatten())
            else {
                return;
            };
            let result = if button.has_attribute("data-installed-reload") {
                view.fetch()
            } else if let Some(value) = button.get_attribute("data-installed-copy-value") {
                view.copy(button, value)
            } else {
                let action = if button.has_attribute("data-installed-reset") {
                    Some(("reset", "".into()))
                } else {
                    [
                        ("area", "data-installed-area"),
                        ("query", "data-installed-library-query"),
                        ("offset", "data-installed-offset"),
                    ]
                    .into_iter()
                    .find_map(|(action, key)| {
                        button.get_attribute(key).map(|value| (action, value))
                    })
                };
                action.map_or(Ok(()), |(action, value)| {
                    let value = if action == "offset" {
                        value
                            .parse::<f64>()
                            .map(JsValue::from)
                            .unwrap_or(JsValue::UNDEFINED)
                    } else {
                        JsValue::from_str(&value)
                    };
                    view.action
                        .call2(&JsValue::UNDEFINED, &action.into(), &value)
                        .map(|_| ())
                })
            };
            if let Err(cause) = result {
                web_sys::console::error_1(&cause);
            }
        })?;
        let view = panel.clone();
        let change = Listener::new(panel.root.clone().into(), "change", move |event| {
            if let Some(select) = event
                .target()
                .and_then(|node| node.dyn_into::<HtmlSelectElement>().ok())
                && select.has_attribute("data-installed-field-select")
                && let Err(cause) =
                    view.action
                        .call2(&JsValue::UNDEFINED, &"area".into(), &select.value().into())
            {
                web_sys::console::error_1(&cause);
            }
        })?;
        Ok(Self {
            panel,
            _listeners: [click, change],
        })
    }

    pub fn update(&self, json: &str) -> Result<(), JsValue> {
        let filters =
            serde_json::from_str(json).map_err(|cause| JsValue::from_str(&cause.to_string()))?;
        self.panel.update(filters)
    }
}

impl Drop for InstalledLibraryDirectoryPanel {
    fn drop(&mut self) {
        if let Some(controller) = self.panel.state.borrow_mut().request.take() {
            controller.abort();
        }
        self.panel.root.remove();
    }
}
