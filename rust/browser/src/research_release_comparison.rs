use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::{escape_html as escape, text},
    research_chrome::workbench_context,
    research_page::{element, field},
    research_transport::ResearchTransport,
    source_diff::{self, LineKind, Row, Status},
};
use js_sys::{Date, Function, JSON, encode_uri_component};
use serde::Deserialize;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlDetailsElement, HtmlSelectElement, RequestInit, Url,
    UrlSearchParams, Window,
};

#[derive(Deserialize)]
struct Saved {
    item: Comparison,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comparison {
    asset_id: String,
    from: String,
    to: String,
    release_notes: Option<String>,
    declarations: Vec<Change>,
    dependencies: Vec<Change>,
    content: Vec<Change>,
    environment: Environment,
    metadata: Vec<Change>,
    usage: Vec<Usage>,
}

#[derive(Deserialize)]
struct Change {
    name: String,
    kind: Kind,
    before: Option<String>,
    after: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Added,
    Removed,
    Changed,
}

#[derive(Deserialize)]
struct Environment {
    before: Option<String>,
    after: Option<String>,
    changed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    #[serde(flatten)]
    change: Change,
    field: String,
    example_id: Option<String>,
    example_title: Option<String>,
}

#[derive(Clone, PartialEq)]
struct Pair {
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct ReleaseInfo {
    version: String,
    withdrawn: bool,
}

struct Panel {
    window: Window,
    host: Element,
    details: HtmlDetailsElement,
    notice: Element,
    fields: Element,
    earlier: HtmlSelectElement,
    later: HtmlSelectElement,
    status: Element,
    content: Element,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    use_version: Function,
    english: bool,
    mathematics: bool,
    asset: String,
    selected: String,
    versions: RefCell<Vec<String>>,
    pair: RefCell<Pair>,
    requested: RefCell<Option<(Pair, AbortController)>>,
}

#[wasm_bindgen]
pub struct ResearchReleaseComparison {
    state: Rc<Panel>,
    _listeners: [Listener; 3],
}

#[wasm_bindgen]
impl ResearchReleaseComparison {
    #[wasm_bindgen(constructor)]
    pub fn new(
        host: Element,
        english: bool,
        transport: &ResearchTransport,
        asset: String,
        mathematics: bool,
        selected: String,
        releases: &str,
        use_version: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let doc = window.document().ok_or("Missing browser document")?;
        let search = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let versions = release_versions(releases)?;
        let from = search.get("compareFrom").unwrap_or_else(|| {
            versions
                .iter()
                .find(|version| *version != &selected)
                .unwrap_or(&selected)
                .clone()
        });
        let to = search.get("compareTo").unwrap_or_else(|| selected.clone());
        let details = doc
            .create_element("details")?
            .dyn_into::<HtmlDetailsElement>()?;
        details.set_id("release-comparison");
        details.set_open(search.has("compareFrom"));
        details.set_attribute("data-release-comparison", "")?;
        details.set_inner_html(&format!(
            r#"<summary>{title}</summary><div data-comparison-notice></div>
<div class="research-form research-form-row" data-comparison-fields>
<label>{earlier}<select data-compare-from></select></label>
<label>{later}<select data-compare-to></select></label></div>
<div data-comparison-status></div><div data-comparison-content></div>"#,
            title = text(english, "比较发布版本", "Compare releases"),
            earlier = text(english, "已有版本", "Earlier version"),
            later = text(english, "对照版本", "Compare with"),
        ));
        let state = Rc::new(Panel {
            notice: element(&details, "[data-comparison-notice]")?,
            fields: element(&details, "[data-comparison-fields]")?,
            earlier: element(&details, "[data-compare-from]")?.dyn_into()?,
            later: element(&details, "[data-compare-to]")?.dyn_into()?,
            status: element(&details, "[data-comparison-status]")?,
            content: element(&details, "[data-comparison-content]")?,
            prose: Prose::workbench(window.clone(), doc)?,
            window,
            host,
            details,
            transport: transport.clone(),
            use_version,
            english,
            mathematics,
            asset,
            selected,
            versions: RefCell::new(versions),
            pair: RefCell::new(Pair { from, to }),
            requested: RefCell::default(),
        });
        let weak = Rc::downgrade(&state);
        let click = Listener::new(state.details.clone().into(), "click", move |event| {
            let Some(state) = weak.upgrade() else { return };
            let Some(button) = event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
                .and_then(|node| node.closest("button").ok().flatten())
            else {
                return;
            };
            if button.has_attribute("data-retry-comparison") {
                state.cancel();
                state.refresh();
            } else if let Some(version) = button.get_attribute("data-prepare-version") {
                let _ = state
                    .use_version
                    .call1(&JsValue::UNDEFINED, &version.into());
            }
        })?;
        let weak = Rc::downgrade(&state);
        let change = Listener::new(state.details.clone().into(), "change", move |event| {
            let Some(state) = weak.upgrade() else { return };
            let Some(select) = event
                .target()
                .and_then(|node| node.dyn_into::<HtmlSelectElement>().ok())
            else {
                return;
            };
            if select.has_attribute("data-compare-from") {
                state.pair.borrow_mut().from = select.value();
            } else if select.has_attribute("data-compare-to") {
                state.pair.borrow_mut().to = select.value();
            } else {
                return;
            }
            let _ = state.write_location();
            let _ = state.draw_controls();
            state.refresh();
        })?;
        let weak = Rc::downgrade(&state);
        let toggle = Listener::new(state.details.clone().into(), "toggle", move |_| {
            if let Some(state) = weak.upgrade() {
                state.refresh();
            }
        })?;
        state.draw_controls()?;
        state.refresh();
        Ok(Self {
            state,
            _listeners: [click, change, toggle],
        })
    }

