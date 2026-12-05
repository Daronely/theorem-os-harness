use super::{Context, Mounted, profile};
use crate::{
    browser::Listener, markup_text::escape_html as escape, research_mutation::ResearchMutation,
    workbench_messages::translate,
};
use js_sys::{Array, Date, Object, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
    HtmlTextAreaElement, RequestInit, UrlSearchParams,
};

fn node<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(selector))?
        .dyn_into()
        .map_err(Into::into)
}

fn value(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(object: &JsValue, key: &str) -> String {
    value(object, key).as_string().unwrap_or_default()
}

fn strings(object: &JsValue, key: &str) -> Vec<String> {
    let list = value(object, key);
    if Array::is_array(&list) {
        Array::from(&list)
            .iter()
            .filter_map(|item| item.as_string())
            .collect()
    } else {
        Vec::new()
    }
}

fn revision(object: &JsValue) -> f64 {
    value(object, "revision").as_f64().unwrap_or_default()
}

fn status(error: &JsValue) -> Option<u16> {
    value(error, "status").as_f64().map(|status| status as u16)
}

fn request_error(context: &Context, error: &JsValue) -> String {
    if string(error, "name") == "AbortError" {
        return context
            .text(
                "登录状态已更新，请重试。当前输入已保留。",
                "Your sign-in was renewed. Please retry. Your input is preserved.",
            )
            .into();
    }
    error
        .as_string()
        .or_else(|| value(error, "message").as_string())
        .unwrap_or_else(|| {
            context
                .text("请求失败，请重试。", "Request failed. Please retry.")
                .into()
        })
}

struct Fields {
    name: HtmlInputElement,
    fields: HtmlInputElement,
    bio: HtmlTextAreaElement,
    links: HtmlTextAreaElement,
    visibility: HtmlSelectElement,
}

fn split(raw: &str, separators: &[char]) -> Vec<String> {
    raw.split(separators)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Fields {
    fn set(&self, profile: &JsValue) {
        self.name.set_value(&string(profile, "displayName"));
        self.fields
            .set_value(&strings(profile, "fields").join(", "));
        self.bio.set_value(&string(profile, "bio"));
        self.links.set_value(&strings(profile, "links").join("\n"));
        self.visibility.set_value(&string(profile, "visibility"));
    }

    fn fields(&self) -> Vec<String> {
        split(&self.fields.value(), &[',', '，', '\n'])
    }

    fn links(&self) -> Vec<String> {
        split(&self.links.value(), &['\n'])
    }

    fn matches(&self, profile: &JsValue) -> bool {
        self.name.value().trim() == string(profile, "displayName")
            && self.fields() == strings(profile, "fields")
            && self.bio.value() == string(profile, "bio")
            && self.links() == strings(profile, "links")
            && self.visibility.value() == string(profile, "visibility")
    }

    fn intent(&self, revision: f64) -> Result<Object, JsValue> {
        let input = Object::new();
        for (key, value) in [
            ("displayName", JsValue::from_str(self.name.value().trim())),
            (
                "fields",
                self.fields()
                    .into_iter()
                    .map(JsValue::from)
                    .collect::<Array>()
                    .into(),
            ),
            ("bio", self.bio.value().into()),
            (
                "links",
                self.links()
                    .into_iter()
                    .map(JsValue::from)
                    .collect::<Array>()
                    .into(),
            ),
            ("visibility", self.visibility.value().into()),
            ("expectedRevision", revision.into()),
        ] {
            Reflect::set(&input, &key.into(), &value)?;
        }
        Ok(input)
    }
}

struct EditorState {
    context: Context,
    profile: RefCell<JsValue>,
    draft_revision: Cell<f64>,
    fields: Fields,
    facts: [Element; 5],
    conflict: HtmlElement,
    keep: HtmlButtonElement,
    replace: HtmlButtonElement,
    retry_read: HtmlButtonElement,
    error: HtmlElement,
    message: HtmlElement,
    save: HtmlButtonElement,
    mutation: RefCell<ResearchMutation>,
    busy: Cell<bool>,
    refresh: Rc<dyn Fn()>,
}

impl EditorState {
    fn newer(&self) -> bool {
        revision(&self.profile.borrow()) > self.draft_revision.get()
    }

    fn render(&self) {
        let newer = self.newer();
        let busy = self.busy.get();
        self.conflict.set_hidden(!newer);
        if newer {
            let profile = self.profile.borrow();
            let visibility = if string(&profile, "visibility") == "public" {
                self.context.text("公开", "Public")
            } else {
                self.context.text("仅自己", "Private")
            };
            for (node, text) in self.facts.iter().zip([
                string(&profile, "displayName"),
                strings(&profile, "fields").join(", "),
                string(&profile, "bio"),
                strings(&profile, "links").join("\n"),
                visibility.into(),
            ]) {
                node.set_text_content(Some(if text.is_empty() { "—" } else { &text }));
            }
        }
        self.keep.set_disabled(busy);
        self.replace.set_disabled(busy);
        self.retry_read.set_hidden(newer || self.error.hidden());
        self.save.set_disabled(newer || busy);
        self.save.set_text_content(Some(if busy {
            self.context.text("正在保存…", "Saving…")
        } else {
            self.context.text("保存资料", "Save profile")
        }));
    }

    fn choose(&self, keep: bool) {
        if self.busy.get() || !self.newer() {
            return;
        }
        let profile = self.profile.borrow();
        // An unchanged intent may already have been saved before its response was lost.
        if !keep || !self.fields.matches(&profile) {
            self.mutation.borrow_mut().reset();
            show(&self.message, "");
        }
        show(&self.error, "");
        if !keep {
            self.fields.set(&profile);
        }
        self.draft_revision.set(revision(&profile));
        self.render();
    }

    fn submit(state: &Rc<Self>) {
        if state.busy.get() || state.newer() {
            return;
        }
        let packet = match state
            .fields
            .intent(state.draft_revision.get())
            .and_then(|intent| {
                state.mutation.borrow_mut().begin(
                    "PUT".into(),
                    "/api/research/profile".into(),
                    &intent,
                )
            }) {
            Ok(Some(packet)) => packet,
            Ok(None) => return,
            Err(error) => {
                show(&state.error, &request_error(&state.context, &error));
                state.render();
                return;
            }
        };
        state.busy.set(true);
        show(&state.error, "");
        show(&state.message, "");
        state.render();
        let transport = state.context.transport.clone();
        let state = Rc::downgrade(state);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&packet.method);
            options.set_body(&packet.body.into());
            let result = transport
                .request(packet.url, options.unchecked_into())
                .await;
            let Some(state) = state.upgrade() else { return };
            state
                .mutation
                .borrow_mut()
                .finish(result.is_ok(), result.as_ref().err().and_then(status));
            match result {
                Ok(result) => {
                    state.draft_revision.set(revision(&value(&result, "item")));
                    show(&state.message, state.context.text("已保存。", "Saved."));
                }
                Err(error) => show(&state.error, &request_error(&state.context, &error)),
            }
            state.busy.set(false);
            state.render();
            (state.refresh)();
        });
    }
}

