use crate::{
    browser::Listener,
    markup_text::{escape_html as escape, text},
};
use js_sys::{Array, Function, JSON, Promise, Reflect, encode_uri_component};
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, HtmlElement, HtmlSelectElement, Url, UrlSearchParams, Window,
};

#[derive(Clone, Copy)]
enum Read {
    History,
    Runs,
    Brief,
}

struct Reader {
    root: Element,
    window: Window,
    english: bool,
    helpers: JsValue,
    history_id: String,
    selected: String,
    project: String,
    options: Vec<(String, String)>,
    primary: Option<AbortController>,
    secondary: Option<AbortController>,
}

#[wasm_bindgen]
pub struct WorkspaceRecords {
    state: Rc<RefCell<Reader>>,
    _listeners: Vec<Listener>,
}

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn enc(value: &str) -> String {
    String::from(encode_uri_component(value))
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

impl Reader {
    fn label(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn node(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| selector.into())
    }

    fn hide(&self, selector: &str, hidden: bool) -> Result<(), JsValue> {
        self.node(selector)?
            .unchecked_ref::<HtmlElement>()
            .set_hidden(hidden);
        Ok(())
    }

    fn helper(&self, name: &str) -> Result<Function, JsValue> {
        field(&self.helpers, name).dyn_into()
    }

    fn format(&self, kind: &str, value: &JsValue) -> Result<String, JsValue> {
        Ok(self
            .helper("format")?
            .call2(&JsValue::UNDEFINED, &kind.into(), value)?
            .as_string()
            .unwrap_or_default())
    }

    fn clear_slot(&self, container: &Element) -> Result<(), JsValue> {
        let slots = container.query_selector_all("[data-record-mount]")?;
        for index in 0..slots.length() {
            if let Some(node) = slots.get(index) {
                self.helper("mount")?
                    .call2(&JsValue::UNDEFINED, &node, &"clear".into())?;
            }
        }
        Ok(())
    }

    fn mount(&self, selector: &str, kind: &str, value: &JsValue) -> Result<(), JsValue> {
        self.helper("mount")?.call3(
            &JsValue::UNDEFINED,
            self.node(selector)?.as_ref(),
            &kind.into(),
            value,
        )?;
        Ok(())
    }

    fn primary_outcome(&self, message: &str) -> Result<(), JsValue> {
        self.node("[data-record-error]")?
            .set_text_content(Some(message));
        self.hide("[data-record-error]", message.is_empty())?;
        self.hide("[data-record-retry]", message.is_empty())?;
        self.hide("[data-record-loading]", true)
    }

    fn secondary_outcome(&self, message: &str) -> Result<(), JsValue> {
        self.node("[data-brief-error]")?
            .set_text_content(Some(message));
        self.hide("[data-brief-error]", message.is_empty())?;
        self.hide("[data-brief-retry]", message.is_empty())?;
        self.hide("[data-brief-loading]", true)
    }

    fn render_history(&self, record: &JsValue) -> Result<(), JsValue> {
        let target = self.node("[data-record-content]")?;
        self.clear_slot(&target)?;
        let id = escape(&string(record, "id"));
        let at = escape(&self.format("date", &field(record, "updatedAt"))?);
        let mut html = format!(
            r#"<article data-research-history="{id}"><p><span data-record-mount="context"></span> · {at}</p><h3 data-record-mount="title"></h3>"#,
        );
        let observation = field(record, "observationRef");
        if observation.is_object() {
            let sequence = field(&observation, "sequence").as_f64().unwrap_or_default();
            let digest: String = string(&observation, "stateDigest")
                .chars()
                .take(16)
                .collect();
            let _ = write!(
                html,
                "<p>{} {sequence} · <code>{}</code></p>",
                self.label("保存的观察", "Saved observation"),
                escape(&digest)
            );
        }
        html.push_str(r#"<div data-record-mount="evidence"></div>"#);
        let check = field(record, "check");
        if check.is_object() {
            let outcome = if field(&field(&check, "record"), "passed").as_bool() == Some(true) {
                self.label("检查通过", "Check passed")
            } else {
                self.label("检查未通过", "Check failed")
            };
            let json = String::from(JSON::stringify_with_replacer_and_space(
                &check,
                &JsValue::NULL,
                &2.into(),
            )?);
            let _ = write!(
                html,
                r#"<section data-history-check><h4>{}</h4><p>{outcome}</p><pre class="research-block-code" tabindex="0"><code>{}</code></pre></section>"#,
                self.label("当时保存的检查回执", "Check receipt saved at this point"),
                escape(&json)
            );
        }
        let source = field(record, "source");
        if source.is_object() {
            let _ = write!(
                html,
                r#"<details open data-history-source><summary>{} · {}</summary><p>Commit: <code>{}</code></p><p>SHA-256: <code>{}</code></p><pre class="research-block-code"><code>{}</code></pre></details>"#,
                self.label("当时保存的源码", "Source saved at this point"),
                escape(&string(&source, "file")),
                escape(&string(&source, "commit")),
                escape(&string(&source, "digest")),
                escape(&string(&source, "text"))
            );
        }
        let brief = field(record, "snapshot");
        if brief.is_object() {
            let _ = write!(
                html,
                r#"<details><summary>{}</summary><div data-record-mount="brief"></div></details>"#,
                self.label(
                    "定稿时的完整研究记录",
                    "Complete research record at the time of the conclusion"
                )
            );
        }
        let href = string(record, "originHref");
        if !href.is_empty() {
            let _ = write!(
                html,
                r#"<a class="button" href="{}">{}</a>"#,
                escape(&href),
                self.label("打开讨论与处理记录", "Open discussion and decision records")
            );
        }
        html.push_str("</article>");
        target.set_inner_html(&html);
        self.mount(
            "[data-record-mount=context]",
            "inline",
            &field(record, "context"),
        )?;
        self.mount(
            "[data-record-mount=title]",
            "inline",
            &field(record, "title"),
        )?;
        let task = field(record, "task");
        let (kind, evidence) = if task.is_object() {
            ("task", task)
        } else {
            ("prose", field(record, "text"))
        };
        self.mount("[data-record-mount=evidence]", kind, &evidence)?;
        if brief.is_object() {
            self.mount("[data-record-mount=brief]", "brief", &brief)?;
        }
        Ok(())
    }

    fn render_options(&mut self, ledger: &JsValue) -> Result<(), JsValue> {
        let mut markup = format!(
            r#"<option value="">{}</option>"#,
            self.label("选择一次研究…", "Choose a run…")
        );
        self.options.clear();
        for group in field(ledger, "groups")
            .dyn_into::<Array>()
            .unwrap_or_default()
            .iter()
        {
            for entry in field(&group, "entries")
                .dyn_into::<Array>()
                .unwrap_or_default()
                .iter()
            {
                if string(&entry, "stage") != "proof" {
                    continue;
                }
                let id = string(&entry, "id");
                let Some(run) = id.strip_prefix("proof:") else {
                    continue;
                };
                self.options.push((run.to_owned(), string(&entry, "href")));
                let _ = write!(
                    markup,
                    r#"<option value="{}">{} · {} · {}</option>"#,
                    escape(run),
                    escape(&string(&entry, "title")),
                    escape(&self.format("status", &field(&entry, "status"))?),
                    escape(&self.format("date", &field(&entry, "startedAt"))?),
                );
            }
        }
        let select = self
            .node("[data-brief-choice]")?
            .dyn_into::<HtmlSelectElement>()?;
        select.set_inner_html(&markup);
        select.set_value(&self.selected);
        self.hints(false)
    }

    fn hints(&self, loading: bool) -> Result<(), JsValue> {
        self.hide(".workspace-select", self.options.is_empty())?;
        self.hide(
            "[data-brief-prompt]",
            self.options.is_empty() || !self.selected.is_empty(),
        )?;
        self.hide(
            "[data-brief-empty]",
            loading || !self.options.is_empty() || !self.selected.is_empty(),
        )
    }

    fn choose(&mut self, run: String) -> Result<(), JsValue> {
        let url = Url::new(&self.window.location().href()?)?;
        let mut project = String::new();
        if let Some((_, href)) = self.options.iter().find(|(id, _)| id == &run)
            && href.starts_with("theorems.html")
        {
            project = Url::new_with_base(href, &url.href())?
                .search_params()
                .get("id")
                .unwrap_or_default();
        }
        self.selected = run;
        self.project = project;
        let params = url.search_params();
        params.set("run", &self.selected);
        if self.project.is_empty() {
            params.delete("project");
        } else {
            params.set("project", &self.project);
        }
        self.window
            .history()?
            .replace_state_with_url(&JsValue::NULL, "", Some(&url.href()))?;
        self.hints(self.primary.is_some())
    }
}

fn cancel(slot: &mut Option<AbortController>) {
    if let Some(controller) = slot.take() {
        controller.abort();
    }
}

fn request(state: &Rc<RefCell<Reader>>, kind: Read, discard_old: bool) -> Result<(), JsValue> {
    let (callback, url, signal) = {
        let mut view = state.borrow_mut();
        let url = match kind {
            Read::History => format!("/api/research/workspace/history/{}", enc(&view.history_id)),
            Read::Runs => "/api/research/workspace/usage".into(),
            Read::Brief => {
                let target = view.node("[data-record-content]")?;
                if discard_old {
                    view.clear_slot(&target)?;
                }
                if view.selected.is_empty() {
                    cancel(&mut view.secondary);
                    return view.secondary_outcome("");
                }
                let suffix = if view.project.is_empty() {
                    String::new()
                } else {
                    format!("?project={}", enc(&view.project))
                };
                format!(
                    "/api/research/workspace/brief/{}{suffix}",
                    enc(&view.selected)
                )
            }
        };
        if matches!(kind, Read::Brief) {
            view.hide("[data-brief-loading]", false)?;
            cancel(&mut view.secondary);
        } else {
            if matches!(kind, Read::History) {
                view.hide("[data-record-loading]", false)?;
            }
            cancel(&mut view.primary);
        }
        let controller = AbortController::new()?;
        let signal = controller.signal();
        if matches!(kind, Read::Brief) {
            view.secondary = Some(controller);
        } else {
            view.primary = Some(controller);
        }
        (view.helper("request")?, url, signal)
    };
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = async {
            let promise = callback.call2(&JsValue::UNDEFINED, &url.into(), &signal)?;
            JsFuture::from(Promise::resolve(&promise)).await
        }
        .await;
        if signal.aborted() {
            return;
        }
        let Some(state) = weak.upgrade() else {
            return;
        };
        let mut view = state.borrow_mut();
        let mut error = String::new();
        if let Err(cause) = &result {
            error = string(cause, "message");
            if error.is_empty() {
                error = view
                    .label("请求失败，请重试。", "Request failed. Please retry.")
                    .to_owned();
            }
        }
        let unavailable = result.as_ref().err().is_some_and(|error| {
            matches!(field(error, "status").as_f64(), Some(401.0 | 403.0 | 404.0))
        });
        let update = match kind {
            Read::Brief => {
                view.secondary = None;
                view.secondary_outcome(&error).and_then(|()| match result {
                    Ok(value) => view.mount(
                        "[data-record-mount=preview]",
                        "brief",
                        &field(&value, "item"),
                    ),
                    Err(_) if unavailable => {
                        view.mount("[data-record-mount=preview]", "clear", &JsValue::UNDEFINED)
                    }
                    Err(_) => Ok(()),
                })
            }
            Read::Runs => {
                view.primary = None;
                view.primary_outcome(&error).and_then(|()| match result {
                    Ok(ledger) => view.render_options(&ledger),
                    Err(_) if unavailable => {
                        view.options.clear();
                        view.hints(false)
                    }
                    Err(_) => view.hints(false),
                })
            }
            Read::History => {
                view.primary = None;
                view.primary_outcome(&error).and_then(|()| match result {
                    Ok(record) => view.render_history(&field(&record, "item")),
                    Err(_) if unavailable => {
                        let target = view.node("[data-record-content]")?;
                        view.clear_slot(&target)?;
                        target.set_text_content(None);
                        Ok(())
                    }
                    Err(_) => Ok(()),
                })
            }
        };
        report(update);
    });
    Ok(())
}

