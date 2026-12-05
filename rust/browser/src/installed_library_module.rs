#[path = "../../shared/installed_library_math.rs"]
mod mathematics;
mod reference;
mod search;

use crate::{
    browser::Listener, browser_prose::Prose, markup_text::escape_html as escape,
    research_page::field, research_transport::ResearchTransport,
};
use js_sys::{Function, JSON, encode_uri_component};
use serde::Deserialize;
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc, sync::LazyLock};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlDetailsElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, RequestInit, ResizeObserver, Url, UrlSearchParams, Window,
};

#[derive(Deserialize)]
struct Item<T> {
    item: T,
}

#[derive(Deserialize)]
struct Label {
    title: String,
    description: String,
}

#[derive(Deserialize)]
struct Labels {
    zh: Label,
    en: Label,
}

static LABELS: LazyLock<HashMap<String, Labels>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../resources/theorem-os-library/module-labels.json"
    ))
    .expect("bundled module labels")
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Library {
    id: String,
    revision: String,
    catalog_digest: String,
    environment_digest: String,
    environment: String,
    toolchain: String,
}

#[derive(Deserialize)]
struct Origin {
    kind: String,
    repository: Option<String>,
    #[serde(rename = "runId")]
    run_id: Option<String>,
    commit: String,
}

#[derive(Deserialize)]
struct Entry {
    name: String,
    kind: String,
    #[serde(rename = "type")]
    ty: String,
    description: String,
}

#[derive(Deserialize)]
struct Module {
    file: String,
    sha256: String,
    origin: Origin,
    imports: Vec<String>,
    entries: Vec<Entry>,
    name: String,
    area: String,
    import: String,
}

#[derive(Default, Deserialize)]
struct Context {
    documentation: String,
    context: Vec<String>,
    line: u64,
}

#[derive(Deserialize)]
struct Definition {
    #[serde(flatten)]
    context: Context,
    source: String,
    body: String,
}

#[derive(Deserialize)]
struct Detail {
    library: Library,
    module: Module,
    definitions: HashMap<String, Definition>,
    #[serde(default)]
    contexts: HashMap<String, Context>,
}

#[derive(Deserialize)]
struct Source {
    source: String,
}

struct Interface {
    name: String,
    kind: String,
    search: String,
    element: Element,
}

struct CopyLabels {
    button: &'static str,
    label: &'static str,
    success: &'static str,
    failure: &'static str,
}

struct Panel {
    window: Window,
    root: Element,
    english: bool,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    file: String,
    digest: String,
    filters: String,
    detail: RefCell<Option<Detail>>,
    interfaces: RefCell<Vec<Interface>>,
    detail_request: RefCell<Option<AbortController>>,
    source_request: RefCell<Option<AbortController>>,
    resize: RefCell<Option<(ResizeObserver, Closure<dyn FnMut()>)>>,
}

