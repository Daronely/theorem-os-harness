mod events;
mod navigation;

#[cfg(feature = "workbench")]
use crate::workbench_explanation::HostedExplanation;
use crate::{
    archive_chrome::lucide_icon,
    browser::Listener,
    explanation_chrome::ExplanationChrome,
    explanation_lean::ExplanationLean,
    explanation_view::ExplanationView,
    workbench_messages::{english, translate},
    workbench_presentation::{Locale, localize_document},
};
use js_sys::{Array, Date, JSON, Object, Reflect};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeSet,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
#[cfg(feature = "workbench")]
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Blob, BlobPropertyBag, Document, Element, HtmlDialogElement, HtmlElement, ScrollBehavior,
    ScrollToOptions, Url, UrlSearchParams, Window,
};

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
struct StepRef {
    section: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<u32>,
    #[serde(default)]
    statement: bool,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Span {
    line: usize,
    start: u32,
    end: u32,
}

#[derive(Deserialize)]
struct LineSelection {
    #[serde(flatten)]
    reference: StepRef,
    gap: Option<u32>,
}

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(value: &JsValue, name: &str) -> String {
    field(value, name).as_string().unwrap_or_default()
}

fn present(value: &JsValue) -> bool {
    !value.is_null() && !value.is_undefined()
}

fn object(fields: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (key, value) in fields {
        Reflect::set(&object, &(*key).into(), value).expect("plain reader object");
    }
    object.into()
}

fn indexes(values: &BTreeSet<u32>) -> JsValue {
    values
        .iter()
        .copied()
        .map(JsValue::from)
        .collect::<Array>()
        .into()
}

fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| error.to_string().into())
}

fn js_json(value: &JsValue) -> Result<String, JsValue> {
    Ok(JSON::stringify(value)?.as_string().unwrap_or_default())
}

fn data(element: &Element, key: &str) -> String {
    element
        .get_attribute(&format!("data-{key}"))
        .unwrap_or_default()
}

fn ref_of(element: &Element) -> Option<StepRef> {
    Some(StepRef {
        section: element
            .get_attribute("data-section")
            .or_else(|| element.get_attribute("data-anchor"))?
            .parse()
            .ok()?,
        step: data(element, "step").parse().ok(),
        statement: element.has_attribute("data-statement"),
    })
}

struct Reader {
    owner: Weak<RefCell<Self>>,
    window: Window,
    document: Document,
    prose: HtmlElement,
    lean_scroll: HtmlElement,
    split: Element,
    contents: Element,
    head: Element,
    dialog_element: HtmlDialogElement,
    locale: Locale,
    chrome: ExplanationChrome,
    view: ExplanationView,
    lean: Option<ExplanationLean>,
    #[cfg(feature = "workbench")]
    hosted: Option<HostedExplanation>,
    #[cfg(feature = "workbench")]
    _snapshot: Option<Closure<dyn FnMut(JsValue)>>,
    _route_toggle: Closure<dyn FnMut(bool)>,
    _route_select: Closure<dyn FnMut(String)>,
    _route_open: Closure<dyn FnMut(String)>,
    listeners: Vec<Listener>,
    offline: bool,
    run_id: String,
    target: String,
    language: String,
    linked: String,
    overview: JsValue,
    explanation: JsValue,
    explained: JsValue,
    painted: JsValue,
    contents_document: JsValue,
    document_error: JsValue,
    active: Option<StepRef>,
    gap: Option<u32>,
    pinned: Vec<Span>,
    chosen: BTreeSet<u32>,
    opened: BTreeSet<u32>,
    outline: bool,
    node: Option<String>,
    route_open: bool,
    compare: bool,
    pane_lean: bool,
    sync: bool,
    dialog: Option<String>,
    depth: u32,
    returning: bool,
    busy: bool,
    error: JsValue,
    pending_navigation: Option<navigation::Entry>,
    report: Option<(String, String)>,
    toast_timer: Option<i32>,
}