fn show(element: &HtmlElement, text: &str) {
    element.set_text_content(Some(text));
    element.set_hidden(text.is_empty());
}

pub(super) struct Editor {
    state: Rc<EditorState>,
    _listeners: Vec<Listener>,
}

impl Editor {
    pub(super) fn update(&self, profile: JsValue) -> Result<(), JsValue> {
        if revision(&profile) >= revision(&self.state.profile.borrow()) {
            self.state.profile.replace(profile);
            self.state.render();
        }
        Ok(())
    }
}

pub(super) fn mount_editor(
    container: &Element,
    context: Context,
    profile: JsValue,
    refresh: Rc<dyn Fn()>,
) -> Result<Editor, JsValue> {
    let text = |zh, en| escape(context.text(zh, en));
    let t = |key| escape(&translate(context.english, key, &[]));
    container.set_inner_html(&format!(
        r#"<form class="research-form">
<label class="research-field"><span>{name}</span><input data-name required maxlength="80"></label>
<label class="research-field"><span>{fields}</span><input data-fields></label>
<label class="research-field"><span>{bio}</span><textarea data-bio rows="4" maxlength="4000"></textarea></label>
<label class="research-field"><span>{links}</span><textarea data-links rows="2"></textarea></label>
<label>{visibility}<select data-visibility><option value="private">{private}</option><option value="public">{public}</option></select></label>
<section class="research-publication" aria-label="{review}" hidden>
<p class="research-status">{changed}</p>
<dl class="research-facts">
<div><dt>{latest_name}</dt><dd data-latest-name></dd></div>
<div><dt>{latest_fields}</dt><dd data-latest-fields></dd></div>
<div><dt>{latest_bio}</dt><dd data-latest-bio></dd></div>
<div><dt>{latest_links}</dt><dd data-latest-links></dd></div>
<div><dt>{latest_visibility}</dt><dd data-latest-visibility></dd></div>
</dl>
<div class="research-actions">
<button class="button" type="button" data-keep>{keep}</button>
<button class="button" type="button" data-replace>{replace}</button>
</div>
<p class="research-field-note">{note}</p>
</section>
<button class="text-button" type="button" data-refresh hidden>{refresh_label}</button>
<p class="research-error" role="alert" hidden></p>
<p class="research-status" role="status" hidden></p>
<button class="button button-primary" type="submit"></button>
</form>"#,
        name = text("显示名", "Display name"),
        fields = text("研究领域，用逗号分隔", "Research fields, separated by commas"),
        bio = text("简介", "Biography"),
        links = text("公开链接，每行一个", "Public links, one per line"),
        visibility = text("资料可见范围", "Profile visibility"),
        private = text("仅自己", "Private"),
        public = text("公开", "Public"),
        review = t("核对最新资料"),
        changed = t("资料已在其他页面更新。你的编辑仍保留，请核对后选择如何继续。"),
        latest_name = t("最新显示名"),
        latest_fields = t("最新研究领域"),
        latest_bio = t("最新简介"),
        latest_links = t("最新公开链接"),
        latest_visibility = t("最新可见范围"),
        keep = t("已核对，保留我的编辑"),
        replace = t("使用最新资料替换当前编辑"),
        note = t("保留编辑后仍需点击保存，确认提交你的资料。"),
        refresh_label = t("读取最新资料，保留编辑"),
    ));
    let form: Element = node(container, "form")?;
    let fields = Fields {
        name: node(&form, "[data-name]")?,
        fields: node(&form, "[data-fields]")?,
        bio: node(&form, "[data-bio]")?,
        links: node(&form, "[data-links]")?,
        visibility: node(&form, "[data-visibility]")?,
    };
    fields.set(&profile);
    let state = Rc::new(EditorState {
        context,
        draft_revision: Cell::new(revision(&profile)),
        profile: RefCell::new(profile),
        fields,
        facts: [
            node(&form, "[data-latest-name]")?,
            node(&form, "[data-latest-fields]")?,
            node(&form, "[data-latest-bio]")?,
            node(&form, "[data-latest-links]")?,
            node(&form, "[data-latest-visibility]")?,
        ],
        conflict: node(&form, ".research-publication")?,
        keep: node(&form, "[data-keep]")?,
        replace: node(&form, "[data-replace]")?,
        retry_read: node(&form, "[data-refresh]")?,
        error: node(&form, "[role=alert]")?,
        message: node(&form, "[role=status]")?,
        save: node(&form, "button[type=submit]")?,
        mutation: RefCell::new(ResearchMutation::new()),
        busy: Cell::new(false),
        refresh,
    });
    let weak = Rc::downgrade(&state);
    let listeners = vec![
        Listener::new(form.into(), "submit", {
            let weak = weak.clone();
            move |event| {
                event.prevent_default();
                if let Some(state) = weak.upgrade() {
                    EditorState::submit(&state);
                }
            }
        })?,
        Listener::new(state.keep.clone().into(), "click", {
            let weak = weak.clone();
            move |_| {
                if let Some(state) = weak.upgrade() {
                    state.choose(true);
                }
            }
        })?,
        Listener::new(state.replace.clone().into(), "click", {
            let weak = weak.clone();
            move |_| {
                if let Some(state) = weak.upgrade() {
                    state.choose(false);
                }
            }
        })?,
        Listener::new(state.retry_read.clone().into(), "click", move |_| {
            if let Some(state) = weak.upgrade() {
                (state.refresh)();
            }
        })?,
    ];
    state.render();
    Ok(Editor {
        state,
        _listeners: listeners,
    })
}