    pub fn update_versions(&self, releases: &str) -> Result<(), JsValue> {
        let versions = release_versions(releases)?;
        if *self.state.versions.borrow() != versions {
            self.state.versions.replace(versions);
            self.state.draw_controls()?;
            self.state.refresh();
        }
        Ok(())
    }
}

impl Drop for ResearchReleaseComparison {
    fn drop(&mut self) {
        self.state.cancel();
        self.state.details.remove();
    }
}

impl Panel {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn write_location(&self) -> Result<(), JsValue> {
        let pair = self.pair.borrow();
        let url = Url::new(&self.window.location().href()?)?;
        url.search_params().set("compareFrom", &pair.from);
        url.search_params().set("compareTo", &pair.to);
        self.window
            .history()?
            .replace_state_with_url(&JsValue::NULL, "", Some(&url.href()))
    }

    fn draw_controls(&self) -> Result<(), JsValue> {
        let search = UrlSearchParams::new_with_str(&self.window.location().search()?)?;
        let versions = self.versions.borrow();
        if versions.len() < 2 && !search.has("compareFrom") {
            self.details.remove();
            return Ok(());
        }
        if self.details.parent_node().is_none() {
            self.host.append_child(&self.details)?;
        }

        let pair = self.pair.borrow();
        let unavailable = [&pair.from, &pair.to]
            .into_iter()
            .find(|version| !versions.contains(*version));
        self.notice.set_text_content(None);
        if let Some(version) = unavailable {
            let version = escape(version);
            let warning = if self.english {
                format!(
                    "Release {version} was withdrawn or is unavailable, so this comparison cannot be completed."
                )
            } else {
                format!("版本 {version} 已撤回或不可访问，无法完成这次比较。")
            };
            let next = if versions.len() > 1 {
                self.text(
                    "可以选择其他可访问的版本作为比较起点。",
                    "Choose an accessible release to start a new comparison.",
                )
            } else {
                self.text(
                    "目前只有一个可访问的发布版本，可以直接查看该版本。",
                    "Only one published release is accessible. You can view that release directly.",
                )
            };
            let mut html = format!(
                r#"<div data-release-comparison-unavailable role="status"><p>{warning}</p><p>{next}</p>"#
            );
            if let Some(current) = versions
                .iter()
                .find(|version| **version == self.selected)
                .or(versions.last())
            {
                let url = UrlSearchParams::new()?;
                url.set("entry", &self.asset);
                url.set("version", current);
                for (key, value) in ["workbenchChat", "workbenchRun", "workbenchEdit"]
                    .into_iter()
                    .zip(workbench_context(&search))
                {
                    if let Some(value) = value {
                        url.set(key, &value);
                    }
                }
                let current = escape(current);
                let view = if self.english {
                    format!("View release {current}")
                } else {
                    format!("查看 {current} 版本")
                };
                write!(html, r#"<div class="research-actions"><a class="text-button" href="library.html?{url}">{view}</a>
<button type="button" class="button" data-prepare-version="{current}">{prepare}</button></div>"#,
                    url = escape(&String::from(url.to_string())),
                    prepare = self.text("用此版本准备新研究", "Prepare new research with this release"),
                ).unwrap();
            }
            html.push_str("</div>");
            self.notice.set_inner_html(&html);
        }

        if versions.len() <= 1 {
            self.fields.remove();
            return Ok(());
        }
        if self.fields.parent_node().is_none() {
            self.details
                .insert_before(&self.fields, Some(&self.status))?;
        }
        for (select, selected) in [(&self.earlier, &pair.from), (&self.later, &pair.to)] {
            let mut options = String::new();
            if !versions.contains(selected) {
                let value = escape(selected);
                write!(
                    options,
                    r#"<option value="{value}" disabled>{value} · {}</option>"#,
                    self.text("不可访问", "Unavailable")
                )
                .unwrap();
            }
            for version in versions.iter() {
                let version = escape(version);
                write!(options, r#"<option value="{version}">{version}</option>"#).unwrap();
            }
            select.set_inner_html(&options);
            select.set_value(selected);
        }
        Ok(())
    }

    fn cancel(&self) {
        if let Some((_, controller)) = self.requested.take() {
            controller.abort();
        }
    }

    fn refresh(self: &Rc<Self>) {
        let pair = self.pair.borrow().clone();
        let versions = self.versions.borrow();
        if !self.details.open()
            || self.details.parent_node().is_none()
            || pair.from.is_empty()
            || pair.to.is_empty()
            || !versions.contains(&pair.from)
            || !versions.contains(&pair.to)
        {
            self.cancel();
            self.status.set_text_content(None);
            self.content.set_text_content(None);
            return;
        }
        if self
            .requested
            .borrow()
            .as_ref()
            .is_some_and(|(last, _)| last == &pair)
        {
            return;
        }
        self.cancel();
        self.content.set_text_content(None);
        self.status.set_inner_html(&format!(
            r#"<p role="status">{}</p>"#,
            self.text(
                "正在读取固定版本差异…",
                "Loading fixed release differences…"
            )
        ));
        let (params, controller) = match (UrlSearchParams::new(), AbortController::new()) {
            (Ok(params), Ok(controller)) => (params, controller),
            (Err(error), _) | (_, Err(error)) => {
                self.show_error(&error);
                return;
            }
        };
        let signal = controller.signal();
        self.requested.replace(Some((pair.clone(), controller)));
        params.set("from", &pair.from);
        params.set("to", &pair.to);
        let url = format!(
            "/api/research/library/{}/compare?{}",
            String::from(encode_uri_component(&self.asset)),
            String::from(params.to_string())
        );
        let transport = self.transport.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = transport
                .request(url, options.unchecked_into())
                .await
                .and_then(|body| {
                    let body = String::from(JSON::stringify(&body)?);
                    serde_json::from_str::<Saved>(&body)
                        .map(|saved| saved.item)
                        .map_err(|error| JsValue::from_str(&error.to_string()))
                });
            let Some(state) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            match result {
                Ok(item) => {
                    state.status.set_text_content(None);
                    if item.from == pair.from
                        && item.to == pair.to
                        && item.asset_id == state.asset
                        && let Err(error) = state.render(&item)
                    {
                        state.show_error(&error);
                    }
                }
                Err(error) => {
                    let retry_at = field(&error, "retryAt").as_f64().unwrap_or_default();
                    if retry_at <= Date::now()
                        && matches!(
                            field(&error, "name").as_string().as_deref(),
                            Some("AbortError" | "ResearchSessionChangedError")
                        )
                        && transport.is_bound()
                    {
                        state.cancel();
                        state.refresh();
                        return;
                    }
                    state.show_error(&error);
                }
            }
        });
    }