#[wasm_bindgen]
impl WorkspaceRecords {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        history_id: String,
        helpers: JsValue,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let history = !history_id.is_empty();
        root.set_inner_html(&shell(english, history));
        let state = Rc::new(RefCell::new(Reader {
            root: root.clone(),
            window,
            english,
            helpers,
            history_id,
            selected: params.get("run").unwrap_or_default(),
            project: params.get("project").unwrap_or_default(),
            options: Vec::new(),
            primary: None,
            secondary: None,
        }));
        let mut listeners = Vec::new();
        let initial = if history { Read::History } else { Read::Runs };
        listeners.push(Listener::new(root.clone().into(), "click", {
            let state = state.clone();
            move |event| {
                let Some(node) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                else {
                    return;
                };
                if node.has_attribute("data-record-retry") {
                    report(request(&state, initial, false));
                }
                if node.has_attribute("data-brief-retry") {
                    report(request(&state, Read::Brief, false));
                }
            }
        })?);
        if !history {
            listeners.push(Listener::new(root.into(), "change", {
                let state = state.clone();
                move |event| {
                    let Some(select) = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
                        .filter(|select| select.has_attribute("data-brief-choice"))
                    else {
                        return;
                    };
                    let changed = state.borrow_mut().choose(select.value());
                    report(changed.and_then(|_| request(&state, Read::Brief, true)));
                }
            })?);
            request(&state, Read::Brief, true)?;
        }
        request(&state, initial, false)?;
        Ok(Self {
            state,
            _listeners: listeners,
        })
    }
}

