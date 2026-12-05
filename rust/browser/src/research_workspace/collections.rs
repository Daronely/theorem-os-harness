use super::{Context, Mounted};
use crate::{
    browser::Listener, markup_text::escape_html as escape, owned_drafts::OwnedDrafts,
    research_mutation::ResearchMutation,
};
use js_sys::{Function, JSON, Object, Reflect, encode_uri_component};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, Event, HtmlInputElement, HtmlSelectElement, HtmlTextAreaElement,
    RequestInit, Url, UrlSearchParams,
};

const API: &str = "/api/research/collections";
const FORM: &str = "[data-collections-create]";
const CHOICE: &str = "[data-collections-choice]";
const DETAIL: &str = "[data-collections-detail]";
const INCOMING: &str = "[data-collections-incoming]";
const DRAFT_OWNER: &str = "theorem-os.web-draft-owner.v1";
const SELECTION: &str = "theoremos.research.selection";
const ENVIRONMENT: &str = "theoremos.research.selection.environment";

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn enc(value: &str) -> String {
    String::from(encode_uri_component(value))
}

fn show_error(root: &Element, error: &str) {
    if error.is_empty() {
        root.set_text_content(None);
        return;
    }
    root.set_inner_html(&format!(
        r#"<p class="research-error" role="alert">{}</p>"#,
        escape(error),
    ));
}

fn event_element(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn field_value(root: &Element, selector: &str) -> String {
    root.query_selector(selector)
        .ok()
        .flatten()
        .map(|field| {
            if let Some(input) = field.dyn_ref::<HtmlInputElement>() {
                input.value()
            } else if let Some(area) = field.dyn_ref::<HtmlTextAreaElement>() {
                area.value()
            } else if let Some(select) = field.dyn_ref::<HtmlSelectElement>() {
                select.value()
            } else {
                String::new()
            }
        })
        .unwrap_or_default()
}

struct Confirmation {
    item: Value,
}

struct Panel {
    context: Context,
    root: Element,
    lifetime: AbortController,
    reading: Cell<bool>,
    read_generation: Cell<u64>,
    busy: Cell<bool>,
    mutations: RefCell<HashMap<String, ResearchMutation>>,
    data: RefCell<Option<Vec<Value>>>,
    rendered: RefCell<Option<Value>>,
    selection: RefCell<String>,
    deleted: RefCell<String>,
    deletion: RefCell<Option<Confirmation>>,
    chosen: RefCell<HashSet<String>>,
    standalone: bool,
    incoming_target: Option<Value>,
    incoming_selection: RefCell<String>,
    incoming_notes: RefCell<HashMap<String, String>>,
    incoming_saved: Cell<bool>,
}

struct Handle {
    panel: Rc<Panel>,
    timer: i32,
    _tick: Closure<dyn FnMut()>,
    _listeners: Vec<Listener>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.panel.lifetime.abort();
        self.panel
            .context
            .window
            .clear_interval_with_handle(self.timer);
    }
}

pub(super) fn mount(root: &Element, context: Context) -> Result<Mounted, JsValue> {
    let query = UrlSearchParams::new_with_str(&context.window.location().search()?)?;
    attach(
        root,
        context,
        incoming_target(&query),
        query.get("collection").unwrap_or_default(),
        false,
    )
}

pub(super) fn mount_bookmark(
    root: &Element,
    context: Context,
    target: Value,
) -> Result<Mounted, JsValue> {
    attach(root, context, Some(target), String::new(), true)
}

fn attach(
    root: &Element,
    context: Context,
    target: Option<Value>,
    selection: String,
    standalone: bool,
) -> Result<Mounted, JsValue> {
    let panel = Rc::new(Panel {
        context,
        root: root.clone(),
        lifetime: AbortController::new()?,
        reading: Cell::default(),
        read_generation: Cell::default(),
        busy: Cell::default(),
        mutations: RefCell::default(),
        data: RefCell::default(),
        rendered: RefCell::default(),
        selection: RefCell::new(selection),
        deleted: RefCell::default(),
        deletion: RefCell::default(),
        chosen: RefCell::default(),
        standalone,
        incoming_target: target,
        incoming_selection: RefCell::default(),
        incoming_notes: RefCell::default(),
        incoming_saved: Cell::default(),
    });
    panel.shell()?;
    let mut listeners = Vec::new();
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::new(
        root.clone().into(),
        "submit",
        move |event| {
            if let Some(panel) = view.upgrade()
                && let Some(form) = event_element(&event)
                && let Some(kind) = form.get_attribute("data-collection-submit")
            {
                event.prevent_default();
                panel.submit(form, &kind);
            }
        },
    )?);
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::new(root.clone().into(), "click", move |event| {
        if let Some(panel) = view.upgrade()
            && let Some(button) = event_element(&event).and_then(|target| {
                target
                    .closest("button[data-collection-click]")
                    .ok()
                    .flatten()
            })
            && let Some(action) = button.get_attribute("data-collection-click")
        {
            panel.click(button, &action);
        }
    })?);
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::new(
        root.clone().into(),
        "change",
        move |event| {
            if let Some(panel) = view.upgrade()
                && let Some(target) = event_element(&event)
            {
                panel.change(target);
            }
        },
    )?);
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::new(root.clone().into(), "input", move |event| {
        if let Some(panel) = view.upgrade()
            && let Some(area) =
                event_element(&event).and_then(|el| el.dyn_into::<HtmlTextAreaElement>().ok())
            && area.has_attribute("data-incoming-note")
        {
            panel
                .incoming_notes
                .borrow_mut()
                .insert(panel.incoming_id(), area.value());
            panel.incoming_saved.set(false);
            if let Ok(status) = panel.element("[data-incoming-saved]") {
                let _ = status.set_attribute("hidden", "");
            }
            if let Ok(summary) = panel.element("[data-bookmark-control] summary") {
                summary.set_text_content(Some(panel.t("收藏到资料夹", "Save to a collection")));
            }
        }
    })?);
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::with_capture(
        root.clone().into(),
        "toggle",
        true,
        move |event| {
            if let Some(panel) = view.upgrade()
                && let Some(target) = event_element(&event)
                && target.has_attribute("data-bookmark-control")
                && target.has_attribute("open")
                && panel.data.borrow().is_none()
            {
                panel.refresh();
            }
        },
    )?);
    let view = Rc::downgrade(&panel);
    listeners.push(Listener::new(
        panel.context.window.clone().into(),
        "popstate",
        move |_| {
            if let Some(panel) = view.upgrade()
                && !panel.standalone
                && let Ok(search) = panel.context.window.location().search()
                && let Ok(query) = UrlSearchParams::new_with_str(&search)
            {
                panel.select(query.get("collection").unwrap_or_default());
            }
        },
    )?);
    let view = Rc::downgrade(&panel);
    let tick = Closure::<dyn FnMut()>::new(move || {
        if let Some(panel) = view.upgrade()
            && !panel.context.document.hidden()
            && (!panel.standalone
                || panel
                    .root
                    .query_selector("[data-bookmark-control][open]")
                    .ok()
                    .flatten()
                    .is_some())
        {
            panel.refresh();
        }
    });
    let timer = panel
        .context
        .window
        .set_interval_with_callback_and_timeout_and_arguments_0(
            tick.as_ref().unchecked_ref(),
            15_000,
        )?;
    if !standalone {
        panel.refresh();
    }
    Ok(Mounted::new(Handle {
        panel,
        timer,
        _tick: tick,
        _listeners: listeners,
    }))
}

