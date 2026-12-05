mod events;
use crate::browser_prose as prose;
mod routes;

use crate::{
    archive_assets::ArchiveAssets,
    archive_chrome::{mount_archive_chrome, render_archive_icons},
    archive_details::{render_archive_inspector, render_archive_overview},
    archive_directory::ArchiveDirectory,
    archive_evidence::render_archive_evidence,
    archive_figures::mount_archive_figures,
    archive_markup::text,
    archive_navigation::{Selection, has_archive_reading_position},
    archive_process,
    archive_reading::{mount_archive_reading, reveal_proof_reading_location},
    archive_roadmap_controls::mount_archive_roadmap,
    archive_source::render_archive_source,
    browser::Listener,
    replay::mount_replay,
    source_location::wasm::{reveal_archive_source, verify_source_location},
};
use js_sys::{Array, Function, JSON, Promise, Reflect};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, Element, FocusOptions, HtmlElement, ScrollIntoViewOptions, ScrollLogicalPosition,
    Window,
};

const SOURCE_MIME: &str = "text/plain;charset=utf-8";

fn property(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: &JsValue, key: &str) -> Option<String> {
    property(value, key).as_string()
}

fn items(value: &JsValue, key: &str) -> impl Iterator<Item = JsValue> + Clone {
    let array = property(value, key).dyn_into::<Array>().unwrap_or_default();
    (0..array.length()).map(move |index| array.get(index))
}

fn js_json(value: &JsValue) -> Result<String, JsValue> {
    Ok(JSON::stringify(value)?.into())
}

fn decode<T: DeserializeOwned>(value: &JsValue) -> Result<T, JsValue> {
    serde_json::from_str(&js_json(value)?).map_err(|error| error.to_string().into())
}

fn encode(value: &impl Serialize) -> Result<JsValue, JsValue> {
    let json =
        serde_json::to_string(value).map_err(|error| JsValue::from_str(&error.to_string()))?;
    JSON::parse(&json)
}

fn data(element: &Element, name: &str) -> Option<String> {
    element.get_attribute(&format!("data-{name}"))
}

fn focus(element: &Element) -> Result<(), JsValue> {
    if let Some(element) = element.dyn_ref::<HtmlElement>() {
        let options = FocusOptions::new();
        options.set_prevent_scroll(true);
        element.focus_with_options(&options)?;
    }
    Ok(())
}