thread_local! {
    static READER: RefCell<Option<Rc<RefCell<Reader>>>> = const { RefCell::new(None) };
}

fn handle(owner: &Weak<RefCell<Reader>>, action: impl FnOnce(&mut Reader) -> Result<(), JsValue>) {
    if let Some(reader) = owner.upgrade()
        && let Ok(mut reader) = reader.try_borrow_mut()
        && let Err(error) = action(&mut reader)
    {
        web_sys::console::error_1(&error);
    }
}

fn handle_page(action: impl FnOnce(&mut Reader) -> Result<(), JsValue>) {
    let owner = READER.with(|page| page.borrow().as_ref().map(Rc::downgrade));
    if let Some(owner) = owner {
        handle(&owner, action);
    }
}

impl Reader {
    fn new(
        window: Window,
        document: Document,
        locale: Locale,
        offline: bool,
    ) -> Result<Self, JsValue> {
        let element = |id| {
            document
                .get_element_by_id(id)
                .ok_or_else(|| JsValue::from_str(id))
        };
        let route_toggle = {
            Closure::<dyn FnMut(bool)>::new(move |open| {
                handle_page(|reader| {
                    reader.route_open = open;
                    Ok(())
                })
            })
        };
        let route_select = {
            Closure::<dyn FnMut(String)>::new(move |id: String| {
                handle_page(|reader| {
                    if reader.node.as_deref() != Some(&id) {
                        reader.node = Some(id);
                        reader.write_link()?;
                    }
                    Ok(())
                })
            })
        };
        let route_open = {
            Closure::<dyn FnMut(String)>::new(move |target: String| {
                handle_page(|reader| reader.open_route_target(&target))
            })
        };
        let is_english = locale == Locale::English;
        let view = ExplanationView::new(
            is_english,
            route_toggle
                .as_ref()
                .unchecked_ref::<js_sys::Function>()
                .clone(),
            route_select
                .as_ref()
                .unchecked_ref::<js_sys::Function>()
                .clone(),
            route_open
                .as_ref()
                .unchecked_ref::<js_sys::Function>()
                .clone(),
        )?;
        let linked = window.location().hash()?;
        Ok(Self {
            owner: Weak::new(),
            prose: element("explain-prose")?.unchecked_into(),
            lean_scroll: element("explain-lean")?.unchecked_into(),
            contents: element("explain-contents-rail")?,
            head: element("explain-prose-head")?,
            split: element("explain-split")?,
            dialog_element: element("explain-dialog")?.unchecked_into(),
            window,
            document,
            locale,
            view,
            linked,
            offline,
            chrome: ExplanationChrome::new(is_english)?,
            lean: None,
            #[cfg(feature = "workbench")]
            hosted: None,
            #[cfg(feature = "workbench")]
            _snapshot: None,
            _route_toggle: route_toggle,
            _route_select: route_select,
            _route_open: route_open,
            listeners: Vec::new(),
            run_id: String::new(),
            target: String::new(),
            language: locale.code().into(),
            overview: JsValue::UNDEFINED,
            explanation: JsValue::UNDEFINED,
            explained: JsValue::UNDEFINED,
            painted: JsValue::UNDEFINED,
            contents_document: JsValue::UNDEFINED,
            document_error: JsValue::UNDEFINED,
            active: None,
            gap: None,
            pinned: Vec::new(),
            chosen: BTreeSet::new(),
            opened: BTreeSet::new(),
            outline: false,
            node: None,
            route_open: false,
            compare: false,
            pane_lean: false,
            sync: true,
            dialog: None,
            depth: 0,
            returning: false,
            busy: false,
            error: JsValue::UNDEFINED,
            pending_navigation: None,
            report: None,
            toast_timer: None,
        })
    }

    fn element(&self, id: &str) -> Result<HtmlElement, JsValue> {
        self.document
            .get_element_by_id(id)
            .ok_or_else(|| JsValue::from_str(id))
            .map(JsCast::unchecked_into)
    }

