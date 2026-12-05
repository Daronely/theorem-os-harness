use super::*;
use crate::{
    archive_export::{copy_archive_text, download_archive_text},
    archive_navigation::open_archive_reading,
    archive_process_navigation,
    archive_reading::proof_reading_link,
    archive_solution_navigation::{Destination, destination},
};
use web_sys::{
    Event, EventTarget, HtmlDetailsElement, HtmlSelectElement, KeyboardEvent, ScrollBehavior,
    ScrollToOptions,
};

const ACTIONS: &str = "[data-proof-id], [data-proof-route], [data-open-reading-step], [data-global-run], [data-global-select], [data-global-scroll], [data-tab], [data-action], [data-view-link], [data-process-run], [data-process-task], [data-process-step], [data-process-filter], [data-process-code], [data-process-copy-source], [data-process-download-source], [data-process-open-tab], [data-process-node], [data-process-view], [data-solution-mode]";

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn nonempty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.is_empty())
}

fn listen(
    page: &Rc<Page>,
    target: EventTarget,
    event: &'static str,
    handler: fn(&Rc<Page>, Event) -> Result<(), JsValue>,
) -> Result<Listener, JsValue> {
    let page = page.clone();
    Listener::new(target, event, move |event| report(handler(&page, event)))
}

impl Page {
    pub(super) fn listen(self: &Rc<Self>) -> Result<Vec<Listener>, JsValue> {
        Ok(vec![
            listen(self, self.document.clone().into(), "click", Self::click)?,
            listen(self, self.document.clone().into(), "keydown", Self::keydown)?,
            listen(self, self.inspector.clone().into(), "change", Self::change)?,
            listen(self, self.window.clone().into(), "hashchange", |page, _| {
                if page.window.location().hash()?.contains('=') {
                    page.restore()?;
                }
                Ok(())
            })?,
            listen(self, self.window.clone().into(), "popstate", |page, _| {
                page.restore()
            })?,
        ])
    }

    fn redraw_inspector(self: &Rc<Self>) -> Result<(), JsValue> {
        self.render_inspector()?;
        self.after_render()?;
        self.write_location(false)
    }

    fn focus_tab(&self) -> Result<(), JsValue> {
        if let Some(tab) = self.query(&format!("#tab-{}", self.state.borrow().location.tab)) {
            focus(&tab)?;
        }
        Ok(())
    }

    fn reader(tab: &str) -> bool {
        matches!(tab, "reading" | "process")
    }

    fn set_view(self: &Rc<Self>, view: String) -> Result<(), JsValue> {
        {
            let mut state = self.state.borrow_mut();
            state.location.view = view;
            if state.location.view == "archive" && Self::reader(&state.location.tab) {
                state.location.tab = "overview".into();
            }
        }
        self.write_location(true)?;
        self.render()
    }

    fn open_record(self: &Rc<Self>, proof: String, route: bool) -> Result<(), JsValue> {
        {
            let mut state = self.state.borrow_mut();
            state.location.selected = proof;
            state.source_name.clear();
            state.source = JsValue::UNDEFINED;
        }
        {
            let record = self.record();
            let has_process = record
                .as_ref()
                .is_some_and(|record| record.process_version().is_some());
            let has_reading = record.is_some_and(|record| {
                record.campaign() || property(&record.data, "readingMode").is_truthy()
            });
            let mut state = self.state.borrow_mut();
            if has_process && (route || !has_reading) {
                state.location.tab = "process".into();
                state.selection = Selection::default();
                state.process_record = state.location.selected.clone();
                state.reveal_process_after_load = true;
            } else if has_reading {
                state.location.tab = "reading".into();
                state.process_record = state.location.selected.clone();
            } else if Self::reader(&state.location.tab) {
                state.location.tab = "overview".into();
            }
        }
        self.render()?;
        let tab = self.state.borrow().location.tab.clone();
        if tab == "process" {
            self.reveal_pending_process()?;
        } else if tab == "reading" {
            if !self.reveal_record(true)? {
                let options = ScrollToOptions::new();
                options.set_top(0.0);
                options.set_behavior(ScrollBehavior::Instant);
                self.window.scroll_to_with_scroll_to_options(&options);
            }
        } else if !self.reveal_record(false)?
            && let Some(row) = self.selected_row()
        {
            focus(&row)?;
        }
        Ok(())
    }