fn scroll(element: &Element, block: ScrollLogicalPosition) {
    let options = ScrollIntoViewOptions::new();
    options.set_block(block);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Location {
    view: String,
    selected: String,
    tab: String,
    return_to: Option<String>,
}

#[derive(Deserialize)]
struct RestoredLocation {
    #[serde(flatten)]
    location: Location,
    requested: bool,
    process: Selection,
}

struct State {
    location: Location,
    selection: Selection,
    source: JsValue,
    source_name: String,
    process_record: String,
    reveal_process_after_load: bool,
}

struct Record {
    id: String,
    data: JsValue,
    json: String,
    value: Value,
}

impl Record {
    fn process_version(&self) -> Option<String> {
        let summary = property(&self.data, "processSummary");
        summary
            .is_object()
            .then(|| string(&summary, "version").unwrap_or_default())
    }

    fn campaign(&self) -> bool {
        property(&self.data, "campaign").is_object()
    }
}

struct Page {
    window: Window,
    document: Document,
    root: Element,
    archive: HtmlElement,
    quickstart: HtmlElement,
    inspector: HtmlElement,
    figure_url: String,
    english: bool,
    shared: bool,
    workbench_root: String,
    records: Vec<Rc<Record>>,
    state: RefCell<State>,
    directory: OnceCell<ArchiveDirectory>,
    assets: ArchiveAssets,
    // The same process can be redrawn without serializing its complete Lean source archive again.
    decoded_process: RefCell<Option<(JsValue, Rc<Value>)>>,
    routes: RefCell<routes::Routes>,
    pause_replay: Function,
    prose: Rc<prose::Prose>,
}

impl Page {
    fn query(&self, selector: &str) -> Option<Element> {
        self.document.query_selector(selector).ok().flatten()
    }

    fn directory(&self) -> &ArchiveDirectory {
        self.directory.get().expect("archive directory mounted")
    }

    fn record(&self) -> Option<Rc<Record>> {
        let state = self.state.borrow();
        self.records
            .iter()
            .find(|record| record.id == state.location.selected)
            .cloned()
    }

    fn current(&self, record: &Record, tab: &str) -> bool {
        let state = self.state.borrow();
        state.location.selected == record.id && state.location.tab == tab
    }

    fn set_tab(&self, tab: &str) {
        self.state.borrow_mut().location.tab = tab.to_owned();
    }

    fn load_process(&self, record: &Record) -> Promise {
        self.assets
            .load_process(&record.id, record.process_version())
    }

    fn load_reading(&self, record: &Record) -> Promise {
        self.assets.load_reading(
            &record.id,
            record.process_version(),
            string(&property(&record.data, "processSummary"), "readingVersion"),
        )
    }

    fn process_data(&self, asset: &JsValue) -> Result<Rc<Value>, JsValue> {
        let mut cache = self.decoded_process.borrow_mut();
        if let Some((loaded, process)) = cache.as_ref()
            && loaded == asset
        {
            return Ok(process.clone());
        }
        let process = Rc::new(decode::<Value>(asset)?);
        *cache = Some((asset.clone(), process.clone()));
        Ok(process)
    }

    fn source_context(&self, record: &Record, state: &State) -> Result<JsValue, JsValue> {
        let context = encode(&state.selection)?;
        Reflect::set(&context, &"record".into(), &record.data)?;
        Reflect::set(&context, &"tab".into(), &state.location.tab.as_str().into())?;
        if let Some(process) = self.assets.process(&record.id) {
            Reflect::set(&context, &"process".into(), &process)?;
        }
        Ok(context)
    }

    fn write_location(&self, push: bool) -> Result<(), JsValue> {
        let record = self.record();
        let state = self.state.borrow();
        let context = record
            .as_ref()
            .map(|record| self.source_context(record, &state))
            .transpose()?;
        self.directory().write_location(
            &encode(&state.location)?,
            &encode(&state.selection)?,
            &state.source,
            &context.unwrap_or(JsValue::UNDEFINED),
            push,
        )
    }

    fn restore(self: &Rc<Self>) -> Result<(), JsValue> {
        let data = self.directory().restore_location()?;
        let restored: RestoredLocation = decode(&data)?;
        let requested = restored
            .requested
            .then(|| restored.location.selected.clone());
        {
            let mut state = self.state.borrow_mut();
            state.process_record = restored.location.selected.clone();
            state.location = restored.location;
            state.selection = restored.process;
            state.source = property(&data, "source");
            state.source_name.clear();
            state.reveal_process_after_load = false;
        }
        if let Some(record) = self.record() {
            let mut state = self.state.borrow_mut();
            if state.location.tab == "source"
                && verify_source_location(&state.source, &self.source_context(&record, &state)?)
            {
                state.source_name = string(&state.source, "name").unwrap_or_default();
            }
        }
        self.render()?;
        if let Some(requested) = requested {
            let record = self.record();
            let tab = self.state.borrow().location.tab.clone();
            let has_reading_position = tab == "reading" && has_archive_reading_position()?;
            let ready = match (&record, tab.as_str()) {
                (Some(record), "process") => self.load_process(record),
                (Some(record), "reading") => self.load_reading(record),
                _ => Promise::resolve(&JsValue::UNDEFINED),
            };
            let page = self.clone();
            spawn_local(async move {
                let _ = JsFuture::from(ready).await;
                if let Ok(ready) = page.document.fonts().ready() {
                    let _ = JsFuture::from(ready).await;
                }
                if page.state.borrow().location.selected == requested {
                    if !has_reading_position && !reveal_proof_reading_location() {
                        let _ = page.reveal_record(true);
                    }
                    if let Some(record) = record.filter(|record| page.current(record, "process")) {
                        let _ = page.reveal_source(&record, true);
                    }
                }
            });
        }
        Ok(())
    }

    fn render(self: &Rc<Self>) -> Result<(), JsValue> {
        let view = {
            let mut state = self.state.borrow_mut();
            let selected = self.directory().render(&state.location.selected);
            if selected != state.location.selected {
                state.location.selected = selected;
                state.source_name.clear();
                state.source = JsValue::UNDEFINED;
            }
            state.location.view.clone()
        };
        self.archive.set_hidden(view != "archive");
        self.quickstart.set_hidden(view != "quickstart");
        if view != "quickstart" {
            self.pause_replay.call0(&JsValue::UNDEFINED)?;
        }
        let links = self.document.query_selector_all("[data-view-link]")?;
        for index in 0..links.length() {
            if let Some(link) = links
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let active = data(&link, "view-link").as_deref() == Some(view.as_str());
                link.class_list().toggle_with_force("is-active", active)?;
                if active {
                    link.set_attribute("aria-current", "page")?;
                } else {
                    link.remove_attribute("aria-current")?;
                }
            }
        }
        self.render_inspector()?;
        self.after_render()?;
        self.write_location(false)
    }

    fn reveal_record(&self, opened: bool) -> Result<bool, JsValue> {
        if !self.mobile()
            || self.state.borrow().location.view != "archive"
            || self.record().is_none()
        {
            return Ok(false);
        }
        let list_hidden = self.archive.class_list().contains("reading-process");
        if !opened || !list_hidden {
            focus(&self.inspector)?;
            if !list_hidden {
                scroll(&self.inspector, ScrollLogicalPosition::Start);
            }
        }
        Ok(true)
    }

    fn mobile(&self) -> bool {
        self.window
            .match_media("(max-width: 700px)")
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }

    fn after_render(self: &Rc<Self>) -> Result<(), JsValue> {
        render_archive_icons()?;
        mount_archive_roadmap()?;
        self.mount_routes()?;
        mount_archive_reading(self.prose.typeset(&self.inspector)?)?;
        mount_archive_figures(self.figure_url.clone())
    }

    fn render_inspector(self: &Rc<Self>) -> Result<(), JsValue> {
        let Some(record) = self.record() else {
            self.archive.class_list().remove_1("reading-process")?;
            self.root.class_list().remove_1("reading-proof")?;
            self.inspector.set_inner_html(&render_archive_inspector(
                "",
                "",
                "",
                "",
                "",
                "",
                self.english,
            )?);
            return Ok(());
        };
        let (tab, view, return_to) = {
            let mut state = self.state.borrow_mut();
            let location = &mut state.location;
            if (location.tab == "process" && record.process_version().is_none())
                || (location.tab == "reading" && !record.campaign())
            {
                location.tab = "overview".into();
            }
            (
                location.tab.clone(),
                location.view.clone(),
                location.return_to.clone(),
            )
        };
        self.archive.class_list().toggle_with_force(
            "reading-process",
            matches!(tab.as_str(), "process" | "reading"),
        )?;
        self.root
            .class_list()
            .toggle_with_force("reading-proof", view == "archive" && tab == "reading")?;
        let path = if self.english { "../" } else { "" };
        let panel = match tab.as_str() {
            "reading" => self.reading_view(&record)?,
            "overview" => render_archive_overview(&record.json, self.english, path)?,
            "source" => self.source_view(&record, false)?,
            "process" => self.process_view(&record)?,
            _ => render_archive_evidence(&record.json, self.english, path)?,
        };
        let title = record
            .campaign()
            .then(|| {
                let localized;
                let display = if self.english {
                    localized = property(&record.data, "en");
                    &localized
                } else {
                    &record.data
                };
                string(display, "subtitle").filter(|subtitle| !subtitle.is_empty())
            })
            .flatten()
            .or_else(|| string(&record.data, "title"))
            .unwrap_or_default();
        self.inspector.set_inner_html(&render_archive_inspector(
            &record.json,
            &title,
            &tab,
            return_to.as_deref().unwrap_or_default(),
            &self.workbench_root,
            &panel,
            self.english,
        )?);
        if tab == "source" && self.assets.sources(&record.id).is_some() {
            let page = self.clone();
            let reveal = Closure::once_into_js(move || {
                if page.current(&record, "source") {
                    let _ = page.reveal_source(&record, false);
                }
            });
            self.window
                .request_animation_frame(reveal.unchecked_ref())?;
        } else if tab == "process" {
            self.reveal_process_step();
            self.reveal_source(&record, false)?;
        }
        Ok(())
    }

    fn selected_source(&self, record: &Record) -> (String, Option<String>) {
        let default = match string(&record.data, "status").as_deref() {
            Some("official_accepted" | "locally_verified") => "Submission.lean",
            _ => "Challenge.lean",
        };
        let selected = self.state.borrow().source_name.clone();
        let mut names = items(&record.data, "sources").filter_map(|source| string(&source, "name"));
        let first = names.clone().next();
        let name = names
            .clone()
            .find(|name| name == &selected)
            .or_else(|| names.find(|name| name == default))
            .or(first)
            .unwrap_or_default();
        let code = self
            .assets
            .sources(&record.id)
            .map(|sources| string(&sources, &name).unwrap_or_default());
        (name, code)
    }

    fn source_view(self: &Rc<Self>, record: &Rc<Record>, failed: bool) -> Result<String, JsValue> {
        let (name, code) = self.selected_source(record);
        self.state.borrow_mut().source_name.clone_from(&name);
        if code.is_none() && !failed {
            let ready = self.assets.load_sources(&record.id);
            let page = self.clone();
            let record = record.clone();
            spawn_local(async move {
                let failed = JsFuture::from(ready).await.is_err();
                if page.current(&record, "source")
                    && let Some(panel) = page.query("#detail-panel")
                {
                    let result = page.source_view(&record, failed).and_then(|html| {
                        panel.set_inner_html(&html);
                        page.after_render()?;
                        if !failed {
                            page.reveal_source(&record, false)?;
                        }
                        Ok(())
                    });
                    report(result);
                }
            });
        }
        render_archive_source(
            &record.json,
            &name,
            code,
            failed,
            self.english,
            if self.english { "../" } else { "" },
        )
    }

    fn reveal_source(&self, record: &Record, focus_checked: bool) -> Result<(), JsValue> {
        let state = self.state.borrow();
        if state.location.tab == "source" || !state.source.is_undefined() {
            reveal_archive_source(
                &state.source,
                &self.source_context(record, &state)?,
                focus_checked,
            )?;
        }
        Ok(())
    }

    fn error(&self, reading: bool) -> String {
        let message = if reading {
            text(
                self.english,
                "证明阅读内容载入失败，请重新打开此视图重试。",
                "The proof reading could not be loaded. Reopen this view to retry.",
            )
        } else {
            text(
                self.english,
                "解题过程载入失败，请重新打开此视图重试。",
                "The research process could not be loaded. Reopen this view to retry.",
            )
        };
        format!(r#"<p role="status">{message}</p>"#)
    }

    fn loading(&self, reading: bool) -> String {
        let message = if reading {
            text(
                self.english,
                "正在载入接受证明…",
                "Loading the accepted proof…",
            )
        } else {
            text(
                self.english,
                "正在载入解题过程…",
                "Loading the research process…",
            )
        };
        format!(r#"<p class="source-loading" role="status">{message}</p>"#)
    }

    fn reading_content(&self, record: &Record, process: &JsValue) -> Result<String, JsValue> {
        let href = if self.shared {
            if self.english { "../../" } else { "../" }
        } else {
            ""
        };
        crate::proof_solution::render(
            &record.value,
            self.process_data(process)?.as_ref(),
            self.english,
            href,
        )
    }

    fn reading_view(self: &Rc<Self>, record: &Rc<Record>) -> Result<String, JsValue> {
        if let Some(process) = self.assets.reading(&record.id)
            && self.prose.ready()
        {
            return self.reading_content(record, &process);
        }
        let prepared = self.prose.prepare();
        let ready = Promise::all(&Array::of2(&self.load_reading(record), &prepared));
        let page = self.clone();
        let record = record.clone();
        spawn_local(async move {
            let ready = JsFuture::from(ready).await;
            if page.current(&record, "reading")
                && let Some(panel) = page.query("#detail-panel")
            {
                let result = match ready.ok().and_then(|_| page.assets.reading(&record.id)) {
                    Some(process) => page.reading_content(&record, &process),
                    None => Ok(page.error(true)),
                };
                report(result.and_then(|html| {
                    panel.set_inner_html(&html);
                    page.after_render()
                }));
            }
        });
        Ok(self.loading(true))
    }

    fn process_view(self: &Rc<Self>, record: &Rc<Record>) -> Result<String, JsValue> {
        {
            let mut state = self.state.borrow_mut();
            if state.process_record != record.id {
                state.process_record.clone_from(&record.id);
                state.selection = Selection::default();
            }
        }
        let Some(process) = self.assets.process(&record.id) else {
            let ready = self.load_process(record);
            let page = self.clone();
            let record = record.clone();
            spawn_local(async move {
                let failed = JsFuture::from(ready).await.is_err();
                if page.current(&record, "process")
                    && let Some(panel) = page.query("#detail-panel")
                {
                    let result = if failed {
                        Ok(page.error(false))
                    } else {
                        page.process_view(&record)
                    };
                    report(result.and_then(|html| {
                        panel.set_inner_html(&html);
                        page.after_render()?;
                        page.write_location(false)?;
                        page.reveal_process_step();
                        page.reveal_source(&record, false)?;
                        if !failed {
                            page.reveal_pending_process()?;
                        }
                        Ok(())
                    }));
                }
            });
            return Ok(self.loading(false));
        };
        let process = self.process_data(&process)?;
        let selection = {
            let mut state = self.state.borrow_mut();
            let selection = &mut state.selection;
            let run = archive_process::select_run(
                &record.value,
                crate::archive_research_evidence::items(&process, "runs"),
                &selection.run,
            )
            .map(|(_, run)| run)
            .unwrap_or(&Value::Null);
            if selection.view != "global" {
                selection.run = run["runId"].as_str().unwrap_or_default().to_owned();
            }
            if !selection.task.is_empty()
                && !crate::archive_research_evidence::items(run, "tasks")
                    .iter()
                    .any(|task| task["id"].as_str() == Some(selection.task.as_str()))
            {
                selection.task.clear();
            }
            selection.clone()
        };
        let pane = archive_process::render(&record.value, &process, &selection, self.english)?;
        self.state.borrow_mut().selection.node = pane.node;
        Ok(pane.html)
    }

    fn refresh_process(
        self: &Rc<Self>,
        record: &Rc<Record>,
        target: Option<&Element>,
    ) -> Result<(), JsValue> {
        let scroll_top = self
            .query("#process-step-list")
            .map_or(0, |list| list.scroll_top());
        let target = target.and_then(|target| {
            target
                .get_attribute_names()
                .iter()
                .filter_map(|name| name.as_string())
                .find(|name| name.starts_with("data-process-"))
                .and_then(|name| target.get_attribute(&name).map(|value| (name, value)))
        });
        if self.state.borrow().location.tab != "process" {
            self.set_tab("process");
            self.render_inspector()?;
        } else if let Some(panel) = self.query("#detail-panel") {
            panel.set_inner_html(&self.process_view(record)?);
        }
        self.after_render()?;
        self.write_location(false)?;
        if let Some(list) = self.query("#process-step-list") {
            list.set_scroll_top(scroll_top);
        }
        self.reveal_process_step();
        if self.current(record, "process") {
            self.reveal_source(record, false)?;
        }
        if let Some((name, value)) = target {
            let value = web_sys::css::escape(&value);
            if let Some(target) = self.query(&format!(r#"#detail-panel [{name}="{value}"]"#)) {
                focus(&target)?;
            }
        }
        Ok(())
    }

    fn reveal_process_step(&self) {
        if let Some(list) = self.query("#process-step-list")
            && let Ok(Some(selected)) = list.query_selector(r#"[aria-pressed="true"]"#)
        {
            let item = selected.get_bounding_client_rect();
            let viewport = list.get_bounding_client_rect();
            if item.top() < viewport.top() || item.bottom() > viewport.bottom() {
                let offset = item.top()
                    - viewport.top()
                    - (f64::from(list.client_height()) - item.height()) / 2.0;
                list.set_scroll_top((f64::from(list.scroll_top()) + offset) as i32);
            }
        }
    }

    fn reveal_pending_process(&self) -> Result<(), JsValue> {
        let pending = self.state.borrow().reveal_process_after_load;
        if pending && let Some(toolbar) = self.query(".process-view-toolbar") {
            self.state.borrow_mut().reveal_process_after_load = false;
            scroll(&toolbar, ScrollLogicalPosition::Start);
            if let Some(heading) = toolbar.query_selector("h4")? {
                heading.set_attribute("tabindex", "-1")?;
                focus(&heading)?;
            }
        }
        Ok(())
    }
}

thread_local! {
    static MOUNTED: Cell<Vec<Listener>> = const { Cell::new(Vec::new()) };
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

#[wasm_bindgen]
pub fn mount_archive_page(catalog: JsValue, figures: &str, math: &str) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing archive window")?;
    let document = window.document().ok_or("Missing archive document")?;
    let root = document.document_element().ok_or("Missing archive root")?;
    let body = document.body().ok_or("Missing archive body")?;
    let element = |id: &str| -> Result<HtmlElement, JsValue> {
        Ok(document
            .get_element_by_id(id)
            .ok_or_else(|| format!("Missing archive element #{id}"))?
            .dyn_into::<HtmlElement>()?)
    };
    let archive = element("archive-view")?;
    let quickstart = element("quickstart-view")?;
    let inspector = element("inspector")?;
    let english = root
        .get_attribute("lang")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("en");
    let relative = if english { "../" } else { "" };
    let snapshot_at = string(&catalog, "snapshotAt").ok_or("Missing archive snapshot time")?;
    let records = items(&catalog, "records")
        .map(|mut data| {
            if english && let Ok(localized) = property(&data, "en").dyn_into::<js_sys::Object>() {
                data = js_sys::Object::assign_many(
                    &js_sys::Object::new(),
                    &[data.unchecked_into(), localized],
                )?
                .into();
            }
            let json = js_json(&data)?;
            let value = serde_json::from_str(&json).map_err(|error| error.to_string())?;
            Ok(Rc::new(Record {
                id: string(&data, "id").ok_or("Missing archive record ID")?,
                json,
                value,
                data,
            }))
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    let directory_records: Array = records.iter().map(|record| record.data.clone()).collect();
    let records_json = js_json(directory_records.as_ref())?;
    let selected = records
        .iter()
        .find(|record| string(&record.data, "status").as_deref() == Some("official_accepted"))
        .or_else(|| records.first())
        .map(|record| record.id.clone())
        .unwrap_or_default();
    root.class_list().add_1("js")?;
    let prose = prose::Prose::new(window.clone(), document.clone(), relative, math)?;
    let page = Rc::new(Page {
        window,
        document,
        root,
        archive,
        quickstart,
        inspector,
        english,
        records,
        figure_url: format!("{relative}data/proof-figures.js?v={figures}"),
        shared: body.class_list().contains("shared-classics"),
        workbench_root: data(&body, "workbench-root").unwrap_or_default(),
        state: RefCell::new(State {
            location: Location {
                view: "archive".into(),
                selected,
                tab: "overview".into(),
                return_to: None,
            },
            selection: Selection::default(),
            source: JsValue::UNDEFINED,
            source_name: String::new(),
            process_record: String::new(),
            reveal_process_after_load: false,
        }),
        directory: OnceCell::new(),
        assets: ArchiveAssets::new(english),
        decoded_process: RefCell::new(None),
        routes: RefCell::new(routes::Routes::default()),
        pause_replay: mount_replay(english)?,
        prose,
    });
    let weak = Rc::downgrade(&page);
    let update = Closure::<dyn Fn(JsValue)>::new(move |proof: JsValue| {
        if let Some(page) = weak.upgrade() {
            if let Some(proof) = proof.as_string() {
                let mut state = page.state.borrow_mut();
                state.location.selected = proof;
                state.source_name.clear();
                state.source = JsValue::UNDEFINED;
            }
            report(page.render());
        }
    });
    let directory = ArchiveDirectory::new(
        &records_json,
        &snapshot_at,
        english,
        update.into_js_value().unchecked_into(),
    )?;
    let _ = page.directory.set(directory);
    let listeners = page.listen()?;
    MOUNTED.replace(listeners);
    page.restore()?;
    mount_archive_chrome()
}