    fn localized(&self, key: &str, args: &[&str]) -> String {
        translate(self.locale == Locale::English, key, args)
    }

    fn narrow(&self) -> bool {
        self.media("(max-width: 900px)")
    }

    fn media(&self, query: &str) -> bool {
        self.window
            .match_media(query)
            .ok()
            .flatten()
            .is_some_and(|query| query.matches())
    }

    fn frame(
        &self,
        action: impl FnOnce(&mut Self) -> Result<(), JsValue> + 'static,
    ) -> Result<(), JsValue> {
        let owner = self.owner.clone();
        let closure = Closure::once_into_js(move || handle(&owner, action));
        self.window
            .request_animation_frame(closure.unchecked_ref())?;
        Ok(())
    }

    fn mount_proof(&mut self, proof: &str) -> Result<(), JsValue> {
        let lean = ExplanationLean::mount(
            &self.element("explain-lean-code")?.into(),
            proof,
            self.offline,
        )?;
        self.element("explain-lean-count")?.set_text_content(Some(
            &self.localized("{0} 行", &[&lean.row_count().to_string()]),
        ));
        self.lean = Some(lean);
        self.element("explain-loading")?.set_hidden(true);
        self.element("explain-content")?.set_hidden(false);
        Ok(())
    }

    fn sync_document(&mut self) -> Result<bool, JsValue> {
        if Object::is(&self.painted, &self.explained) {
            return Ok(false);
        }
        let json = if present(&self.explained) {
            js_json(&self.explained)?
        } else {
            String::new()
        };
        if let Some(lean) = &mut self.lean {
            lean.set_document(&json)?;
        }
        if !present(&self.explained) {
            self.pinned.clear();
        }
        self.painted = self.explained.clone();
        Ok(true)
    }

    fn draw(&mut self) -> Result<(), JsValue> {
        if !present(&self.overview) {
            return Ok(());
        }
        let explained = present(&self.explained);
        if explained && !self.linked.is_empty() {
            return self.open_linked();
        }
        let layout = if self.compare || !explained {
            "compare"
        } else {
            "read"
        };
        let layout_changed = data(&self.split, "layout") != layout && !self.narrow();
        let reading = if layout_changed {
            self.reading_position()?
        } else {
            None
        };
        if layout_changed && let Some(lean) = &self.lean {
            lean.reset_scroll_driver();
        }
        let reading_section = if self.dialog.as_deref() == Some("contents") {
            self.lean
                .as_ref()
                .and_then(ExplanationLean::section_at_reading_position)
        } else {
            None
        };
        self.sync_document()?;
        let fragment = self
            .lean
            .as_ref()
            .and_then(ExplanationLean::fragment_step)
            .map(|json| JSON::parse(&json))
            .transpose()?;
        let active = self.active.map(|reference| {
            object(&[
                ("section", reference.section.into()),
                ("step", reference.step.into()),
                ("statement", reference.statement.into()),
            ])
        });
        let report = self.report.as_ref().map(|(href, filename)| {
            object(&[
                ("href", href.as_str().into()),
                ("filename", filename.as_str().into()),
            ])
        });
        let view = object(&[
            ("overview", self.overview.clone()),
            ("target", self.target.as_str().into()),
            ("language", self.language.as_str().into()),
            ("pane", if self.pane_lean { "lean" } else { "prose" }.into()),
            ("compare", self.compare.into()),
            ("sync", self.sync.into()),
            ("report", report.unwrap_or(JsValue::UNDEFINED)),
            ("explanation", self.explanation.clone()),
            ("document", self.explained.clone()),
            ("documentError", self.document_error.clone()),
            ("active", active.unwrap_or(JsValue::UNDEFINED)),
            ("gap", self.gap.into()),
            ("chosen", indexes(&self.chosen)),
            ("step", fragment.unwrap_or(JsValue::UNDEFINED)),
            (
                "detail",
                if self.outline { "outline" } else { "steps" }.into(),
            ),
            ("opened", indexes(&self.opened)),
            ("node", self.node.as_deref().into()),
            ("routeOpen", self.route_open.into()),
            ("dialog", self.dialog.as_deref().into()),
            ("readingSection", reading_section.into()),
            ("busy", self.busy.into()),
            ("error", self.error.clone()),
            ("canReturn", (self.depth > 0 && explained).into()),
            ("now", Date::now().into()),
        ]);
        self.chrome.draw(&view)?;
        self.view.draw(&view)?;
        self.split
            .set_attribute("data-pane", if self.pane_lean { "lean" } else { "prose" })?;
        self.split.set_attribute("data-layout", layout)?;
        if !Object::is(&self.contents_document, &self.explained) {
            self.chrome.draw_contents(&self.explained)?;
            if let Some(lean) = &self.lean {
                lean.refresh_contents()?;
            }
            self.contents_document = self.explained.clone();
        }
        if let Some((anchor, offset)) = reading
            && anchor.is_connected()
        {
            self.restore_reading_anchor(&anchor, offset);
        }
        if let Some(lean) = &mut self.lean {
            lean.queue_contents_position();
            lean.select(
                self.active.map(|item| item.section),
                self.active.and_then(|item| item.step),
                self.active.is_some_and(|item| item.statement),
                self.gap,
            );
        }
        if !explained {
            self.mark_use(None)?;
        }
        self.draw_dialog()
    }