const FEED_REFRESH: f64 = 15_000.0;

struct FeedState {
    context: Context,
    input: HtmlInputElement,
    rows: Element,
    error: HtmlElement,
    pending: RefCell<Option<AbortController>>,
    timer: Cell<Option<i32>>,
    paused: Cell<bool>,
    due_at: Cell<f64>,
    tick: Closure<dyn FnMut()>,
}

impl FeedState {
    fn clear_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.context.window.clear_timeout_with_handle(timer);
        }
    }

    fn visible(&self) -> bool {
        self.context
            .window
            .document()
            .is_some_and(|document| !document.hidden())
    }

    fn schedule(&self) {
        self.clear_timer();
        let delay = (self.due_at.get() - Date::now()).max(0.0).ceil() as i32;
        let timer = self
            .context
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(
                self.tick.as_ref().unchecked_ref(),
                delay,
            )
            .ok();
        self.timer.set(timer);
    }

    fn read(state: &Rc<Self>) {
        state.clear_timer();
        state.paused.set(false);
        if let Some(pending) = state.pending.take() {
            pending.abort();
        }
        let controller = match AbortController::new() {
            Ok(controller) => controller,
            Err(error) => {
                show(&state.error, &request_error(&state.context, &error));
                return;
            }
        };
        let signal = controller.signal();
        state.pending.replace(Some(controller));
        let transport = state.context.transport.clone();
        let field = state.input.value();
        let url = format!(
            "/api/research/feed?field={}&limit=30",
            String::from(js_sys::encode_uri_component(&field))
        );
        let state = Rc::downgrade(state);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = transport.request(url, options.unchecked_into()).await;
            let Some(state) = state.upgrade() else { return };
            if signal.aborted() {
                return;
            }
            state.pending.take();
            let mut retry_at: f64 = 0.0;
            match result {
                Ok(data) => match state.render(&data, &field) {
                    Ok(()) => show(&state.error, ""),
                    Err(error) => show(&state.error, &request_error(&state.context, &error)),
                },
                Err(error) => {
                    let name = string(&error, "name");
                    retry_at = value(&error, "retryAt").as_f64().unwrap_or_default();
                    if retry_at <= Date::now()
                        && matches!(name.as_str(), "AbortError" | "ResearchSessionChangedError")
                        && transport.is_bound()
                    {
                        Self::read(&state);
                        return;
                    }
                    if matches!(status(&error), Some(401 | 403 | 404)) {
                        state.rows.set_text_content(None);
                    }
                    show(&state.error, &request_error(&state.context, &error));
                }
            }
            if state.visible() {
                state.due_at.set((Date::now() + FEED_REFRESH).max(retry_at));
                state.schedule();
            } else {
                state.due_at.set(retry_at);
                state.paused.set(true);
            }
        });
    }

    fn render(&self, data: &JsValue, field: &str) -> Result<(), JsValue> {
        let params = UrlSearchParams::new_with_str(&self.context.window.location().search()?)?;
        if field.is_empty() {
            params.delete("feedField");
        } else {
            params.set("feedField", field);
        }
        let search = format!("?{}", params.to_string());
        let mut html = String::new();
        let items = Array::from(&value(data, "items"));
        for event in items.iter() {
            let href = profile::event_href(&self.context, &event, "research-feed", Some(&search))?;
            let actor = value(&event, "actor");
            let actor_href = self.context.context_href(&format!(
                "people.html?id={}",
                String::from(js_sys::encode_uri_component(&string(&actor, "id"))),
            ));
            let created = string(&event, "createdAt");
            let unread = if value(&event, "read") == JsValue::FALSE {
                format!(
                    "<span class=\"research-chip\">{}</span>",
                    self.context.text("未读", "Unread")
                )
            } else {
                String::new()
            };
            let summary = escape(&string(&event, "summary"));
            let summary = match href {
                Some(href) => format!("<a href=\"{}\">{summary}</a>", escape(&href)),
                None => summary,
            };
            use std::fmt::Write;
            let _ = write!(
                html,
                r#"<article class="research-event" data-research-feed-event="{id}">
<div class="research-item-meta"><a href="{actor_href}">{actor}</a><time datetime="{created}">{stamp}</time>{unread}</div>
<p>{summary}</p></article>"#,
                id = escape(&string(&event, "id")),
                actor_href = escape(&actor_href),
                actor = escape(&string(&actor, "displayName")),
                created = escape(&created),
                stamp = escape(&crate::research_inbox::stamp(
                    self.context.english,
                    &created
                )),
            );
        }
        if items.length() == 0 {
            html =
                format!("<p class=\"research-empty\">{}</p>", self.context.text(
                "暂时没有动态。关注数学家或定理后，相关进展会出现在这里。",
                "No updates yet. Follow researchers or theorems to see their progress here.",
            ));
        }
        self.rows.set_inner_html(&html);
        Ok(())
    }
}

