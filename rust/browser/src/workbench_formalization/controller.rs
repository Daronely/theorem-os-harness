use super::{
    FormalizationPage, Labels, client::FormalizationClient, field, formalization_needs_poll,
    present, string,
};
use crate::{
    browser::Listener,
    browser_prose::Prose,
    formalization_draft::FormalizationDraft,
    formalization_report::hosted::HostedReportNavigation,
    workbench_messages::{english, translate},
    workbench_presentation::{Locale, localize_document},
};
use js_sys::{Array, Error, Function, JSON, Object, Reflect, encode_uri_component};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    Document, Element, Event, HtmlElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement, ScrollIntoViewOptions, ScrollLogicalPosition, UrlSearchParams, Window,
};

#[derive(Default)]
struct Records {
    items: Array,
    caps: JsValue,
    current: JsValue,
    selected: String,
}

struct Settings {
    example: String,
    auto_explain: JsValue,
    language: JsValue,
    research_effort: String,
}

struct Page {
    window: Window,
    document: Document,
    shell: HtmlElement,
    original: HtmlTextAreaElement,
    key: HtmlInputElement,
    environment: HtmlSelectElement,
    effort: HtmlSelectElement,
    examples: HtmlSelectElement,
    checked: HtmlInputElement,
    language: String,
    default_environment: String,
    example_data: Array,
    prose: Rc<Prose>,
    report: HostedReportNavigation,
    client: FormalizationClient,
    draft: RefCell<FormalizationDraft>,
    view: OnceCell<FormalizationPage>,
    records: RefCell<Records>,
    settings: RefCell<Settings>,
    busy: Cell<bool>,
    ready: Cell<bool>,
    stopped: Cell<bool>,
    timer: Cell<Option<i32>>,
    poll: OnceCell<Closure<dyn Fn()>>,
}

fn control<T: JsCast>(shell: &HtmlElement, selector: &str) -> Result<T, JsValue> {
    shell
        .query_selector(selector)?
        .ok_or_else(|| Error::new(&format!("Missing {selector}")).into())
        .map(JsCast::unchecked_into)
}

fn scroll(element: &Element, block: ScrollLogicalPosition) {
    let options = ScrollIntoViewOptions::new();
    options.set_block(block);
    element.scroll_into_view_with_scroll_into_view_options(&options);
}

impl Page {
    fn view(&self) -> &FormalizationPage {
        self.view.get().expect("formalization view is mounted")
    }

    fn t(&self, key: &str) -> String {
        translate(self.language == "en", key, &[])
    }

    fn error(&self, message: &str) {
        if let Ok(note) = control::<HtmlElement>(&self.shell, "#formalize-error") {
            note.set_text_content(Some(message));
            note.set_hidden(message.is_empty());
        }
    }

    fn failure(&self, cause: JsValue) {
        if self.stopped.get() {
            return;
        }
        let message = field(&cause, "message")
            .as_string()
            .or_else(|| cause.as_string())
            .unwrap_or_else(|| self.t("请求失败，请稍后重试。"));
        self.error(&message);
    }

    fn snapshot(&self) -> Result<Object, JsValue> {
        let state = self.settings.borrow();
        let snapshot = Object::new();
        for (key, value) in [
            ("original", self.original.value().into()),
            ("environment", self.environment.value().into()),
            ("autoExplain", state.auto_explain.clone()),
            ("explanationLanguage", state.language.clone()),
            ("effort", self.effort.value().into()),
            ("researchEffort", state.research_effort.as_str().into()),
            ("selected", self.records.borrow().selected.as_str().into()),
            ("example", state.example.as_str().into()),
        ] {
            Reflect::set(&snapshot, &key.into(), &value)?;
        }
        Ok(snapshot)
    }

    fn save(&self) -> Result<(), JsValue> {
        self.draft.borrow_mut().save(&self.snapshot()?);
        Ok(())
    }

    fn remember(&self) -> Result<(), JsValue> {
        self.draft
            .borrow_mut()
            .remember_selection(&self.snapshot()?)
    }

    fn example_text(&self, example: &JsValue, chinese: &str, english: &str) -> String {
        string(
            example,
            if self.language == "en" {
                english
            } else {
                chinese
            },
        )
    }