    fn show_error(&self, error: &JsValue) {
        let message = field(error, "message")
            .as_string()
            .or_else(|| error.as_string())
            .unwrap_or_else(|| {
                self.text("请求失败，请重试。", "Request failed. Please retry.")
                    .into()
            });
        self.status.set_inner_html(&format!(
            r#"<p class="research-error" role="alert">{}</p><button class="text-button" type="button" data-retry-comparison>{}</button>"#,
            escape(&message), self.text("重新读取差异", "Retry comparison"),
        ));
    }

    fn render(&self, item: &Comparison) -> Result<(), JsValue> {
        let mut view = Markup {
            english: self.english,
            blocks: Vec::new(),
        };
        let mut html = format!("<h3>{} → {}</h3>", escape(&item.from), escape(&item.to));
        if let Some(notes) = item
            .release_notes
            .as_deref()
            .filter(|notes| !notes.is_empty())
        {
            write!(
                html,
                "<h4>{}</h4>",
                self.text("作者更新说明", "Author’s release notes")
            )
            .unwrap();
            view.prose(&mut html, notes);
        } else {
            view.note(
                &mut html,
                "作者未提供此版本的更新说明。",
                "The author did not provide release notes for this version.",
            );
        }
        view.group(
            &mut html,
            self.text("数学声明", "Mathematical declarations"),
            &item.declarations,
            false,
        );
        view.group(
            &mut html,
            self.text("固定依赖", "Fixed dependencies"),
            &item.dependencies,
            false,
        );
        write!(
            html,
            "<h4>{}</h4>",
            self.text("证明环境", "Proof environment")
        )
        .unwrap();
        if item.environment.changed {
            let unknown = self.text("未记录", "Not recorded");
            view.before_after(
                &mut html,
                item.environment.before.as_deref().unwrap_or(unknown),
                item.environment.after.as_deref().unwrap_or(unknown),
                false,
            );
        } else {
            view.note(&mut html, "环境没有变化。", "The environment is unchanged.");
        }
        view.group(
            &mut html,
            self.text("内容与源码", "Content and source"),
            &item.content,
            true,
        );
        if self.mathematics {
            view.usage(&mut html, &item.usage);
        }
        view.group(
            &mut html,
            self.text("名称、说明与许可证", "Name, description and license"),
            &item.metadata,
            false,
        );
        write!(html, r#"<div class="research-actions"><button class="button" type="button" data-prepare-version="{}"{}>{}</button></div>
<p class="research-field-note">{}</p>"#,
            escape(&item.to), if item.from == item.to { " disabled" } else { "" },
            self.text("用对照版本准备新研究", "Prepare new research with this version"),
            self.text("采用这个版本会先带入工作台供你确认。已有研究继续保留原来的固定版本。",
                "This prepares a configuration for your review in the workbench. Existing runs retain their original fixed versions."),
        ).unwrap();
        self.content.set_inner_html(&html);
        for (index, prose) in view.blocks.iter().enumerate() {
            let node = element(&self.content, &format!("[data-comparison-prose='{index}']"))?;
            self.prose.render_route(&node, prose, true)?;
        }
        Ok(())
    }
}

fn release_versions(releases: &str) -> Result<Vec<String>, JsValue> {
    let releases = serde_json::from_str::<Vec<ReleaseInfo>>(releases)
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    Ok(releases
        .into_iter()
        .filter(|release| !release.withdrawn)
        .map(|release| release.version)
        .collect())
}

struct Markup<'a> {
    english: bool,
    blocks: Vec<&'a str>,
}