    fn draw_dialog(&self) -> Result<(), JsValue> {
        let dialog = &self.dialog_element;
        let contents = self.dialog.as_deref() == Some("contents");
        dialog
            .class_list()
            .toggle_with_force("is-contents", contents)?;
        if self.dialog.is_some() {
            dialog.set_attribute("aria-labelledby", "explain-dialog-heading")?;
            if !dialog.open() {
                dialog.show_modal()?;
                if contents
                    && let Some(lean) = &self.lean
                    && let Some(list) = dialog.query_selector(".explain-contents-list")?
                    && let Some(item) = list.query_selector("[aria-current=location]")?
                {
                    lean.reveal_contents_item(&list, &item);
                }
            }
        } else {
            dialog.remove_attribute("aria-labelledby")?;
            if dialog.open() {
                dialog.close();
            }
        }
        Ok(())
    }

    fn mark_use(&mut self, spans: Option<&[Span]>) -> Result<(), JsValue> {
        if let Some(lean) = &mut self.lean {
            lean.highlight(
                &serde_json::to_string(spans.unwrap_or(&self.pinned)).expect("numeric spans"),
            )?;
        }
        Ok(())
    }

    fn ref_start(&self, reference: StepRef) -> Option<usize> {
        self.lean.as_ref()?.ref_start(
            reference.section as usize,
            reference.step.map(|step| step as usize),
            reference.statement,
        )
    }

    fn reveal_line(&self, line: usize, span: Option<Span>) -> Result<(), JsValue> {
        if let Some(lean) = &self.lean {
            lean.reveal_line(line, span.map(|span| span.start), span.map(|span| span.end))?;
        }
        Ok(())
    }

    fn reveal_step(&self, reference: StepRef) {
        if let Some(anchor) = self.anchor_of(reference) {
            if let Some(lean) = &self.lean {
                lean.hold_scroll_sync();
            }
            let top = anchor.get_bounding_client_rect().top()
                - self.prose.get_bounding_client_rect().top()
                + f64::from(self.prose.scroll_top());
            let options = ScrollToOptions::new();
            options.set_top((top - 16.0).max(0.0));
            options.set_behavior(if self.media("(prefers-reduced-motion: no-preference)") {
                ScrollBehavior::Smooth
            } else {
                ScrollBehavior::Auto
            });
            self.prose.scroll_to_with_scroll_to_options(&options);
        }
    }

    fn show_lean(&mut self) {
        if self.narrow() {
            self.pane_lean = true;
        } else {
            self.compare = true;
        }
    }