    fn find_example(&self, id: &str) -> Option<JsValue> {
        self.example_data
            .iter()
            .find(|example| field(example, "id") == id)
    }

    fn set_example(&self, id: &str, example: &JsValue) -> Result<(), JsValue> {
        self.settings.borrow_mut().example = id.to_owned();
        self.examples.set_value(id);
        self.view().text(
            "#formalize-example-note",
            &self.example_text(example, "summary", "summaryEn"),
        )
    }

    fn clear_example(&self) -> Result<(), JsValue> {
        self.settings.borrow_mut().example.clear();
        self.examples.set_value("");
        self.view().text(
            "#formalize-example-note",
            &self.t("选择后填入完整原题与证明环境，可修改后再生成。"),
        )
    }

    fn load_example(&self, id: &str) -> Result<(), JsValue> {
        let Some(example) = self.find_example(id) else {
            return Ok(());
        };
        self.original
            .set_value(&self.example_text(&example, "original", "originalEn"));
        self.environment.set_value(&self.default_environment);
        {
            let mut settings = self.settings.borrow_mut();
            settings.auto_explain = JsValue::TRUE;
            settings.language = self.language.as_str().into();
        }
        self.set_example(id, &example)
    }

    fn confirmation(&self) -> (JsValue, String, String, bool) {
        (
            self.original.value().into(),
            self.environment.value(),
            self.records.borrow().selected.clone(),
            self.checked.checked(),
        )
    }

    fn matches(&self, item: &JsValue) -> bool {
        let (original, environment, selected, _) = self.confirmation();
        self.client
            .matches_input(item, &original, &environment, &selected)
    }

    fn may_replace(&self, item: &JsValue) -> bool {
        let current = self.records.borrow().current.clone();
        self.matches(item)
            || (!present(&current) && self.original.value().is_empty())
            || (present(&current) && self.matches(&current))
            || self
                .window
                .confirm_with_message(
                    &self.t("当前输入尚未生成匹配的陈述。用这份记录的原题与环境替换当前输入？"),
                )
                .unwrap_or(false)
    }

    fn load_original(&self, item: &JsValue) -> Result<(), JsValue> {
        self.original.set_value(&string(item, "original"));
        self.environment.set_value(&string(item, "environment"));
        let effort = string(item, "effort");
        self.effort.set_value(&effort);
        {
            let mut settings = self.settings.borrow_mut();
            settings.research_effort = field(item, "researchEffort").as_string().unwrap_or(effort);
            settings.auto_explain = field(item, "autoExplain").as_bool().unwrap_or(true).into();
            settings.language = field(item, "explanationLanguage")
                .as_string()
                .unwrap_or_else(|| self.language.clone())
                .into();
        }
        self.clear_example()?;
        self.save()?;
        self.controls()
    }

    fn controls(&self) -> Result<(), JsValue> {
        if self.ready.get() {
            let records = self.records.borrow();
            self.view().draw_form(
                &self.client,
                &records.caps,
                &records.items,
                &records.current,
                &records.selected,
                self.busy.get(),
            )?;
        }
        Ok(())
    }

    fn draw_list(&self) -> Result<(), JsValue> {
        let records = self.records.borrow();
        self.view()
            .draw_list_with(&records.items, &records.selected, |node, title| {
                self.prose.render_route(node, title, false)
            })
    }

    fn draw_current(&self) -> Result<(), JsValue> {
        let item = self.records.borrow().current.clone();
        let reason = string(&item, "reason");
        let reason = if reason.is_empty() {
            String::new()
        } else {
            super::reason::message(self.language == "en", &reason)
        };
        self.view().draw_current(&item, &reason)?;
        self.report.update(&item)?;
        self.controls()
    }

    fn clear_current(&self) -> Result<(), JsValue> {
        self.records.borrow_mut().current = JsValue::UNDEFINED;
        self.checked.set_checked(false);
        self.draw_current()
    }

    fn store(&self, item: JsValue) {
        let id = string(&item, "id");
        let mut state = self.records.borrow_mut();
        let mut items: Vec<JsValue> = std::iter::once(item.clone())
            .chain(state.items.iter().filter(|other| field(other, "id") != id))
            .collect();
        items.sort_by_cached_key(|item| std::cmp::Reverse(string(item, "createdAt")));
        state.items = items.into_iter().collect();
        if state.selected == id {
            state.current = item;
        }
    }