impl Panel {
    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn element(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| format!("Missing module detail element {selector}").into())
    }

    fn filters(&self) -> Result<UrlSearchParams, JsValue> {
        let current = UrlSearchParams::new_with_str(&self.filters)?;
        let filters = UrlSearchParams::new()?;
        for field in [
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
            if let Some(value) = current.get(field).filter(|value| !value.is_empty()) {
                filters.set(field, &value);
            }
        }
        filters.set("type", "mathematics");
        filters.set("collection", "lean");
        Ok(filters)
    }

    fn directory_href(&self) -> Result<String, JsValue> {
        let target = encode_uri_component(&format!("installed-module-{}", self.file));
        Ok(format!(
            "library.html?{}#{}",
            String::from(self.filters()?.to_string()),
            String::from(target)
        ))
    }

    fn module_href(
        &self,
        file: &str,
        name: Option<&str>,
        query: &str,
        kind: &str,
    ) -> Result<String, JsValue> {
        let filters = self.filters()?;
        filters.set("source", "installed");
        filters.set("module", file);
        filters.set("catalogDigest", &self.digest);
        if !query.is_empty() {
            filters.set("interfaceQuery", query);
        }
        if !kind.is_empty() {
            filters.set("interfaceKind", kind);
        }
        let suffix = name
            .map(|name| format!("#declaration-{}", String::from(encode_uri_component(name))))
            .unwrap_or_default();
        Ok(format!(
            "library.html?{}{suffix}",
            String::from(filters.to_string())
        ))
    }

    fn reference_href(&self, name: &str) -> Result<String, JsValue> {
        let form = UrlSearchParams::new()?;
        form.set("libraryModule", &self.file);
        form.set("libraryCatalog", &self.digest);
        form.set("libraryDeclaration", name);
        let filters = self.filters()?;
        if let Some(chat) = filters.get("workbenchChat").filter(|chat| {
            chat.len() == 36
                && chat
                    .bytes()
                    .all(|byte| matches!(byte, b'a'..=b'f' | b'0'..=b'9' | b'-'))
        }) {
            form.set("chat", &chat);
        } else if let Some(edit) = filters.get("workbenchEdit").filter(|edit| {
            (1..=128).contains(&edit.len())
                && edit
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        }) {
            form.set("editProblem", &edit);
        }
        Ok(format!("./?{}", String::from(form.to_string())))
    }

    fn init(&self) -> Result<(), JsValue> {
        let back = self.t("返回目录", "Back to directory");
        self.root.set_inner_html(&format!(
            r#"<section class="research-installed-detail" data-installed-library-detail="{}">
            <nav class="research-breadcrumb" aria-label="{back}"><a href="{}">← {back}</a>
            <span> · {}</span></nav><div class="research-installed-detail-content" data-module-body></div></section>"#,
            escape(&self.file),
            escape(&self.directory_href()?),
            self.t("现有 Lean 库", "Existing Lean library")
        ));
        Ok(())
    }

    fn status(&self, element: &Element, action: &str, error: Option<&str>) {
        let (loading, reload) = if action == "source" {
            (
                self.t("正在读取源码…", "Loading source…"),
                self.t("重新读取源码", "Reload source"),
            )
        } else {
            (
                self.t("正在读取模块接口…", "Loading module interfaces…"),
                self.t("重新读取模块", "Reload module"),
            )
        };
        match error {
            None => element.set_inner_html(&format!(r#"<p class="research-status" role="status">{loading}</p>"#)),
            Some(error) => element.set_inner_html(&format!(
                r#"<p class="research-error" role="alert">{}</p><button class="button" type="button" data-module-action="{action}">{reload}</button>"#,
                escape(error))),
        }
    }

    async fn read<T: for<'de> Deserialize<'de>>(
        &self,
        source: bool,
        request: &AbortController,
    ) -> Result<T, JsValue> {
        let query = UrlSearchParams::new()?;
        query.set("file", &self.file);
        query.set("catalogDigest", &self.digest);
        if source {
            query.set("view", "source");
        }
        let init = RequestInit::new();
        init.set_signal(Some(&request.signal()));
        let data = self
            .transport
            .request(
                format!(
                    "/api/research/library/installed/module?{}",
                    String::from(query.to_string())
                ),
                init.unchecked_into(),
            )
            .await?;
        let json = String::from(JSON::stringify(&data)?);
        serde_json::from_str::<Item<T>>(&json)
            .map(|body| body.item)
            .map_err(|error| js_sys::Error::new(&error.to_string()).into())
    }

    fn refresh(self: &Rc<Self>, source: bool) -> Result<(), JsValue> {
        let (slot, selector, action) = if source {
            (
                &self.source_request,
                "[data-installed-library-source]",
                "source",
            )
        } else {
            (&self.detail_request, "[data-module-body]", "detail")
        };
        if slot.borrow().is_some() {
            return Ok(());
        }
        let element = self.element(selector)?;
        if !source && (self.file.is_empty() || self.digest.is_empty()) {
            let message = self.t("模块版本信息不完整，请返回目录重新选择。", "The module version is missing. Return to the directory and select the module again.");
            element.set_inner_html(&format!(
                r#"<p class="research-error" role="alert">{message}</p>"#
            ));
            return Ok(());
        }
        if source && element.query_selector("pre")?.is_some() {
            return Ok(());
        }
        let request = AbortController::new()?;
        slot.replace(Some(request.clone()));
        self.status(&element, action, None);
        let panel = self.clone();
        spawn_local(async move {
            let result = if source {
                panel.read::<Source>(true, &request).await.and_then(|item| {
                    if !request.signal().aborted() {
                        let document = element.owner_document().ok_or("Missing document")?;
                        let pre = document.create_element("pre")?;
                        pre.set_class_name("research-block-code");
                        pre.set_text_content(Some(&item.source));
                        element.set_text_content(None);
                        element.append_child(&pre)?;
                    }
                    Ok(())
                })
            } else {
                match panel.read::<Detail>(false, &request).await {
                    Ok(detail) if !request.signal().aborted() => {
                        panel.detail.replace(Some(detail));
                        panel.render()
                    }
                    Ok(_) => return,
                    Err(error) => Err(error),
                }
            };
            if request.signal().aborted() {
                return;
            }
            if source {
                panel.source_request.take();
            } else {
                panel.detail_request.take();
            }
            if let Err(error) = result {
                let message = field(&error, "message")
                    .as_string()
                    .or_else(|| error.as_string())
                    .unwrap_or_else(|| {
                        panel
                            .t("Lean 库读取失败。", "The Lean library could not be loaded.")
                            .into()
                    });
                panel.status(&element, action, Some(&message));
            }
        });
        Ok(())
    }

    fn copy_labels(&self, kind: &str) -> CopyLabels {
        match kind {
            "name" => CopyLabels {
                button: self.t("复制 Lean 名称", "Copy Lean name"),
                label: self.t("复制 Lean 名称：", "Copy Lean name: "),
                success: self.t("Lean 名称已复制。", "Lean name copied."),
                failure: self.t(
                    "复制失败，请选中完整 Lean 名称手动复制。",
                    "Copy failed. Select the full Lean name and copy it manually.",
                ),
            },
            "link" => CopyLabels {
                button: self.t("复制固定链接", "Copy permalink"),
                label: self.t("复制接口固定链接：", "Copy declaration permalink: "),
                success: self.t("接口固定链接已复制。", "Declaration permalink copied."),
                failure: self.t(
                    "复制失败，请从接口标题手动复制链接地址。",
                    "Copy failed. Copy the declaration title’s link address manually.",
                ),
            },
            _ => CopyLabels {
                button: self.t("复制 import", "Copy import"),
                label: self.t("复制导入语句：", "Copy import: "),
                success: self.t("导入语句已复制。", "Import copied."),
                failure: self.t(
                    "复制失败，请选中导入语句手动复制。",
                    "Copy failed. Select the import statement and copy it manually.",
                ),
            },
        }
    }

    fn copy_button(&self, name: &str, kind: &str) -> String {
        let labels = self.copy_labels(kind);
        format!(
            r#"<div class="research-installed-copy"><button type="button" class="text-button" data-installed-library-copy="{kind}" aria-label="{}{}">{}</button></div>"#,
            labels.label,
            escape(name),
            labels.button
        )
    }

    fn copy(self: &Rc<Self>, button: HtmlButtonElement, kind: &str) -> Result<(), JsValue> {
        let value = if kind == "import" {
            self.detail
                .borrow()
                .as_ref()
                .map(|detail| detail.module.import.clone())
                .unwrap_or_default()
        } else {
            let article = button.closest("article")?.ok_or("Missing declaration")?;
            if kind == "name" {
                article
                    .get_attribute("data-installed-library-declaration")
                    .unwrap_or_default()
            } else {
                let title = article
                    .query_selector("h3 a")?
                    .ok_or("Missing declaration link")?;
                let href = title.get_attribute("href").unwrap_or_default();
                Url::new_with_base(&href, &self.window.location().href()?)?.href()
            }
        };
        let parent = button
            .parent_element()
            .ok_or("Missing copy status parent")?;
        if let Some(old) = parent.query_selector("[data-copy-state]")? {
            old.remove();
        }
        button.set_disabled(true);
        let labels = self.copy_labels(kind);
        let clipboard = self.window.navigator().clipboard();
        let pending = field(clipboard.as_ref(), "writeText")
            .dyn_into::<Function>()
            .and_then(|write| write.call1(clipboard.as_ref(), &value.into()))
            .and_then(|promise| promise.dyn_into::<js_sys::Promise>());
        spawn_local(async move {
            let copied = match pending {
                Ok(promise) => JsFuture::from(promise).await.is_ok(),
                Err(_) => false,
            };
            button.set_disabled(false);
            if let Some(document) = parent.owner_document()
                && let Ok(status) = document.create_element("span")
            {
                let _ = status.set_attribute("role", "status");
                let _ = status
                    .set_attribute("data-copy-state", if copied { "copied" } else { "failed" });
                status.set_text_content(Some(if copied {
                    labels.success
                } else {
                    labels.failure
                }));
                let _ = parent.append_child(&status);
            }
        });
        Ok(())
    }
}

mod view;

impl Panel {
    fn input(&self) -> Result<HtmlInputElement, JsValue> {
        Ok(self
            .element("[data-installed-interface-toolbar] input")?
            .dyn_into()?)
    }

    fn select(&self) -> Result<HtmlSelectElement, JsValue> {
        Ok(self
            .element("[data-installed-interface-toolbar] select")?
            .dyn_into()?)
    }

    fn filter(&self) -> Result<(), JsValue> {
        let query = self.input()?.value();
        let kind = self.select()?.value();
        let matcher = search::Query::new(&query);
        let interfaces = self.interfaces.borrow();
        let list = self.element(".research-installed-declarations")?;
        let mut count = 0;
        let url = Url::new(&self.window.location().href()?)?;
        let parameters = url.search_params();
        for (key, value) in [("interfaceQuery", &query), ("interfaceKind", &kind)] {
            if value.is_empty() {
                parameters.delete(key);
            } else {
                parameters.set(key, value);
            }
        }
        let hash = url.hash();
        let mut anchor = false;
        for entry in interfaces.iter() {
            let visible = (kind.is_empty() || entry.kind == kind)
                && matcher.matches(&entry.search, &entry.name);
            if visible {
                count += 1;
                if !entry.element.is_connected() {
                    list.append_child(&entry.element)?;
                }
                if let Some(link) = entry.element.query_selector("[data-interface-link]")? {
                    link.set_attribute(
                        "href",
                        &self.module_href(&self.file, Some(&entry.name), &query, &kind)?,
                    )?;
                }
                anchor |= hash
                    == format!(
                        "#declaration-{}",
                        String::from(encode_uri_component(&entry.name))
                    );
            } else {
                entry.element.remove();
            }
        }
        // Restore catalog order when an earlier entry reappears after a filter is cleared.
        let mut visible = interfaces
            .iter()
            .rev()
            .filter(|entry| entry.element.is_connected());
        if let Some(last) = visible.next() {
            let mut before = &last.element;
            for entry in visible {
                if entry.element.next_element_sibling().as_ref() != Some(before) {
                    list.insert_before(&entry.element, Some(before))?;
                }
                before = &entry.element;
            }
        }
        if hash.starts_with("#declaration-") && !anchor {
            url.set_hash("");
        }
        let href = url.href();
        if href != self.window.location().href()? {
            self.window
                .history()?
                .replace_state_with_url(&JsValue::NULL, "", Some(&href))?;
        }
        self.element("[data-interface-count]")?
            .set_text_content(Some(&format!("{count} / {}", interfaces.len())));
        let empty: HtmlElement = self.element("[data-interface-empty]")?.dyn_into()?;
        empty.set_hidden(count != 0);
        let toolbar = self.element("[data-installed-interface-toolbar]")?;
        let clear = toolbar.query_selector("[data-module-action=clear]")?;
        if query.is_empty() && kind.is_empty() {
            if let Some(clear) = clear {
                clear.remove();
            }
        } else if clear.is_none() {
            toolbar.insert_adjacent_html("beforeend", &format!(
                r#"<button type="button" class="text-button research-installed-clear" data-module-action="clear">{}</button>"#,
                self.t("清除筛选", "Clear filters")
            ))?;
        }
        let _ = self.prose.settle();
        Ok(())
    }

    fn measure(&self) -> Result<(), JsValue> {
        let section: HtmlElement = self
            .element("[data-installed-library-detail]")?
            .dyn_into()?;
        let toolbar = self.element("[data-installed-interface-toolbar]")?;
        let document = section.owner_document().ok_or("Missing document")?;
        let Some(topbar) = document.query_selector(".research-page .topbar")? else {
            return Ok(());
        };
        let top = topbar.clone();
        let sticky = toolbar.clone();
        let measure = move || {
            let offset = top.get_bounding_client_rect().height().ceil() + 8.0;
            let margin = offset + sticky.get_bounding_client_rect().height().ceil() + 12.0;
            let _ = section
                .style()
                .set_property("--installed-interface-offset", &format!("{offset}px"));
            let _ = section.style().set_property(
                "--installed-interface-scroll-margin",
                &format!("{margin}px"),
            );
        };
        measure();
        let callback: Closure<dyn FnMut()> = Closure::new(measure);
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())?;
        observer.observe(&topbar);
        observer.observe(&toolbar);
        self.resize.replace(Some((observer, callback)));
        Ok(())
    }

    fn scroll_to_hash(&self) {
        let hash = self.window.location().hash().unwrap_or_default();
        if !hash.starts_with("#declaration-") {
            return;
        }
        if let Some(entry) = self.interfaces.borrow().iter().find(|entry| {
            entry.element.is_connected()
                && hash
                    == format!(
                        "#declaration-{}",
                        String::from(encode_uri_component(&entry.name))
                    )
        }) {
            entry.element.scroll_into_view();
        }
    }
}