    fn select(
        &mut self,
        reference: StepRef,
        show_lean: bool,
        gap: Option<u32>,
        spans: Vec<Span>,
    ) -> Result<(), JsValue> {
        if !present(&self.explained) {
            return Ok(());
        }
        let single_pane = self.narrow();
        let previous = if show_lean {
            &self.prose
        } else {
            &self.lean_scroll
        };
        let move_focus = single_pane
            && self.pane_lean != show_lean
            && previous.contains(
                self.document
                    .active_element()
                    .as_deref()
                    .map(|element| element.as_ref()),
            );
        self.active = Some(reference);
        self.gap = gap;
        self.chosen.clear();
        self.sync_document()?;
        if let Some(lean) = &mut self.lean {
            lean.reset_fragment();
        }
        if reference.step.is_some() {
            self.opened.insert(reference.section);
        }
        self.write_link()?;
        let span = spans.first().copied();
        self.pinned = spans;
        self.mark_use(None)?;
        if show_lean {
            self.show_lean();
        } else if single_pane {
            self.pane_lean = false;
        }
        self.draw()?;
        if reference.statement
            && let Some(anchor) = self.anchor_of(reference)
            && let Some(details) = anchor.query_selector(".explain-statement-details")?
        {
            details.set_attribute("open", "")?;
        }
        let line = show_lean.then(|| {
            span.map(|span| span.line)
                .or(gap.map(|line| line as usize))
                .or_else(|| self.ref_start(reference))
                .unwrap_or(1)
        });
        self.frame(move |reader| {
            if let Some(line) = line {
                reader.reveal_line(line, span)?;
            } else {
                reader.reveal_step(reference);
            }
            if move_focus {
                focus(if show_lean {
                    &reader.lean_scroll
                } else {
                    &reader.prose
                })?;
            }
            Ok(())
        })
    }

    fn open_route_target(&mut self, target: &str) -> Result<(), JsValue> {
        let parts: Vec<_> = target.split(':').collect();
        let (section, step) = match parts.as_slice() {
            ["section", section] => (section.parse().ok(), None),
            ["step", section, step] => (section.parse().ok(), step.parse::<u32>().ok()),
            _ => return Ok(()),
        };
        let Some(section) = section else {
            return Ok(());
        };
        let declaration = Array::from(&field(&self.explained, "sections")).get(section);
        if !present(&declaration)
            || step.is_some_and(|index| {
                !present(&Array::from(&field(&declaration, "steps")).get(index))
            })
        {
            return Ok(());
        }
        let reference = StepRef {
            section,
            step,
            statement: false,
        };
        self.opened.insert(section);
        self.select(reference, false, None, Vec::new())?;
        self.frame(move |reader| {
            focus(&reader.element(&format!("explain-section-{section}"))?)?;
            if !reader.narrow()
                && let Some(line) = reader.ref_start(reference)
            {
                reader.reveal_line(line, None)?;
            }
            Ok(())
        })
    }

    fn open_explanation(&mut self, target: String, language: String) -> Result<(), JsValue> {
        self.target = target;
        self.language = language;
        self.active = None;
        self.gap = None;
        self.document_error = JsValue::UNDEFINED;
        self.opened.clear();
        self.node = None;
        self.route_open = false;
        self.compare = false;
        self.chosen.clear();
        self.pinned.clear();
        if let Some(lean) = &mut self.lean {
            lean.reset_fragment();
        }
        self.prose.set_scroll_top(0);
        #[cfg(feature = "workbench")]
        if let Some(hosted) = &self.hosted {
            hosted.select(self.target.clone(), self.language.clone());
            return Ok(());
        }
        self.draw()
    }