    async fn select(&self, id: String) -> Result<(), JsValue> {
        let item = self
            .records
            .borrow()
            .items
            .iter()
            .find(|item| field(item, "id") == id);
        let Some(item) = item.filter(|item| self.may_replace(item)) else {
            return Ok(());
        };
        self.load_original(&item)?;
        self.records.borrow_mut().selected.clone_from(&id);
        self.clear_current()?;
        self.draw_list()?;
        self.remember()?;
        self.read_selected(id).await
    }

    async fn read_selected(&self, id: String) -> Result<(), JsValue> {
        let item = self.client.record(id.clone()).await?;
        if self.stopped.get() || self.records.borrow().selected != id {
            return Ok(());
        }
        self.store(item);
        self.draw_current()?;
        self.draw_list()
    }

    async fn refresh(&self) -> Result<(), JsValue> {
        let result = self.client.list().await?;
        if self.stopped.get() {
            return Ok(());
        }
        let caps = field(&result, "generation");
        {
            let mut records = self.records.borrow_mut();
            records.items = field(&result, "formalizations").dyn_into()?;
            records.caps = caps.clone();
        }
        self.view().draw_capabilities(&caps)?;
        self.controls()?;
        self.draw_list()?;
        let selected = self.records.borrow().selected.clone();
        if !selected.is_empty() {
            self.read_selected(selected).await?;
        }
        Ok(())
    }

    fn needs_poll(&self) -> bool {
        self.records
            .borrow()
            .items
            .iter()
            .any(|item| formalization_needs_poll(&item))
    }