impl<'a> Markup<'a> {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn note(&self, html: &mut String, zh: &'static str, en: &'static str) {
        write!(
            html,
            r#"<p class="research-status">{}</p>"#,
            self.text(zh, en)
        )
        .unwrap();
    }

    fn prose(&mut self, html: &mut String, value: &'a str) {
        write!(
            html,
            r#"<div data-comparison-prose="{}"></div>"#,
            self.blocks.len()
        )
        .unwrap();
        self.blocks.push(value);
    }

    fn kind(&self, kind: &Kind) -> &'static str {
        match kind {
            Kind::Added => self.text("新增", "Added"),
            Kind::Removed => self.text("移除", "Removed"),
            Kind::Changed => self.text("修改", "Changed"),
        }
    }

    fn before_after(&mut self, html: &mut String, before: &'a str, after: &'a str, prose: bool) {
        html.push_str(r#"<div class="research-release-before-after">"#);
        for (title, content) in [
            (self.text("之前", "Before"), before),
            (self.text("之后", "After"), after),
        ] {
            write!(html, "<div><span>{title}</span>").unwrap();
            if prose {
                self.prose(html, content);
            } else {
                write!(
                    html,
                    r#"<pre class="research-block-code">{}</pre>"#,
                    escape(content)
                )
                .unwrap();
            }
            html.push_str("</div>");
        }
        html.push_str("</div>");
    }

    fn group(&mut self, html: &mut String, title: &str, items: &'a [Change], diff: bool) {
        write!(
            html,
            r#"<section class="research-release-changes"><h4>{title} <span>{}</span></h4>"#,
            items.len()
        )
        .unwrap();
        if items.is_empty() {
            self.note(html, "没有变化。", "No changes.");
        }
        for item in items {
            write!(
                html,
                "<details><summary>{} · {}</summary>",
                self.kind(&item.kind),
                escape(&item.name)
            )
            .unwrap();
            let omitted = if diff { self.diff(html, item) } else { None };
            if omitted.is_none() {
                let missing = self.text("无", "None");
                self.before_after(
                    html,
                    item.before.as_deref().unwrap_or(missing),
                    item.after.as_deref().unwrap_or(missing),
                    false,
                );
            }
            if omitted.is_some_and(|lines| lines > 0) {
                self.note(html, "差异较长，请下载两个固定版本查看完整内容。",
                    "This comparison is long. Download both fixed releases to inspect the complete content.");
            }
            html.push_str("</details>");
        }
        html.push_str("</section>");
    }

    fn diff(&self, html: &mut String, item: &Change) -> Option<usize> {
        let comparison = source_diff::compare(
            item.before.as_deref().unwrap_or_default(),
            item.after.as_deref().unwrap_or_default(),
            true,
            true,
        );
        if comparison.status != Status::Ready {
            return None;
        }
        write!(
            html,
            r#"<pre class="research-release-diff" aria-label="{}">"#,
            self.text("逐行内容差异", "Line changes")
        )
        .unwrap();
        for row in &comparison.rows {
            match row {
                Row::Gap { count, .. } => writeln!(
                    html,
                    "<span>… {count} {}",
                    self.text("行未变化", "unchanged lines")
                )
                .unwrap(),
                Row::Line { kind, text, .. } => {
                    let (kind, marker) = match kind {
                        LineKind::Added => ("added", "+ "),
                        LineKind::Removed => ("removed", "− "),
                        LineKind::Context => ("context", "  "),
                    };
                    writeln!(
                        html,
                        r#"<span data-change="{kind}">{marker}{}"#,
                        escape(text)
                    )
                    .unwrap();
                }
            }
            html.push_str("</span>");
        }
        html.push_str("</pre>");
        Some(comparison.omitted_lines)
    }

    fn usage(&mut self, html: &mut String, items: &'a [Usage]) {
        write!(html, r#"<section class="research-release-changes" data-release-usage-changes><h4>{} <span>{}</span></h4>"#,
            self.text("适用说明与调用示例", "Usage and invocation examples"), items.len()).unwrap();
        if items.is_empty() {
            self.note(html, "没有变化。", "No changes.");
        }
        for item in items {
            let (label, prose) = match item.field.as_str() {
                "conditions" => (self.text("适用条件", "When this applies"), true),
                "result" => (self.text("能够得到什么", "What this establishes"), true),
                "title" => (self.text("示例标题", "Example title"), true),
                "declaration" => (self.text("调用的声明", "Referenced declaration"), false),
                "type" => (self.text("示例目标类型", "Example goal type"), false),
                "proof" => (self.text("示例证明", "Example proof"), false),
                "argumentNotes" => (self.text("参数与前提", "Arguments and premises"), true),
                _ => (item.field.as_str(), false),
            };
            let example = item.example_id.as_deref().filter(|id| !id.is_empty());
            let attribute = example.map_or(String::new(), |id| {
                format!(r#" data-usage-example="{}""#, escape(id))
            });
            let caption = example.map_or(String::new(), |id| {
                format!(
                    " · {}",
                    escape(
                        item.example_title
                            .as_deref()
                            .filter(|title| !title.is_empty())
                            .unwrap_or(id)
                    )
                )
            });
            write!(
                html,
                r#"<details data-usage-field="{}"{attribute}><summary>{} · {}{caption}</summary>"#,
                escape(&item.field),
                self.kind(&item.change.kind),
                escape(label)
            )
            .unwrap();
            let missing = self.text("无", "None");
            self.before_after(
                html,
                item.change.before.as_deref().unwrap_or(missing),
                item.change.after.as_deref().unwrap_or(missing),
                prose,
            );
            html.push_str("</details>");
        }
        html.push_str("</section>");
    }
}