    fn selected_row(&self) -> Option<Element> {
        let id = web_sys::css::escape(&self.state.borrow().location.selected);
        self.query(&format!(r#"[data-proof-id="{id}"]"#))
    }

    fn tab_click(self: &Rc<Self>, tab: &str) -> Result<(), JsValue> {
        let (previous, selected) = {
            let state = self.state.borrow();
            (state.location.tab.clone(), state.location.selected.clone())
        };
        let entering_process = tab == "process" && previous != tab;
        let preserved =
            tab == "reading" && previous != tab && open_archive_reading(&selected, None, None)?;
        self.set_tab(tab);
        if entering_process {
            self.state.borrow_mut().reveal_process_after_load = true;
        }
        self.redraw_inspector()?;
        if Self::reader(&previous) && !Self::reader(tab) {
            scroll(&self.inspector, ScrollLogicalPosition::Start);
        }
        if !preserved {
            self.focus_tab()?;
        }
        if entering_process {
            self.reveal_pending_process()?;
        }
        Ok(())
    }

    fn click(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(target) = target(&event).and_then(|target| target.closest(ACTIONS).ok().flatten())
        else {
            return Ok(());
        };
        if let Some(view) = nonempty(data(&target, "view-link")) {
            event.prevent_default();
            return self.set_view(view);
        }
        let route = nonempty(data(&target, "proof-route"));
        if let Some(proof) = nonempty(data(&target, "proof-id")).or_else(|| route.clone()) {
            return self.open_record(proof, route.is_some());
        }
        if let Some(anchor) = nonempty(data(&target, "open-reading-step")) {
            self.set_tab("reading");
            let id = self.state.borrow().location.selected.clone();
            open_archive_reading(&id, Some(anchor), data(&target, "open-reading-sha"))?;
            return self.render();
        }
        if let Some(tab) = nonempty(data(&target, "tab")) {
            return self.tab_click(&tab);
        }
        if let Some(mode) = data(&target, "solution-mode") {
            return self.routes.borrow_mut().switch_mode(&target, &mode);
        }
        if let Some(id) = nonempty(data(&target, "global-scroll")) {
            if let Some(section) = self.document.get_element_by_id(&id) {
                let mut parent = Some(section.clone());
                while let Some(element) = parent {
                    if let Some(details) = element.dyn_ref::<HtmlDetailsElement>() {
                        details.set_open(true);
                    }
                    parent = element.parent_element();
                }
                scroll(&section, ScrollLogicalPosition::Start);
                if let Some(heading) = section.query_selector("h5, summary")? {
                    focus(&heading)?;
                }
            }
            return Ok(());
        }
        let record = self.record();
        if let Some(record) = &record {
            if let Some(run) = nonempty(data(&target, "global-select")) {
                self.state.borrow_mut().selection = Selection {
                    run,
                    ..Selection::default()
                };
                self.refresh_process(record, None)?;
                if let Some(summary) = self.query(".global-history-panel > summary") {
                    focus(&summary)?;
                }
                return Ok(());
            }
            if let Some(run) = nonempty(data(&target, "global-run")) {
                self.state.borrow_mut().selection = Selection {
                    view: "roadmap".into(),
                    run,
                    node: data(&target, "global-node").unwrap_or_else(|| "problem".into()),
                    step: data(&target, "global-step").unwrap_or_default(),
                    code: if data(&target, "global-code").as_deref() == Some("source") {
                        "source"
                    } else {
                        "closed"
                    }
                    .into(),
                    ..Selection::default()
                };
                self.refresh_process(record, None)?;
                return self.show_step_panel();
            }
            if target.get_attribute_names().iter().any(|value| {
                value
                    .as_string()
                    .is_some_and(|key| key.starts_with("data-process-"))
            }) {
                return self.process_click(record, &target);
            }
        }
        self.action(record.as_ref(), &target)
    }

    fn process_click(
        self: &Rc<Self>,
        record: &Rc<Record>,
        target: &Element,
    ) -> Result<(), JsValue> {
        if let Some(tab) = nonempty(data(target, "process-open-tab")) {
            self.set_tab(&tab);
            self.redraw_inspector()?;
            return self.focus_tab();
        }
        let process = self
            .assets
            .process(&record.id)
            .unwrap_or(JsValue::UNDEFINED);
        let copy = nonempty(data(target, "process-copy-source"));
        if let Some(digest) = copy
            .clone()
            .or_else(|| nonempty(data(target, "process-download-source")))
        {
            let source = property(&property(&process, "sources"), &digest);
            if let Some(code) = string(&source, "code") {
                if copy.is_some() {
                    copy_archive_text(&code, self.english);
                } else {
                    let short: String = digest.chars().take(12).collect();
                    download_archive_text(
                        &format!("{}-{short}.lean", record.id),
                        &code,
                        SOURCE_MIME,
                    )?;
                }
            }
            return Ok(());
        }
        let mut selection = self.state.borrow().selection.clone();
        let process = self.process_data(&process)?;
        archive_process_navigation::apply(
            &mut selection,
            target,
            &process,
            &record.value,
            self.english,
        )?;
        self.state.borrow_mut().selection = selection;
        self.refresh_process(record, Some(target))?;
        if target.has_attribute("data-process-step")
            && self.mobile()
            && let Some(panel) = self.query("#process-step-detail")
        {
            scroll(&panel, ScrollLogicalPosition::Start);
        }
        Ok(())
    }

    fn show_step_panel(&self) -> Result<(), JsValue> {
        if let Some(panel) = self.query("#process-step-detail, #process-map-inspector") {
            panel.set_attribute("tabindex", "-1")?;
            focus(&panel)?;
            scroll(&panel, ScrollLogicalPosition::Start);
        }
        Ok(())
    }

    fn action(
        self: &Rc<Self>,
        record: Option<&Rc<Record>>,
        target: &Element,
    ) -> Result<(), JsValue> {
        match data(target, "action").as_deref() {
            Some("back-list") => {
                if Self::reader(&self.state.borrow().location.tab) {
                    self.set_tab("overview");
                    self.redraw_inspector()?;
                }
                if let Some(row) = self.selected_row() {
                    focus(&row)?;
                    scroll(&row, ScrollLogicalPosition::Center);
                }
            }
            Some("quickstart") => self.set_view("quickstart".into())?,
            Some("copy-link") => copy_archive_text(
                &proof_reading_link(data(target, "proof-copy-reading")),
                self.english,
            ),
            Some("copy-hash") => {
                copy_archive_text(&data(target, "value").unwrap_or_default(), self.english)
            }
            Some(action) if let Some(record) = record => match action {
                "view-statement" => {
                    self.open_source("Challenge.lean".into(), JsValue::UNDEFINED, record)?
                }
                "jump-declaration" => {
                    self.state.borrow_mut().source = JsValue::UNDEFINED;
                    if self.current(record, "source") {
                        self.reveal_source(record, false)?;
                    }
                    self.write_location(false)?;
                }
                "copy-source" => {
                    let (_, code) = self.selected_source(record);
                    copy_archive_text(&code.unwrap_or_default(), self.english);
                }
                "download-source" => {
                    let (name, code) = self.selected_source(record);
                    let name = name.replace('/', "-");
                    download_archive_text(
                        &format!("{}-{name}", record.id),
                        &code.unwrap_or_default(),
                        SOURCE_MIME,
                    )?;
                }
                "download-record" => {
                    self.assets.download_record(
                        record.id.clone(),
                        record.data.clone().unchecked_into(),
                        record.process_version(),
                    );
                }
                _ => {}
            },
            _ => {}
        }
        Ok(())
    }

    fn open_source(
        self: &Rc<Self>,
        name: String,
        location: JsValue,
        record: &Record,
    ) -> Result<(), JsValue> {
        {
            let mut state = self.state.borrow_mut();
            state.location.tab = "source".into();
            state.source_name = name;
        }
        self.verify_source(record, location)?;
        self.redraw_inspector()?;
        self.focus_tab()
    }

    fn verify_source(&self, record: &Record, location: JsValue) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        state.source = if verify_source_location(&location, &self.source_context(record, &state)?) {
            location
        } else {
            JsValue::UNDEFINED
        };
        Ok(())
    }

    pub(super) fn open_solution(self: &Rc<Self>, detail: JsValue) -> Result<(), JsValue> {
        if let Some(record) = self.record() {
            let process = self
                .assets
                .process(&record.id)
                .unwrap_or(JsValue::UNDEFINED);
            self.state.borrow_mut().source = JsValue::UNDEFINED;
            match destination(&detail, &record.data, &process) {
                Some(Destination::Process {
                    selection,
                    location,
                }) => {
                    self.state.borrow_mut().selection = selection;
                    self.verify_source(&record, location)?;
                    self.refresh_process(&record, None)?;
                    self.show_step_panel()?;
                    self.reveal_source(&record, true)?;
                }
                Some(Destination::Source { name, location }) => {
                    self.open_source(name, location, &record)?
                }
                None => {}
            }
        }
        Ok(())
    }

    fn change(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        if let Some(target) =
            target(&event).and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
            && target.id() == "source-file"
        {
            {
                let mut state = self.state.borrow_mut();
                state.source_name = target.value();
                state.source = JsValue::UNDEFINED;
            }
            self.redraw_inspector()?;
            if let Some(select) = self.query("#source-file") {
                focus(&select)?;
            }
        }
        Ok(())
    }

    fn keydown(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(key) = event.dyn_ref::<KeyboardEvent>().map(KeyboardEvent::key) else {
            return Ok(());
        };
        if !matches!(key.as_str(), "ArrowRight" | "ArrowLeft" | "Home" | "End")
            || !target(&event).is_some_and(|target| target.has_attribute("data-tab"))
        {
            return Ok(());
        }
        let nodes = self
            .document
            .query_selector_all(".detail-tabs [data-tab]")?;
        let tabs: Vec<_> = (0..nodes.length())
            .filter_map(|index| {
                let node = nodes.item(index)?.dyn_into::<Element>().ok()?;
                data(&node, "tab")
            })
            .collect();
        if tabs.is_empty() {
            return Ok(());
        }
        event.prevent_default();
        let current = self.state.borrow().location.tab.clone();
        let index = tabs.iter().position(|tab| tab == &current).unwrap_or(0);
        let next = match key.as_str() {
            "Home" => 0,
            "End" => tabs.len() - 1,
            "ArrowRight" => (index + 1) % tabs.len(),
            _ => (index + tabs.len() - 1) % tabs.len(),
        };
        self.set_tab(&tabs[next]);
        self.redraw_inspector()?;
        self.focus_tab()
    }
}