impl Drop for FeedState {
    fn drop(&mut self) {
        self.clear_timer();
        if let Some(pending) = self.pending.take() {
            pending.abort();
        }
    }
}

pub(super) fn mount_feed(container: &Element, context: Context) -> Result<Mounted, JsValue> {
    container.set_inner_html(&format!(
        r#"<section id="research-feed" class="research-panel">
<div class="research-section-head"><div><h2>{}</h2><p>{}</p></div></div>
<label class="research-field"><span>{}</span><input placeholder="{}"></label>
<p class="research-error" role="alert" hidden></p><div data-feed-rows></div>
</section>"#,
        context.text("同行动态", "Following feed"),
        context.text(
            "你关注的数学家和定理的可见更新。",
            "Visible updates from mathematicians and theorems you follow."
        ),
        context.text("按领域筛选", "Filter by field"),
        context.text("输入研究领域", "Enter a research field"),
    ));
    let input: HtmlInputElement = node(container, "input")?;
    let params = UrlSearchParams::new_with_str(&context.window.location().search()?)?;
    input.set_value(&params.get("feedField").unwrap_or_default());
    let rows = node(container, "[data-feed-rows]")?;
    let error = node(container, "[role=alert]")?;
    let document = context
        .window
        .document()
        .ok_or("Missing browser document")?;
    let state: Rc<FeedState> = Rc::new_cyclic(|weak: &std::rc::Weak<FeedState>| {
        let weak = weak.clone();
        FeedState {
            context,
            input,
            rows,
            error,
            pending: RefCell::new(None),
            timer: Cell::new(None),
            paused: Cell::new(false),
            due_at: Cell::new(0.0),
            tick: Closure::new(move || {
                if let Some(state) = weak.upgrade() {
                    state.timer.take();
                    if state.visible() {
                        FeedState::read(&state);
                    } else {
                        state.paused.set(true);
                    }
                }
            }),
        }
    });
    let listeners = vec![
        Listener::new(state.input.clone().into(), "input", {
            let state = Rc::downgrade(&state);
            move |_| {
                if let Some(state) = state.upgrade() {
                    state.rows.set_text_content(None);
                    show(&state.error, "");
                    FeedState::read(&state);
                }
            }
        })?,
        Listener::new(document.into(), "visibilitychange", {
            let state = Rc::downgrade(&state);
            move |_| {
                if let Some(state) = state.upgrade()
                    && state.paused.get()
                    && state.visible()
                {
                    state.schedule();
                }
            }
        })?,
    ];
    FeedState::read(&state);
    Ok(Mounted::new((state, listeners)))
}