fn incoming_target(query: &UrlSearchParams) -> Option<Value> {
    let run = query.get("saveRun").filter(|run| !run.is_empty())?;
    let mut target = match (
        query.get("task"),
        query.get("taskVersion"),
        query.get("commit"),
    ) {
        (Some(task), Some(version), Some(commit))
            if !task.is_empty() && !version.is_empty() && !commit.is_empty() =>
        {
            json!({"kind":"task","runId":run,"taskId":task,"taskVersion":version,"commit":commit})
        }
        _ => json!({"kind":"run","runId":run}),
    };
    if let Some(project) = query.get("project").filter(|project| !project.is_empty()) {
        target["projectId"] = project.into();
    }
    Some(target)
}

impl Panel {
    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        self.context.text(zh, en)
    }

    fn element(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| format!("Missing collections element: {selector}").into())
    }

    fn shell(&self) -> Result<(), JsValue> {
        if self.standalone {
            self.root
                .set_inner_html(r#"<div data-collections-incoming></div>"#);
        } else {
            self.root.set_inner_html(&format!(
            r#"<div data-collections-incoming></div>
            <section id="research-collections" class="research-panel">
            <div class="research-section-head"><div><h2>{title}</h2><p>{note}</p></div></div>
            <div data-collections-read-status></div>
            <form class="research-form" data-collections-create data-collection-submit="create">
            <div class="research-form-row">
            <label class="research-field">{name}<input data-collection-title required maxlength="120"></label>
            <button class="button" data-collection-write type="submit">{create}</button></div>
            <div data-collection-result></div></form>
            <div data-collections-choice></div><div data-collections-detail></div></section>"#,
            title=self.t("专题资料夹", "Research collections"),
            note=self.t("将题目、精确任务版本和成果放在一起。备注仅自己可见。", "Keep problems, exact task versions and releases together. Notes stay private."),
            name=self.t("新资料夹名称", "New collection name"),
            create=self.t("新建资料夹", "New collection"),
        ));
        }
        if let Some(target) = &self.incoming_target {
            let bookmark = format!(
                r#"<details class="research-bookmark-control" data-bookmark-control>
                <summary>{}</summary><form class="research-form" data-collection-submit="incoming">
                <div data-incoming-status></div><fieldset class="research-bookmark-fields" data-incoming-fields></fieldset>
                <div data-collection-result></div></form></details>"#,
                self.t("收藏到资料夹", "Save to a collection"),
            );
            if self.standalone {
                self.element(INCOMING)?.set_inner_html(&bookmark);
            } else {
                let title = self.t("保存这份研究材料", "Save this research material");
                let label = escape(target["taskId"].as_str().unwrap_or(text(&target["runId"])));
                self.element(INCOMING)?.set_inner_html(&format!(
                    r#"<section class="research-panel"><div class="research-section-head"><div><h2>{title}</h2></div></div>
                    <p>{label}</p>{bookmark}</section>"#,
                ));
            }
            self.render_incoming()?;
        }
        Ok(())
    }

    fn refresh(self: &Rc<Self>) {
        if self.reading.replace(true) {
            return;
        }
        let generation = self.read_generation.get();
        let panel = self.clone();
        spawn_local(async move {
            let signal = panel.lifetime.signal();
            let result = panel.context.request(API, Some(&signal)).await;
            panel.reading.set(false);
            if signal.aborted() {
                return;
            }
            if generation != panel.read_generation.get() {
                panel.refresh();
                return;
            }
            let status = panel.element("[data-collections-read-status]").ok();
            match result {
                Ok(result) => {
                    if let Some(status) = &status {
                        status.set_text_content(None);
                    }
                    if let Ok(incoming_status) = panel.element("[data-incoming-status]") {
                        incoming_status.set_text_content(None);
                    }
                    let incoming = items(&result["items"]);
                    if panel.data.borrow().as_deref() != Some(incoming) {
                        panel.data.replace(Some(incoming.to_vec()));
                        let _ = panel.render();
                        let _ = panel.render_incoming();
                    }
                }
                Err(error) => {
                    if error_name(&error) == "AbortError" && panel.context.transport.is_bound() {
                        panel.refresh();
                        return;
                    }
                    if error_name(&error) == "ResearchSessionChangedError" {
                        return;
                    }
                    let message = panel.message(&error);
                    let retry = format!(
                        r#"<button class="text-button" type="button" data-collection-click="refresh">{}</button>"#,
                        panel.t("重新读取", "Try again")
                    );
                    if let Some(status) = &status {
                        show_error(status, &message);
                        let _ = status.insert_adjacent_html("beforeend", &retry);
                    }
                    if let Ok(incoming_status) = panel.element("[data-incoming-status]") {
                        show_error(&incoming_status, &message);
                        let _ = incoming_status.insert_adjacent_html("beforeend", &retry);
                        if panel.data.borrow().is_none()
                            && let Ok(fields) = panel.element("[data-incoming-fields]")
                        {
                            fields.set_text_content(None);
                        }
                    }
                }
            }
        });
    }

    fn choose(&self, id: String, replace: bool) -> Result<(), JsValue> {
        let location = self.context.window.location();
        let url = Url::new(&location.href()?)?;
        url.search_params().set("collection", &id);
        if url.href() != location.href()? {
            let history = self.context.window.history()?;
            if replace {
                history.replace_state_with_url(&JsValue::NULL, "", Some(&url.href()))?;
            } else {
                history.push_state_with_url(&JsValue::NULL, "", Some(&url.href()))?;
            }
        }
        self.select(id);
        Ok(())
    }

    fn select(&self, id: String) {
        if *self.selection.borrow() != id || !self.deleted.borrow().is_empty() {
            self.selection.replace(id);
            self.deleted.borrow_mut().clear();
            self.deletion.take();
            self.chosen.borrow_mut().clear();
            let _ = self.render();
        }
    }

    fn current(&self) -> Option<Value> {
        let id = self.selection.borrow();
        self.data
            .borrow()
            .as_ref()?
            .iter()
            .find(|item| item["id"] == id.as_str())
            .cloned()
    }

    fn render(&self) -> Result<(), JsValue> {
        if self.standalone {
            return Ok(());
        }
        let Some(data) = self.data.borrow().clone() else {
            return Ok(());
        };
        let mut selected = self.selection.borrow().clone();
        let deleted = self.deleted.borrow().clone();
        let collection = if !deleted.is_empty() {
            None
        } else if selected.is_empty() {
            data.first()
        } else {
            data.iter().find(|item| item["id"] == selected.as_str())
        };
        if selected.is_empty()
            && let Some(item) = collection
        {
            selected = text(&item["id"]).to_owned();
            let url = Url::new(&self.context.window.location().href()?)?;
            url.search_params().set("collection", &selected);
            self.context.window.history()?.replace_state_with_url(
                &JsValue::NULL,
                "",
                Some(&url.href()),
            )?;
            self.selection.replace(selected.clone());
        }
        let mut choice = String::new();
        if !deleted.is_empty() {
            choice.push_str(&format!(
                r#"<p class="research-status" role="status" data-collection-deleted>{}{}</p>"#,
                self.t("已删除资料夹：", "Collection deleted: "),
                escape(&deleted),
            ));
        } else if !selected.is_empty() && collection.is_none() {
            choice.push_str(&format!(
                r#"<p role="status" data-collection-unavailable>{}</p>"#,
                self.t(
                    "这份资料夹已删除或不属于当前账号。请从下面选择其他资料夹，或新建资料夹。",
                    "This collection was deleted or does not belong to this account. Choose another collection below or create one.",
                ),
            ));
        } else if data.is_empty() {
            choice.push_str(&format!(
                r#"<p class="research-empty">{}</p>"#,
                self.t(
                    "在题目、任务或 Library 成果旁选择「收藏到资料夹」即可整理材料。",
                    "Choose “Save to a collection” beside a problem, task or Library release to start collecting material.",
                ),
            ));
        }
        if !data.is_empty() {
            choice.push_str(&format!(
                r#"<label>{}<select data-collection-select>"#,
                self.t("打开资料夹", "Open collection")
            ));
            if collection.is_none() {
                choice.push_str(&format!(
                    r#"<option value="" disabled selected>{}</option>"#,
                    self.t("选择另一份资料夹", "Choose another collection")
                ));
            }
            for item in &data {
                let id = text(&item["id"]);
                choice.push_str(&format!(
                    r#"<option value="{}" {}>{} ({})</option>"#,
                    escape(id),
                    if collection.is_some() && selected == id {
                        "selected"
                    } else {
                        ""
                    },
                    escape(text(&item["title"])),
                    items(&item["items"]).len(),
                ));
            }
            choice.push_str("</select></label>");
        }
        let menu = self.element(CHOICE)?;
        menu.set_inner_html(&choice);
        let container = self.element(DETAIL)?;
        if collection == self.rendered.borrow().as_ref() {
            return Ok(());
        }
        if let Some(collection) = collection {
            self.render_detail(&container, collection)?;
        } else {
            container.set_text_content(None);
        }
        self.rendered.replace(collection.cloned());
        self.controls();
        Ok(())
    }

    fn render_detail(&self, root: &Element, collection: &Value) -> Result<(), JsValue> {
        let id = text(&collection["id"]);
        let previous = self.rendered.borrow();
        let previous = previous.as_ref().filter(|item| item["id"] == id);
        let draft = |selector, value: &Value, stored: &Value| {
            let live = field_value(root, selector);
            if previous.is_some() && live != text(stored) {
                live
            } else {
                text(value).to_owned()
            }
        };
        let keep_editor = previous.is_some()
            && root
                .query_selector("[data-collection-edit][open]")?
                .is_some();
        let name = draft(
            "[data-detail-name]",
            &collection["title"],
            &previous.unwrap_or(&Value::Null)["title"],
        );
        let description = draft(
            "[data-detail-description]",
            &collection["description"],
            &previous.unwrap_or(&Value::Null)["description"],
        );
        let mut body = format!(
            r#"<section data-collection-id="{id}"><h3 data-collection-heading></h3><div data-collection-description></div>
            <details data-collection-edit {open}><summary>{edit}</summary><form class="research-form" data-collection-submit="edit">
            <label class="research-field">{name_label}<input data-detail-name required maxlength="120" value="{name}"></label>
            <label class="research-field">{description_label}<textarea data-detail-description maxlength="2000"></textarea></label>
            <div data-collection-result></div><div class="research-actions">
            <button class="button" data-collection-write type="submit">{save}</button>
            <button class="text-button" data-collection-write data-collection-click="ask-delete" type="button" aria-expanded="{expanded}">{delete}</button></div>
            <div data-collection-confirm></div></form></details>"#,
            id = escape(id),
            open = if keep_editor { "open" } else { "" },
            edit = self.t("编辑资料夹", "Edit collection"),
            name_label = self.t("资料夹名称", "Collection name"),
            description_label = self.t("说明", "Description"),
            name = escape(&name),
            save = self.t("保存资料夹", "Save collection"),
            delete = self.t("删除资料夹", "Delete collection"),
            expanded = self.deletion.borrow().is_some(),
        );
        let records = items(&collection["items"]);
        self.chosen
            .borrow_mut()
            .retain(|key| records.iter().any(|r| r["id"] == key.as_str() && math(r)));
        if records.is_empty() {
            body.push_str(&format!(
                r#"<p class="research-empty">{}</p>"#,
                self.t(
                    "这个资料夹还没有收藏。",
                    "This collection has no bookmarks yet."
                )
            ));
        }
        let old_rows = root.query_selector_all("[data-bookmark-id]")?;
        let mut note_drafts = Vec::with_capacity(records.len());
        for item in records {
            let item_id = text(&item["id"]);
            let old =
                previous.and_then(|c| items(&c["items"]).iter().find(|old| old["id"] == item_id));
            let old_node = (0..old_rows.length())
                .filter_map(|i| old_rows.item(i)?.dyn_into::<Element>().ok())
                .find(|node| node.get_attribute("data-bookmark-id").as_deref() == Some(item_id));
            let (markup, note) = self.bookmark(item, old, old_node.as_ref());
            body.push_str(&markup);
            note_drafts.push(note);
        }
        if records.iter().any(math) {
            body.push_str(&format!(
                r#"<div class="research-actions"><button class="button" type="button" data-collection-write data-collection-click="prepare">{}</button></div>"#,
                self.t("用选中的数学成果准备研究", "Prepare research with selected mathematics"),
            ));
        }
        body.push_str(r#"<div data-collection-prepare-status></div></section>"#);
        root.set_inner_html(&body);
        self.element("[data-detail-description]")?
            .unchecked_into::<HtmlTextAreaElement>()
            .set_value(&description);
        self.context.prose.render_route(
            &self.element("[data-collection-heading]")?,
            text(&collection["title"]),
            false,
        )?;
        self.context.prose.render_route(
            &self.element("[data-collection-description]")?,
            text(&collection["description"]),
            true,
        )?;
        let new_rows = root.query_selector_all("[data-bookmark-id]")?;
        for (index, item) in records.iter().enumerate() {
            if let Some(article) = new_rows
                .item(index as u32)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                if let Some(note) = article.query_selector("[data-note-edit]")? {
                    note.unchecked_into::<HtmlTextAreaElement>()
                        .set_value(&note_drafts[index]);
                }
                if let Some(title) = article.query_selector("[data-bookmark-title]")? {
                    self.context
                        .prose
                        .render_route(&title, text(&item["title"]), false)?;
                }
                if !text(&item["note"]).is_empty()
                    && let Some(note) = article.query_selector("[data-bookmark-note]")?
                {
                    self.context
                        .prose
                        .render_route(&note, text(&item["note"]), true)?;
                }
            }
        }
        self.render_confirmation(collection)?;
        Ok(())
    }

    fn bookmark(
        &self,
        item: &Value,
        previous: Option<&Value>,
        old_node: Option<&Element>,
    ) -> (String, String) {
        let id = text(&item["id"]);
        let live_note = old_node.map(|node| field_value(node, "[data-note-edit]"));
        let note = match (previous, live_note.as_ref()) {
            (Some(old), Some(live)) if live != text(&old["note"]) => live,
            _ => text(&item["note"]),
        };
        let open = old_node.is_some_and(|node| {
            node.query_selector("details[open]")
                .ok()
                .flatten()
                .is_some()
        });
        let choose = if math(item) {
            format!(
                r#"<label class="research-bookmark-choice"><input type="checkbox" aria-label="{}" data-collection-math="{}" {}></label>"#,
                self.t("选择此数学成果", "Select this mathematics release"),
                escape(id),
                if self.chosen.borrow().contains(id) {
                    "checked"
                } else {
                    ""
                },
            )
        } else {
            String::new()
        };
        let source = if item["available"] == true && !text(&item["href"]).is_empty() {
            format!(
                r#"<a href="{}" data-bookmark-title></a>"#,
                escape(text(&item["href"]))
            )
        } else {
            format!(
                "<strong>{}</strong>",
                self.t("原内容已不可访问", "Original content is unavailable")
            )
        };
        let target = &item["target"];
        let prefix = |value: &Value| text(value).chars().take(12).collect::<String>();
        let metadata = match text(&target["kind"]) {
            "release" => text(&target["version"]).to_owned(),
            "task" => format!(
                "{} · {}",
                prefix(&target["taskVersion"]),
                prefix(&target["commit"])
            ),
            "theorem" => prefix(&target["statementVersionId"]),
            "share" => self.t("分享的证明", "Shared proof").to_owned(),
            _ => self.t("研究记录", "Research run").to_owned(),
        };
        let markup = format!(
            r#"<article class="research-event" data-bookmark-id="{id}"><div class="research-actions">{choose}{source}
            <span class="research-item-meta">{metadata}</span></div><div data-bookmark-note></div>
            <details {open}><summary>{edit}</summary><form class="research-form" data-collection-submit="note">
            <label class="research-field">{label}<textarea data-note-edit rows="2" maxlength="4000"></textarea></label>
            <div data-collection-result></div><div class="research-actions">
            <button class="button" data-collection-write type="submit">{save}</button>
            <button class="text-button" data-collection-write type="button" data-collection-click="remove-note">{remove}</button>
            </div></form></details></article>"#,
            id = escape(id),
            metadata = escape(&metadata),
            open = if open { "open" } else { "" },
            edit = self.t("编辑私人备注与收藏", "Edit private note and bookmark"),
            label = self.t("私人备注", "Private note"),
            save = self.t("保存备注", "Save note"),
            remove = self.t("移除收藏", "Remove bookmark"),
        );
        (markup, note.to_owned())
    }

    fn render_confirmation(&self, current: &Value) -> Result<(), JsValue> {
        let container = self.element("[data-collection-confirm]")?;
        let Some(confirm) = self
            .deletion
            .borrow()
            .as_ref()
            .map(|record| record.item.clone())
        else {
            container.set_text_content(None);
            return Ok(());
        };
        let changed = confirm["revision"] != current["revision"];
        let bookmarks = items(&confirm["items"]);
        let notes = bookmarks
            .iter()
            .filter(|item| !text(&item["note"]).trim().is_empty())
            .count();
        let stale = if changed {
            format!(
                r#"<p role="status">{}</p>"#,
                self.t(
                    "资料夹有更新，请取消后重新核对。",
                    "The collection changed. Cancel and review it again."
                )
            )
        } else {
            String::new()
        };
        container.set_inner_html(&format!(
            r#"<section class="research-event" data-collection-delete-confirm aria-label="{label}">
            <p><strong>{delete}{title}</strong></p><p>{count_label}{count} · {note_label}{notes}</p><p>{description}</p>{stale}
            <div class="research-actions"><button class="button" data-collection-write data-collection-click="cancel-delete" type="button">{cancel}</button>
            <button class="text-button" data-collection-write data-collection-click="delete" type="button" {disabled}>{sure}</button></div></section>"#,
            label=self.t("确认删除资料夹", "Confirm collection deletion"),
            delete=self.t("将删除资料夹：", "Delete collection: "),
            title=escape(text(&confirm["title"])),
            count_label=self.t("收藏数量：", "Bookmarks: "),
            count=bookmarks.len(),
            note_label=self.t("含私人备注：", "With private notes: "),
            description=self.t(
                "其中的收藏与私人备注会一并删除，无法撤销。原成果和研究记录不受影响。",
                "Its bookmarks and private notes will be deleted and cannot be undone. Original assets and research records stay unchanged.",
            ),
            cancel=self.t("取消", "Cancel"),
            disabled=if changed { "disabled" } else { "" },
            sure=self.t("确认删除资料夹与备注", "Delete collection and notes"),
        ));
        Ok(())
    }

    fn incoming_id(&self) -> String {
        let selected = self.incoming_selection.borrow();
        if !selected.is_empty() {
            return selected.clone();
        }
        self.data
            .borrow()
            .as_ref()
            .and_then(|items| items.first())
            .map(|item| text(&item["id"]).to_owned())
            .unwrap_or_else(|| "new".to_owned())
    }

    fn render_incoming(&self) -> Result<(), JsValue> {
        let Some(target) = &self.incoming_target else {
            return Ok(());
        };
        let control = self.element(INCOMING)?;
        let fields = self.element("[data-incoming-fields]")?;
        let data = self.data.borrow();
        let Some(collections) = data.as_ref() else {
            fields.set_inner_html(&format!(
                r#"<p role="status">{}</p>"#,
                self.t("正在读取资料夹…", "Loading collections…"),
            ));
            return Ok(());
        };
        let id = self.incoming_id();
        let mut html = String::new();
        if !collections.is_empty() {
            html.push_str(&format!(
                r#"<label>{}<select data-incoming-collection>"#,
                self.t("资料夹", "Collection")
            ));
            for item in collections {
                let key = text(&item["id"]);
                html.push_str(&format!(
                    r#"<option value="{}" {}>{}</option>"#,
                    escape(key),
                    if key == id { "selected" } else { "" },
                    escape(text(&item["title"])),
                ));
            }
            html.push_str(&format!(
                r#"<option value="new" {}>{}</option></select></label>"#,
                if id == "new" { "selected" } else { "" },
                self.t("新建资料夹", "New collection"),
            ));
        }
        if id == "new" {
            let title = field_value(&control, "[data-incoming-title]");
            html.push_str(&format!(
                r#"<label class="research-field">{}<input data-incoming-title required maxlength="120" value="{}"></label>"#,
                self.t("资料夹名称", "Collection name"), escape(&title),
            ));
        }
        let notes = self.incoming_notes.borrow();
        let note = notes
            .get(&id)
            .map(String::as_str)
            .or_else(|| {
                let collection = collections.iter().find(|item| item["id"] == id.as_str())?;
                items(&collection["items"])
                    .iter()
                    .find(|item| item["target"] == *target)
                    .map(|item| text(&item["note"]))
            })
            .unwrap_or("");
        html.push_str(&format!(
            r#"<label class="research-field">{}<textarea data-incoming-note rows="2" maxlength="4000"></textarea></label>
            <p class="research-status" role="status" data-incoming-saved {}>{}</p><div class="research-actions">
            <button class="button" type="submit" data-collection-write>{}</button><a class="text-button" href="workspace.html?tab=collections">{}</a></div>"#,
            self.t("私人备注（可选）", "Private note (optional)"),
            if self.incoming_saved.get() { "" } else { "hidden" },
            self.t("已保存到你的资料夹。", "Saved to your collection."),
            self.t("保存收藏", "Save bookmark"),
            self.t("管理资料夹", "Manage collections"),
        ));
        fields.set_inner_html(&html);
        self.element("[data-incoming-note]")?
            .unchecked_into::<HtmlTextAreaElement>()
            .set_value(note);
        if let Some(summary) = control.query_selector("summary")? {
            summary.set_text_content(Some(if self.incoming_saved.get() {
                self.t("已收藏", "Saved")
            } else {
                self.t("收藏到资料夹", "Save to a collection")
            }));
        }
        self.controls();
        Ok(())
    }

    fn change(&self, target: Element) {
        if target.has_attribute("data-collection-select") {
            let _ = self.choose(target.unchecked_into::<HtmlSelectElement>().value(), false);
        } else if target.has_attribute("data-incoming-collection") {
            self.incoming_selection
                .replace(target.unchecked_into::<HtmlSelectElement>().value());
            self.incoming_saved.set(false);
            let _ = self.render_incoming();
        } else if let Some(id) = target.get_attribute("data-collection-math") {
            if target.unchecked_into::<HtmlInputElement>().checked() {
                self.chosen.borrow_mut().insert(id);
            } else {
                self.chosen.borrow_mut().remove(&id);
            }
            self.controls();
        }
    }

    fn submit(self: &Rc<Self>, root: Element, action: &str) {
        match action {
            "create" => {
                let submitted = field_value(&root, "[data-collection-title]");
                let body = json!({ "title": submitted.trim() });
                self.start(root, Write::Create(submitted), "POST", API.into(), body);
            }
            "incoming" => self.save_incoming(root),
            "edit" | "note" => {
                let Some(current) = self.current() else {
                    return;
                };
                let base = format!("{API}/{}", enc(text(&current["id"])));
                let revision = &current["revision"];
                if action == "edit" {
                    let body = json!({
                        "expectedRevision":revision,
                        "title":field_value(&root, "[data-detail-name]"),
                        "description":field_value(&root, "[data-detail-description]"),
                    });
                    self.start(root, Write::Update, "PATCH", base, body);
                } else if let Some(item) = bookmark_id(&root) {
                    let body = json!({
                        "expectedRevision":revision,
                        "note":field_value(&root, "[data-note-edit]"),
                    });
                    self.start(
                        root,
                        Write::Update,
                        "PATCH",
                        format!("{base}/items/{}", enc(&item)),
                        body,
                    );
                }
            }
            _ => {}
        }
    }

    fn click(self: &Rc<Self>, button: Element, action: &str) {
        if action == "refresh" {
            self.refresh();
            return;
        }
        if self.busy.get() {
            return;
        }
        let Some(current) = self.current() else {
            return;
        };
        let base = format!("{API}/{}", enc(text(&current["id"])));
        let form = button.closest("form").ok().flatten();
        match action {
            "ask-delete" | "cancel-delete" => {
                let open = action == "ask-delete";
                self.deletion.replace(open.then(|| Confirmation {
                    item: current.clone(),
                }));
                if let Ok(ask) = self.element("[data-collection-click='ask-delete']") {
                    let _ = ask.set_attribute("aria-expanded", if open { "true" } else { "false" });
                }
                let _ = self.render_confirmation(&current);
            }
            "delete" => {
                let checked = self
                    .deletion
                    .borrow()
                    .as_ref()
                    .map(|record| record.item.clone());
                if let (Some(checked), Some(form)) = (checked, form)
                    && checked["revision"] == current["revision"]
                {
                    let body = json!({ "expectedRevision": checked["revision"] });
                    let action =
                        Write::Delete(text(&checked["id"]).into(), text(&checked["title"]).into());
                    self.start(form, action, "DELETE", base, body);
                }
            }
            "remove-note" => {
                if let Some(form) = form
                    && let Some(item) = bookmark_id(&form)
                {
                    let body = json!({ "expectedRevision": current["revision"] });
                    self.start(
                        form,
                        Write::Update,
                        "DELETE",
                        format!("{base}/items/{}", enc(&item)),
                        body,
                    );
                }
            }
            "prepare" => {
                let ids: Vec<String> = items(&current["items"])
                    .iter()
                    .filter_map(|item| {
                        item["id"]
                            .as_str()
                            .filter(|id| self.chosen.borrow().contains(*id))
                    })
                    .map(str::to_owned)
                    .collect();
                if ids.is_empty() {
                    return;
                }
                let body = json!({ "expectedRevision": current["revision"], "itemIds": ids });
                if let Ok(status) = self.element("[data-collection-prepare-status]") {
                    self.start(
                        status,
                        Write::Prepare,
                        "POST",
                        format!("{base}/prepare"),
                        body,
                    );
                }
            }
            _ => {}
        }
    }

    fn controls(&self) {
        let busy = self.busy.get();
        if let Ok(fields) = self.element("[data-incoming-fields]") {
            let _ = fields.toggle_attribute_with_force("disabled", busy);
        }
        let Ok(nodes) = self.root.query_selector_all("[data-collection-write]") else {
            return;
        };
        for index in 0..nodes.length() {
            if let Some(node) = nodes
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let role = node.get_attribute("data-collection-click");
                let disabled = match role.as_deref() {
                    Some("prepare") => self.chosen.borrow().is_empty(),
                    Some("delete") => self
                        .deletion
                        .borrow()
                        .as_ref()
                        .zip(self.current().as_ref())
                        .is_none_or(|(selected, current)| {
                            selected.item["revision"] != current["revision"]
                        }),
                    _ => false,
                };
                let _ = node.toggle_attribute_with_force("disabled", busy || disabled);
                if role.as_deref() == Some("prepare") {
                    node.set_text_content(Some(if busy {
                        self.t("正在检查固定版本…", "Checking fixed versions…")
                    } else {
                        self.t(
                            "用选中的数学成果准备研究",
                            "Prepare research with selected mathematics",
                        )
                    }));
                }
            }
        }
    }

    fn upsert(&self, next: Value) {
        let mut data = self.data.borrow_mut();
        let data = data.get_or_insert_with(Vec::new);
        if let Some(item) = data.iter_mut().find(|item| item["id"] == next["id"]) {
            *item = next;
        } else {
            data.push(next);
        }
    }

    fn message(&self, cause: &JsValue) -> String {
        if error_name(cause) == "AbortError" {
            return self
                .t(
                    "登录状态已更新，请重试。当前输入已保留。",
                    "Your sign-in was renewed. Please retry. Your input is preserved.",
                )
                .to_owned();
        }
        Reflect::get(cause, &"message".into())
            .ok()
            .and_then(|value| value.as_string())
            .or_else(|| cause.as_string())
            .unwrap_or_else(|| self.t("请求失败", "Request failed").to_owned())
    }

    fn result(&self, root: &Element, error: Option<&JsValue>) {
        let status = root
            .query_selector("[data-collection-result]")
            .ok()
            .flatten()
            .unwrap_or_else(|| root.clone());
        status.set_text_content(None);
        if let Some(cause) = error {
            show_error(&status, &self.message(cause));
            let label =
                if root.get_attribute("data-collection-submit").as_deref() == Some("incoming") {
                    self.t("重新读取资料夹后重试", "Reload collections and try again")
                } else {
                    self.t("读取最新内容后重试", "Refresh and try again")
                };
            let _ = status.insert_adjacent_html("beforeend", &format!(
                r#"<button class="text-button" type="button" data-collection-click="refresh">{label}</button>"#,
            ));
        }
    }

    fn start(
        self: &Rc<Self>,
        root: Element,
        action: Write,
        method: &str,
        path: String,
        body: Value,
    ) {
        if self.busy.replace(true) {
            return;
        }
        self.result(&root, None);
        self.controls();
        let verb = method.to_owned();
        let panel = self.clone();
        spawn_local(async move {
            let result = panel.write(&verb, path, body).await;
            if panel.lifetime.signal().aborted() {
                return;
            }
            panel.busy.set(false);
            match result {
                Ok(value) => {
                    let form_kind = root.get_attribute("data-collection-submit");
                    let bookmark = bookmark_id(&root);
                    if let Err(cause) = panel.apply_result(action, &value) {
                        panel.result(&root, Some(&cause));
                    } else {
                        panel.show_saved(&root, form_kind.as_deref(), bookmark.as_deref(), &value);
                    }
                }
                Err(cause) => panel.result(&root, Some(&cause)),
            }
            panel.controls();
        });
    }

    fn show_saved(
        &self,
        root: &Element,
        form: Option<&str>,
        bookmark: Option<&str>,
        response: &Value,
    ) {
        let saved_id = text(&response["item"]["id"]);
        let form = match form {
            Some("create") => Some(root.clone()),
            Some("edit") if *self.selection.borrow() == saved_id => {
                self.element("[data-collection-submit='edit']").ok()
            }
            Some("note") if *self.selection.borrow() == saved_id => {
                let Ok(rows) = self.root.query_selector_all("[data-bookmark-id]") else {
                    return;
                };
                (0..rows.length())
                    .filter_map(|i| rows.item(i)?.dyn_into::<Element>().ok())
                    .find(|row| row.get_attribute("data-bookmark-id").as_deref() == bookmark)
                    .and_then(|row| row.query_selector("form").ok().flatten())
            }
            _ => None,
        };
        if let Some(form) = form
            && let Ok(Some(status)) = form.query_selector("[data-collection-result]")
        {
            status.set_inner_html(&format!(
                r#"<p class="research-status" role="status">{}</p>"#,
                self.t("已保存。", "Saved."),
            ));
        }
    }

    async fn write(&self, method: &str, path: String, body: Value) -> Result<Value, JsValue> {
        let key = format!("{method} {path}");
        let input: Object = JSON::parse(&body.to_string())?.dyn_into()?;
        let request = self
            .mutations
            .borrow_mut()
            .entry(key.clone())
            .or_default()
            .begin(method.into(), path, &input)?
            .ok_or("Collection request is already pending")?;
        let options = RequestInit::new();
        options.set_method(&request.method);
        options.set_signal(Some(&self.lifetime.signal()));
        options.set_body(&request.body.into());
        let result = self
            .context
            .transport
            .request(request.url, options.unchecked_into())
            .await;
        // Keep the original request ID after a lost response so the user can safely retry.
        let status = result
            .as_ref()
            .err()
            .and_then(|cause| Reflect::get(cause, &"status".into()).ok())
            .and_then(|status| status.as_f64())
            .map(|status| status as u16);
        if let Some(mutation) = self.mutations.borrow_mut().get_mut(&key) {
            mutation.finish(result.is_ok(), status);
        }
        let raw = String::from(JSON::stringify(&result?)?);
        serde_json::from_str(&raw).map_err(|err| err.to_string().into())
    }

    fn apply_result(self: &Rc<Self>, action: Write, result: &Value) -> Result<(), JsValue> {
        let item = &result["item"];
        match action {
            Write::Create(submitted) => {
                self.upsert(item.clone());
                self.choose(text(&item["id"]).to_owned(), false)?;
                let form = self.element(FORM)?;
                if field_value(&form, "[data-collection-title]") == submitted
                    && let Some(input) = form.query_selector("[data-collection-title]")?
                {
                    input.unchecked_into::<HtmlInputElement>().set_value("");
                }
            }
            Write::Update => self.upsert(item.clone()),
            Write::Delete(id, title) => {
                if let Some(data) = self.data.borrow_mut().as_mut() {
                    data.retain(|item| item["id"] != id.as_str());
                }
                if *self.selection.borrow() == id {
                    self.deleted.replace(title);
                    self.deletion.take();
                    self.chosen.borrow_mut().clear();
                }
            }
            Write::Prepare => return self.open_preparation(item),
        }
        self.read_generation
            .set(self.read_generation.get().wrapping_add(1));
        self.render()?;
        self.render_incoming()?;
        self.refresh();
        Ok(())
    }

    fn save_incoming(self: &Rc<Self>, root: Element) {
        let Some(target) = self.incoming_target.clone() else {
            return;
        };
        if self.busy.replace(true) {
            return;
        }
        self.result(&root, None);
        self.controls();
        let initial = self.incoming_id();
        let title = field_value(&root, "[data-incoming-title]");
        let draft_note = self.incoming_notes.borrow().get(&initial).cloned();
        let panel = self.clone();
        spawn_local(async move {
            let result = panel
                .save_bookmark(&initial, &title, draft_note, target)
                .await;
            if panel.lifetime.signal().aborted() {
                return;
            }
            panel.busy.set(false);
            panel.result(&root, result.as_ref().err());
            let _ = panel.render();
            let _ = panel.render_incoming();
            panel.controls();
            panel.refresh();
        });
    }

    async fn save_bookmark(
        &self,
        initial: &str,
        title: &str,
        draft: Option<String>,
        target: Value,
    ) -> Result<(), JsValue> {
        let collection = if initial == "new" {
            let created = self
                .write("POST", API.into(), json!({ "title": title.trim() }))
                .await?["item"]
                .clone();
            self.upsert(created.clone());
            self.read_generation
                .set(self.read_generation.get().wrapping_add(1));
            let id = text(&created["id"]);
            self.incoming_selection.replace(id.to_owned());
            let mut notes = self.incoming_notes.borrow_mut();
            if let Some(draft) = notes.remove("new") {
                notes.insert(id.to_owned(), draft);
            }
            created
        } else {
            self.data
                .borrow()
                .as_ref()
                .and_then(|data| data.iter().find(|item| item["id"] == initial))
                .cloned()
                .ok_or("Collection is no longer available")?
        };
        let id = text(&collection["id"]);
        let mut input = json!({ "expectedRevision": collection["revision"], "target": target });
        if let Some(note) = draft {
            input["note"] = note.into();
        }
        let saved = self
            .write("POST", format!("{API}/{}/items", enc(id)), input)
            .await?;
        self.upsert(saved["item"].clone());
        self.read_generation
            .set(self.read_generation.get().wrapping_add(1));
        self.incoming_notes.borrow_mut().remove(id);
        self.incoming_saved.set(true);
        Ok(())
    }

    fn open_preparation(&self, item: &Value) -> Result<(), JsValue> {
        let failed = || {
            JsValue::from_str(self.t(
            "浏览器未能保存配置选择，请从成果版本页逐项带入工作台。",
            "The browser could not save the selection. Open each release in the workbench individually.",
        ))
        };
        let first = items(&item["refs"]).first().ok_or_else(failed)?;
        let window = self.context.window.clone();
        let storage = Closure::<dyn FnMut() -> JsValue>::new(move || {
            window
                .session_storage()
                .ok()
                .flatten()
                .map_or(JsValue::NULL, Into::into)
        });
        let mut drafts = OwnedDrafts::new(
            storage.as_ref().unchecked_ref::<Function>().clone(),
            DRAFT_OWNER.into(),
            [
                "theorem-os.web-draft.v1",
                "theorem-os.web-draft-recovery.v1",
                "theorem-os.web-submission.v1",
                SELECTION,
                ENVIRONMENT,
                "theorem-os.research-entry.v1",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        );
        drafts.bind(self.context.owner.clone());
        drafts
            .set_item(SELECTION, &item["refs"].to_string())
            .map_err(|_| failed())?;
        drafts
            .set_item(ENVIRONMENT, text(&item["configuration"]["environment"]))
            .map_err(|_| failed())?;
        self.context.window.location().assign(&format!(
            "./?researchAsset={}&researchVersion={}",
            enc(text(&first["assetId"])),
            enc(text(&first["version"])),
        ))
    }
}

enum Write {
    Create(String),
    Update,
    Delete(String, String),
    Prepare,
}

fn bookmark_id(root: &Element) -> Option<String> {
    root.closest("[data-bookmark-id]")
        .ok()
        .flatten()?
        .get_attribute("data-bookmark-id")
}

fn math(item: &Value) -> bool {
    item["available"] == true && item["assetType"] == "mathematics"
}

fn error_name(cause: &JsValue) -> String {
    Reflect::get(cause, &"name".into())
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_default()
}