#[wasm_bindgen]
pub struct InstalledLibraryModulePanel {
    view: Rc<Panel>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl InstalledLibraryModulePanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        file: String,
        digest: String,
        filters: String,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing document")?;
        let prose = Prose::workbench(window.clone(), document)?;
        prose.preserve_detached();
        let view = Rc::new(Panel {
            window,
            root,
            english,
            transport: transport.clone(),
            prose,
            file,
            digest,
            filters,
            detail: RefCell::default(),
            interfaces: RefCell::default(),
            detail_request: RefCell::default(),
            source_request: RefCell::default(),
            resize: RefCell::default(),
        });
        view.init()?;
        let panel = view.clone();
        let click = Listener::new(view.root.clone().into(), "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|element| element.closest("button").ok().flatten())
                .and_then(|element| element.dyn_into::<HtmlButtonElement>().ok())
            else {
                return;
            };
            match button.get_attribute("data-module-action").as_deref() {
                Some("focus") => {
                    let _ = panel.input().and_then(|input| input.focus());
                }
                Some("clear") => {
                    if let (Ok(input), Ok(select)) = (panel.input(), panel.select()) {
                        input.set_value("");
                        select.set_value("");
                        let _ = panel.filter();
                        let _ = input.focus();
                    }
                }
                Some("source") => {
                    let _ = panel.refresh(true);
                }
                Some("detail") => {
                    let _ = panel.refresh(false);
                }
                _ => {
                    if let Some(kind) = button.get_attribute("data-installed-library-copy") {
                        let _ = panel.copy(button, &kind);
                    }
                }
            }
        })?;
        let panel = view.clone();
        let input = Listener::new(view.root.clone().into(), "input", move |event| {
            if event
                .target()
                .is_some_and(|target| target.is_instance_of::<HtmlInputElement>())
            {
                let _ = panel.filter();
            }
        })?;
        let panel = view.clone();
        let change = Listener::new(view.root.clone().into(), "change", move |event| {
            if event
                .target()
                .is_some_and(|target| target.is_instance_of::<HtmlSelectElement>())
            {
                let _ = panel.filter();
            }
        })?;
        let panel = view.clone();
        let toggle =
            Listener::with_capture(view.root.clone().into(), "toggle", true, move |event| {
                if let Some(details) = event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlDetailsElement>().ok())
                    && details.has_attribute("data-installed-source-toggle")
                    && details.open()
                {
                    let _ = panel.refresh(true);
                }
            })?;
        let panel = view.clone();
        let anchors = Listener::new(view.window.clone().into(), "hashchange", move |_| {
            panel.scroll_to_hash()
        })?;
        view.refresh(false)?;
        Ok(Self {
            view,
            _listeners: vec![click, input, change, toggle, anchors],
        })
    }
}

impl Drop for InstalledLibraryModulePanel {
    fn drop(&mut self) {
        for request in [&self.view.detail_request, &self.view.source_request] {
            if let Some(request) = request.take() {
                request.abort();
            }
        }
        if let Some((observer, _)) = self.view.resize.take() {
            observer.disconnect();
        }
    }
}