    fn toast(&mut self, message: &str) -> Result<(), JsValue> {
        let target = self.element("explain-toast")?;
        target.set_text_content(Some(message));
        target.set_hidden(false);
        if let Some(timer) = self.toast_timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        let callback = Closure::once_into_js(move || target.set_hidden(true));
        self.toast_timer = Some(
            self.window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    callback.unchecked_ref(),
                    3000,
                )?,
        );
        Ok(())
    }

    #[cfg(feature = "workbench")]
    fn show_hosted(&mut self, snapshot: &JsValue) -> Result<(), JsValue> {
        self.explanation = field(snapshot, "explanation");
        self.explained = field(snapshot, "document");
        self.document_error = field(snapshot, "documentError");
        self.busy = field(snapshot, "busy") == true;
        let result = field(snapshot, "result");
        let notice = field(&result, "notice");
        let error = field(&result, "error");
        let visible = field(&result, "visible") == true;
        if let Some(notice) = notice.as_string() {
            self.dialog = None;
            self.error = JsValue::UNDEFINED;
            if field(&result, "operation") == "delete" && visible {
                self.active = None;
                self.gap = None;
                self.compare = false;
                self.chosen.clear();
                self.pinned.clear();
                if let Some(lean) = &mut self.lean {
                    lean.reset_fragment();
                }
            }
            self.toast(&notice)?;
        } else if present(&error) {
            if visible {
                self.error = error;
            } else {
                self.dialog = None;
            }
        } else if self.busy {
            self.error = JsValue::UNDEFINED;
        }
        if self.restore_pending_navigation()? {
            return Ok(());
        }
        self.draw()
    }

    fn read_report(&mut self, report: &JsValue) -> Result<(), JsValue> {
        self.explained = field(report, "document");
        let explained = &self.explained;
        let target = text(explained, "target");
        let language = text(explained, "language");
        let title = text(report, "title");
        let proof = text(report, "proof");
        let run = object(&[
            ("id", "report".into()),
            ("title", title.as_str().into()),
            ("proof", proof.as_str().into()),
            ("environment", field(report, "environment")),
            ("providerId", "".into()),
            ("model", field(explained, "model")),
            ("effort", field(explained, "effort")),
        ]);
        self.explanation = object(&[
            ("id", "report".into()),
            ("runId", "report".into()),
            ("status", "approved".into()),
            ("target", target.as_str().into()),
            ("language", language.as_str().into()),
            ("createdAt", "".into()),
            ("updatedAt", "".into()),
            ("model", field(explained, "model")),
            ("effort", field(explained, "effort")),
            ("maxRunSeconds", 0.into()),
            ("maxTotalTokens", 0.into()),
        ]);
        self.overview = object(&[
            ("run", run),
            (
                "targets",
                Array::of1(&object(&[
                    ("name", target.as_str().into()),
                    (
                        "declarations",
                        field(&field(explained, "metrics"), "declarations"),
                    ),
                ]))
                .into(),
            ),
            ("explanations", Array::of1(&self.explanation).into()),
            (
                "generation",
                object(&[("available", false.into()), ("reason", "runtime".into())]),
            ),
        ]);
        let options = BlobPropertyBag::new();
        options.set_type("text/markdown;charset=utf-8");
        let blob = Blob::new_with_str_sequence_and_options(
            &Array::of1(&field(report, "markdown")),
            &options,
        )?;
        self.report = Some((
            Url::create_object_url_with_blob(&blob)?,
            text(report, "filename"),
        ));
        self.element("explain-back")?.set_hidden(true);
        if let Some(brand) = self.document.query_selector(".brand")? {
            brand.remove_attribute("href")?;
        }
        let mut default_title = String::new();
        let mut separator = false;
        for char in target.chars() {
            if char.is_ascii_alphanumeric() || matches!(char, '_' | '-') {
                default_title.push(char);
                separator = false;
            } else if !separator {
                default_title.push('_');
                separator = true;
            }
            if default_title.len() == 128 {
                break;
            }
        }
        let named = title != default_title;
        self.set_title(if named { &title } else { &target });
        let label = self.element("explain-run-title")?;
        label.set_text_content(named.then_some(&title));
        label.set_hidden(!named);
        self.mount_proof(&proof)?;
        self.choose(target, language)
    }

    fn set_title(&self, title: &str) {
        self.document.set_title(&format!(
            "{title} · {} · TheoremOS",
            self.localized("证明讲解", &[])
        ));
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some((url, _)) = &self.report {
            let _ = Url::revoke_object_url(url);
        }
        if let Some(timer) = self.toast_timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }
}