    fn cancel_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&self) {
        self.cancel_timer();
        if self.stopped.get() || !self.needs_poll() {
            return;
        }
        if let Some(poll) = self.poll.get() {
            let delay = if self.document.hidden() {
                15_000
            } else {
                3_000
            };
            self.timer.set(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        poll.as_ref().unchecked_ref(),
                        delay,
                    )
                    .ok(),
            );
        }
    }

    fn begin(&self) -> Result<(), JsValue> {
        self.busy.set(true);
        self.error("");
        self.controls()
    }

    fn finish(&self, result: Result<(), JsValue>) {
        self.busy.set(false);
        if self.stopped.get() {
            return;
        }
        let controls = self.controls();
        if let Err(cause) = result.and(controls) {
            self.failure(cause);
        }
        self.schedule();
    }

    async fn submit(&self) -> Result<(), JsValue> {
        let caps = self.records.borrow().caps.clone();
        if !self.ready.get()
            || self.busy.get()
            || !self.view().prepare_submission(&self.client, &caps)?
        {
            return Ok(());
        }
        self.begin()?;
        let input = self.snapshot()?;
        let key: JsValue = self.key.value().into();
        self.key.set_value("");
        self.save()?;
        self.window.history()?.replace_state_with_url(
            &JsValue::NULL,
            "",
            Some("formalize.html"),
        )?;
        let result = match self.client.submit(input, key).await {
            Ok(result) => result,
            Err(cause) => {
                let _ = self.refresh().await;
                return Err(cause);
            }
        };
        if self.stopped.get() || !present(&result) {
            return Ok(());
        }
        let item = field(&result, "formalization");
        if field(&result, "stale") == JsValue::TRUE {
            self.store(item);
            return self.draw_list();
        }
        self.records.borrow_mut().selected = string(&item, "id");
        self.store(item);
        self.checked.set_checked(false);
        self.report.update(&JsValue::UNDEFINED)?;
        self.remember()?;
        self.draw_current()?;
        self.draw_list()?;
        scroll(
            &control::<Element>(&self.shell, "#formalize-current")?,
            ScrollLogicalPosition::Start,
        );
        Ok(())
    }

    async fn action(&self, action: String) -> Result<(), JsValue> {
        let item = self.records.borrow().current.clone();
        if !present(&item) || self.busy.get() {
            return Ok(());
        }
        let id = string(&item, "id");
        match action.as_str() {
            "reuse" => {
                if self.may_replace(&item) {
                    self.load_original(&item)?;
                    let _ = self.original.focus();
                    scroll(&self.original, ScrollLogicalPosition::Center);
                }
            }
            "delete" => {
                if !self.window.confirm_with_message(
                    &self.t("删除这份形式化记录及其对照结果？此操作无法撤销。"),
                )? {
                    return Ok(());
                }
                self.begin()?;
                self.client.remove(id).await?;
                if self.stopped.get() {
                    return Ok(());
                }
                self.records.borrow_mut().selected.clear();
                self.clear_current()?;
                self.remember()?;
                self.refresh().await?;
                let first = self.records.borrow().items.get(0);
                if present(&first) {
                    self.select(string(&first, "id")).await?;
                }
            }
            "cancel" | "confirm" => {
                let (original, environment, selected, checked) = self.confirmation();
                let confirm = action == "confirm";
                if confirm
                    && !self
                        .client
                        .can_confirm(&item, &original, &environment, &selected, checked)
                {
                    return Ok(());
                }
                self.begin()?;
                let result = if confirm {
                    self.client
                        .confirm(item, original, environment, selected, checked)
                        .await
                } else {
                    self.client.cancel(id).await
                };
                let item = match result {
                    Ok(item) => item,
                    Err(cause) => {
                        let _ = self.refresh().await;
                        return Err(cause);
                    }
                };
                if self.stopped.get() || !present(&item) {
                    return Ok(());
                }
                self.store(item);
                self.draw_current()?;
                self.draw_list()?;
            }
            "conversation" => {
                self.begin()?;
                let thread = self.client.conversation(id).await?;
                if !self.stopped.get() {
                    let id = String::from(encode_uri_component(&string(&thread, "id")));
                    self.window.location().assign(&format!("/?chat={id}"))?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn edit(&self, kind: &str) -> Result<(), JsValue> {
        match kind {
            "example" => {
                let next = self.examples.value();
                if next.is_empty() {
                    self.clear_example()?;
                    return self.save();
                }
                let previous = self.settings.borrow().example.clone();
                if next != previous
                    && !self.original.value().trim().is_empty()
                    && !self
                        .window
                        .confirm_with_message(&self.t("用所选例题替换当前输入的原题？"))?
                {
                    self.examples.set_value(&previous);
                    return Ok(());
                }
                self.client.clear_submission();
                self.load_example(&next)?;
            }
            "effort" => {
                self.settings.borrow_mut().research_effort = self.effort.value();
                self.client.clear_submission();
            }
            "original" | "environment" => {
                self.client.clear_submission();
                self.clear_example()?;
            }
            _ => return self.controls(),
        }
        self.save()?;
        self.controls()
    }

    async fn start(&self) -> Result<(), JsValue> {
        let session = self.client.load_session().await?;
        if self.stopped.get() {
            return Ok(());
        }
        if field(&session, "auth") == "email" && !present(&field(&session, "account")) {
            self.window.location().replace("login.html")?;
            return Ok(());
        }
        let owner = field(&session, "draftOwner")
            .as_string()
            .unwrap_or_else(|| {
                let account = field(&session, "account");
                if present(&account) {
                    let name = field(&account, "username")
                        .as_string()
                        .unwrap_or_else(|| string(&account, "email"));
                    format!("account:{name}")
                } else {
                    string(&session, "csrfToken")
                }
            });
        let snapshot = self.snapshot()?;
        if let Some(saved) =
            self.client
                .restore_draft(&mut self.draft.borrow_mut(), &owner, &snapshot)
        {
            self.original.set_value(&string(&saved, "original"));
            self.environment.set_value(&string(&saved, "environment"));
            self.effort.set_value(&string(&saved, "effort"));
            self.records.borrow_mut().selected = string(&saved, "selected");
            {
                let mut settings = self.settings.borrow_mut();
                settings.auto_explain = field(&saved, "autoExplain");
                settings.language = field(&saved, "explanationLanguage");
                settings.research_effort = string(&saved, "researchEffort");
            }
            let id = string(&saved, "example");
            if let Some(example) = self.find_example(&id) {
                self.set_example(&id, &example)?;
            }
        }
        self.ready.set(true);
        self.refresh().await?;
        if self
            .draft
            .borrow()
            .allow_default_record(!self.settings.borrow().example.is_empty())
        {
            let (item, selected, first) = {
                let records = self.records.borrow();
                (
                    records.current.clone(),
                    records.selected.clone(),
                    records.items.get(0),
                )
            };
            if present(&item) {
                self.load_original(&item)?;
            } else if selected.is_empty() && present(&first) {
                self.select(string(&first, "id")).await?;
            }
        }
        Ok(())
    }
}

fn spawn(page: Rc<Page>, work: impl AsyncFnOnce(&Page) -> Result<(), JsValue> + 'static) {
    spawn_local(async move {
        let result = work(&page).await;
        // Reads and navigation do not own an in-flight mutation.
        if let Err(cause) = result {
            page.failure(cause);
        }
        page.schedule();
    });
}

fn mutate(page: Rc<Page>, work: impl AsyncFnOnce(&Page) -> Result<(), JsValue> + 'static) {
    spawn_local(async move {
        if page.busy.get() {
            return;
        }
        let result = work(&page).await;
        page.finish(result);
    });
}

#[wasm_bindgen]
pub struct HostedFormalization {
    page: Rc<Page>,
    _listeners: Vec<Listener>,
    _select: Closure<dyn Fn(String)>,
    _action: Closure<dyn Fn(String)>,
    _error: Closure<dyn Fn(String)>,
}

impl Drop for HostedFormalization {
    fn drop(&mut self) {
        self.page.stopped.set(true);
        self.page.cancel_timer();
    }
}

#[wasm_bindgen]
pub fn mount_formalization(edited: bool) -> Result<HostedFormalization, JsValue> {
    let window = web_sys::window().ok_or("Missing browser window")?;
    let document = window.document().ok_or("Missing document")?;
    let shell: HtmlElement = document
        .query_selector(".formalize-shell")?
        .ok_or("Missing formalization page")?
        .dyn_into()?;
    let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
    let locale = Locale::detect(&window, &params);
    let language = locale.code().to_owned();
    let in_english = locale == Locale::English;
    document
        .document_element()
        .ok_or("Missing document root")?
        .set_attribute("lang", locale.html_lang())?;
    if in_english {
        localize_document(&document, english)?;
    }
    locale.localize_site_links(&document)?;
    let locale_button: HtmlElement = document
        .get_element_by_id("locale-switch")
        .ok_or("Missing locale switch")?
        .dyn_into()?;
    locale.prepare_switch(&locale_button)?;
    let locale_switch = Listener::new(locale_button.into(), "click", {
        let window = window.clone();
        move |_| {
            let _ = locale.switch(&window);
        }
    })?;
    let default_environment = String::from("mathlib");
    let labels = Labels::Native(in_english);
    let client =
        FormalizationClient::with_labels(false, default_environment.clone(), labels.clone(), None)?;
    let draft =
        FormalizationDraft::new(false, edited, language.clone(), default_environment.clone())?;
    let prose = Prose::workbench(window.clone(), document.clone())?;
    let report = HostedReportNavigation::mount(control(&shell, "#formalize-review")?, in_english)?;
    let example_data =
        JSON::parse(include_str!("../../../../apps/web/problemExamples.json"))?.dyn_into()?;
    let page = Rc::new(Page {
        window,
        document,
        original: control(&shell, "#formalize-original")?,
        key: control(&shell, "#formalize-key")?,
        environment: control(&shell, "#formalize-environment")?,
        effort: control(&shell, "#formalize-effort")?,
        examples: control(&shell, "#formalize-example")?,
        checked: control(&shell, "#formalize-checked")?,
        shell,
        client,
        draft: RefCell::new(draft),
        view: OnceCell::new(),
        prose,
        report,
        example_data,
        default_environment,
        language: language.clone(),
        busy: Cell::default(),
        ready: Cell::default(),
        stopped: Cell::default(),
        timer: Cell::default(),
        poll: OnceCell::new(),
        records: RefCell::new(Records {
            selected: params.get("id").unwrap_or_default(),
            ..Records::default()
        }),
        settings: RefCell::new(Settings {
            example: String::new(),
            auto_explain: JsValue::TRUE,
            language: language.into(),
            research_effort: "high".into(),
        }),
    });
    let weak = Rc::downgrade(&page);
    let select = Closure::<dyn Fn(String)>::new({
        let weak = weak.clone();
        move |id: String| {
            if let Some(page) = weak.upgrade().filter(|page| !page.busy.get()) {
                spawn(page, async move |page| page.select(id).await);
            }
        }
    });
    let action = Closure::<dyn Fn(String)>::new({
        let weak = weak.clone();
        move |action: String| {
            if let Some(page) = weak.upgrade() {
                mutate(page, async move |page| page.action(action).await);
            }
        }
    });
    let error = Closure::<dyn Fn(String)>::new({
        let weak = weak.clone();
        move |message: String| {
            if let Some(page) = weak.upgrade() {
                page.error(&message);
            }
        }
    });
    let view = FormalizationPage::with_labels(
        page.shell.clone(),
        false,
        labels,
        locale.html_lang().into(),
        select.as_ref().unchecked_ref::<Function>().clone(),
        action.as_ref().unchecked_ref::<Function>().clone(),
        error.as_ref().unchecked_ref::<Function>().clone(),
    )?;
    let _ = page.view.set(view);
    let poll = Closure::<dyn Fn()>::new(move || {
        if let Some(page) = weak.upgrade() {
            spawn(page, async |page| page.refresh().await);
        }
    });
    let _ = page.poll.set(poll);
    if edited {
        page.settings.borrow_mut().research_effort = page.effort.value();
    }
    for example in page.example_data.iter() {
        let option = page.document.create_element("option")?;
        option.set_attribute("value", &string(&example, "id"))?;
        option.set_text_content(Some(&page.example_text(&example, "name", "nameEn")));
        page.examples.append_child(&option)?;
    }
    if !edited && let Some(example) = params.get("example") {
        page.load_example(&example)?;
    }

    let mut listeners = vec![locale_switch];
    for (selector, event, kind) in [
        ("#formalize-example", "change", "example"),
        ("#formalize-original", "input", "original"),
        ("#formalize-environment", "change", "environment"),
        ("#formalize-effort", "change", "effort"),
        ("#formalize-key", "input", ""),
        ("#formalize-checked", "change", ""),
    ] {
        let target: Element = control(&page.shell, selector)?;
        let this = page.clone();
        listeners.push(Listener::new(target.into(), event, move |_| {
            if let Err(cause) = this.edit(kind) {
                this.failure(cause);
            }
        })?);
    }
    for (selector, event, handler) in [
        (
            "#formalize-form",
            "submit",
            on_submit as fn(Rc<Page>, Event),
        ),
        ("#formalize-confirm", "click", on_confirm),
        ("#formalize-use", "click", on_use),
        ("#formalize-refresh", "click", on_refresh),
    ] {
        let target: Element = control(&page.shell, selector)?;
        let this = page.clone();
        listeners.push(Listener::new(target.into(), event, move |event| {
            handler(this.clone(), event)
        })?);
    }
    let this = page.clone();
    listeners.push(Listener::new(
        page.document.clone().into(),
        "visibilitychange",
        move |_| {
            if this.ready.get() && !this.document.hidden() && this.needs_poll() {
                this.cancel_timer();
                spawn(this.clone(), async |page| page.refresh().await);
            }
        },
    )?);
    spawn(page.clone(), async |page| page.start().await);
    Ok(HostedFormalization {
        page,
        _listeners: listeners,
        _select: select,
        _action: action,
        _error: error,
    })
}

fn on_submit(page: Rc<Page>, event: Event) {
    event.prevent_default();
    mutate(page, async |page| page.submit().await);
}

fn on_confirm(page: Rc<Page>, _: Event) {
    mutate(page, async |page| page.action("confirm".into()).await);
}

fn on_use(page: Rc<Page>, event: Event) {
    let item = page.records.borrow().current.clone();
    if page.busy.get() || field(&item, "status") != "confirmed" || !page.matches(&item) {
        event.prevent_default();
        if let Err(cause) = page.controls() {
            page.failure(cause);
        }
    } else if field(&item, "humanReview") == JsValue::TRUE {
        event.prevent_default();
        mutate(page, async |page| page.action("conversation".into()).await);
    }
}

fn on_refresh(page: Rc<Page>, _: Event) {
    if page.ready.get() {
        page.error("");
        spawn(page, async |page| page.refresh().await);
    }
}