impl Drop for WorkspaceRecords {
    fn drop(&mut self) {
        let mut view = self.state.borrow_mut();
        cancel(&mut view.primary);
        cancel(&mut view.secondary);
        let _ = view.clear_slot(&view.root);
        view.root.set_text_content(None);
    }
}

fn shell(english: bool, history: bool) -> String {
    let t = |zh, en| text(english, zh, en);
    let title = if history {
        t("保存的历史证据", "Saved historical evidence")
    } else {
        t("研究简报", "Research briefs")
    };
    let note = if history {
        String::new()
    } else {
        format!(
            "<p>{}</p>",
            t(
                "把问题、历次尝试、证明路线和人工决定整理成一份可交付的记录。",
                "Bring the problem, attempts, proof route and human decisions into one deliverable."
            )
        )
    };
    let retry = t("重新读取", "Try again");
    let mut markup = format!(
        r#"<section class="research-panel"><div class="research-section-head"><div><h2>{title}</h2>{note}</div></div><p class="research-error" role="alert" data-record-error hidden></p><button class="button" type="button" data-record-retry hidden>{retry}</button><p role="status" data-record-loading hidden>{}</p>"#,
        t("正在读取这个版本…", "Loading this version…"),
    );
    if history {
        markup.push_str(r#"<div data-record-content></div></section>"#);
    } else {
        let _ = write!(
            markup,
            r#"<label class="workspace-select" hidden>{}<select data-brief-choice></select></label><p class="research-empty" data-brief-empty hidden>{}</p><p class="research-empty" data-brief-prompt hidden>{}</p><p class="research-error" role="alert" data-brief-error hidden></p><button type="button" class="button" data-brief-retry hidden>{retry}</button><p role="status" data-brief-loading hidden>{}</p></section><div data-record-content style="display: contents"><div data-record-mount="preview" style="display: contents"></div></div>"#,
            t("选择研究记录", "Choose a research run"),
            t(
                "你自己的或项目中的研究记录会显示在这里。",
                "Your own and your projects’ research records will appear here."
            ),
            t(
                "选择一次研究，即可预览和导出简报。",
                "Choose a run to preview and export its brief."
            ),
            t("正在整理研究记录…", "Preparing the brief…"),
        );
    }
    markup
}