fn focus(element: &HtmlElement) -> Result<(), JsValue> {
    let options = web_sys::FocusOptions::new();
    options.set_prevent_scroll(true);
    element.focus_with_options(&options)
}

async fn start(window: Window, document: Document, locale: Locale) -> Result<(), JsValue> {
    let embedded = document
        .get_element_by_id("report-data")
        .and_then(|element| element.text_content());
    let reader = Rc::new(RefCell::new(Reader::new(
        window,
        document,
        locale,
        embedded.is_some(),
    )?));
    let owner = Rc::downgrade(&reader);
    {
        let mut page = reader.borrow_mut();
        page.owner = owner.clone();
        page.bind_events()?;
    }
    READER.with(|page| page.replace(Some(reader.clone())));
    if let Some(report) = embedded {
        return reader.borrow_mut().read_report(&JSON::parse(&report)?);
    }

    #[cfg(feature = "workbench")]
    {
        // Selection and request startup emit snapshots synchronously.
        // Apply each snapshot after the current browser event has finished.
        let update = Closure::<dyn FnMut(JsValue)>::new(move |snapshot| {
            let owner = owner.clone();
            spawn_local(async move {
                handle(&owner, |reader| reader.show_hosted(&snapshot));
            });
        });
        let hosted = HostedExplanation::new(
            locale.code().into(),
            update.as_ref().unchecked_ref::<js_sys::Function>().clone(),
        )?;
        let saved = hosted.start().await?;
        if !present(&saved) {
            return Ok(());
        }
        let mut page = reader.borrow_mut();
        page.run_id = text(&saved, "runId");
        page.element("explain-back")?
            .set_attribute("href", &text(&saved, "back"))?;
        page.overview = field(&saved, "overview");
        let run = field(&page.overview, "run");
        let title = text(&run, "title");
        page.set_title(&title);
        page.element("explain-run-title")?
            .set_text_content(Some(&title));
        page.mount_proof(&text(&run, "proof"))?;
        page._snapshot = Some(update);
        page.hosted = Some(hosted);
        page.choose(text(&saved, "target"), text(&saved, "language"))
    }
    #[cfg(not(feature = "workbench"))]
    Err("Missing offline explanation".into())
}

#[wasm_bindgen]
pub async fn start_proof_explanation() -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Missing browser window")?;
    let document = window.document().ok_or("Missing document")?;
    let locale = Locale::detect(
        &window,
        &UrlSearchParams::new_with_str(&window.location().search()?)?,
    );
    if let Some(html) = document.document_element() {
        html.set_attribute("lang", locale.html_lang())?;
    }
    if locale == Locale::English {
        localize_document(&document, english)?;
    }
    if let Some(placeholder) = document.query_selector("#explain-back [data-lucide]")?
        && let Some(icon) = lucide_icon(&document, "arrow-left")?
    {
        placeholder.replace_with_with_node_1(&icon)?;
    }
    if let Err(error) = start(window, document.clone(), locale).await {
        READER.with(|page| page.borrow_mut().take());
        let message = field(&error, "message")
            .as_string()
            .or_else(|| error.as_string())
            .unwrap_or_else(|| translate(locale == Locale::English, "请求失败，请稍后重试。", &[]));
        for (id, hidden) in [
            ("explain-page-heading", true),
            ("explain-loading", true),
            ("explain-missing", false),
        ] {
            if let Some(node) = document.get_element_by_id(id) {
                node.unchecked_into::<HtmlElement>().set_hidden(hidden);
            }
        }
        if let Some(note) = document.get_element_by_id("explain-missing-text") {
            note.set_text_content(Some(&message));
        }
    }
    Ok(())
}
