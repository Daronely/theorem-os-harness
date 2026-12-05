use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::escape_html as escape,
    research_inbox::stamp,
    research_journey_model::research_journey_status,
    research_journey_source::ResearchJourneySourceReader,
    research_mutation::ResearchMutation,
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Date, JSON, Object, Reflect, encode_uri_component};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, AbortSignal, Element, Event, FocusOptions, HtmlButtonElement, HtmlElement,
    MouseEvent, RequestInit, UrlSearchParams, Window,
};

const POLL_MS: i32 = 15_000;
const VISIBLE_CHANGES: usize = 6;

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct RecordKey {
    id: String,
    snapshot_digest: String,
}

#[derive(Deserialize, PartialEq)]
struct RecordLink {
    #[serde(flatten)]
    key: RecordKey,
    href: String,
}

#[derive(Deserialize, PartialEq)]
struct Change {
    kind: String,
    change: String,
    title: String,
    before: Option<RecordLink>,
    after: Option<RecordLink>,
}

#[derive(Deserialize, PartialEq)]
struct Counts {
    task: u64,
    check: u64,
    human: u64,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Summary {
    revision: u64,
    read_at: String,
    snapshot_digest: String,
    baseline_created: bool,
    changes: Vec<Change>,
    counts: Counts,
}

#[derive(Deserialize)]
struct SavedRecord {
    title: String,
    version: String,
    sections: Vec<RecordSection>,
    source: Option<Value>,
}

#[derive(Deserialize)]
struct RecordSection {
    title: String,
    text: String,
}

struct Panel {
    root: Element,
    window: Window,
    english: bool,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    run: String,
    project: Option<String>,
    summary: RefCell<Option<Summary>>,
    summary_read: RefCell<Option<AbortController>>,
    record_read: RefCell<Option<AbortController>>,
    next_poll: Cell<f64>,
    timer: Cell<Option<i32>>,
    poll_callback: Closure<dyn Fn()>,
    lifetime: AbortController,
    all: Cell<bool>,
    selected: RefCell<Option<RecordKey>>,
    return_focus: RefCell<Option<HtmlElement>>,
    record_source: RefCell<Option<Value>>,
    source_view: RefCell<Option<ResearchJourneySourceReader>>,
    source_close: Closure<dyn Fn()>,
    mutation: RefCell<ResearchMutation>,
    writing: Cell<bool>,
}

impl Panel {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn element(&self, selector: &str) -> Result<Element, JsValue> {
        element(&self.root, selector)
    }

    fn init(&self) {
        self.root.set_inner_html(&format!(
            r#"<div class="research-section-head"><div><h2>{}</h2></div></div>
            <div data-research-changes>
              <p class="research-error" role="alert" data-changes-read-error hidden></p>
              <button class="button" type="button" data-changes-action="refresh" data-changes-retry hidden>{}</button>
              <p role="status" data-changes-loading>{}</p>
              <div data-changes-summary></div>
              <p class="research-error" role="alert" data-changes-write-error hidden></p>
              <p class="research-status" role="status" data-changes-saved hidden>{}</p>
              <button class="button" type="button" data-changes-action="refresh" data-changes-write-refresh hidden>{}</button>
              <section class="journey-reading-record" data-research-change-record hidden>
                <header><h3 tabindex="-1">{}</h3>
                  <button class="button" type="button" data-changes-action="close-record">{}</button>
                </header>
                <p class="research-error" role="alert" data-record-error hidden></p>
                <button class="button" type="button" data-changes-action="retry-record" data-record-retry hidden>{}</button>
                <p role="status" data-record-loading hidden>{}</p>
                <div data-change-record-body></div>
                <div data-change-source></div>
              </section>
            </div>"#,
            self.text("离开后发生了什么", "Changes since you last read"),
            self.text("重新读取", "Try again"),
            self.text("正在对照已阅记录…", "Comparing with your read position…"),
            self.text("已标记本次看到的变化。", "Marked the changes you saw as read."),
            self.text("读取最新已阅位置", "Load latest read position"),
            self.text("变化对应的保存记录", "Saved record for this change"),
            self.text("关闭记录", "Close record"),
            self.text("重新读取", "Try again"),
            self.text("正在读取对应版本…", "Loading the corresponding version…"),
        ));
    }

    fn url(&self, section: &str, pairs: &[(&str, &str)]) -> Result<String, JsValue> {
        let run = String::from(encode_uri_component(&self.run));
        let path = format!("/api/research/workspace/problem/{run}/{section}");
        let query = UrlSearchParams::new()?;
        if let Some(project) = &self.project {
            query.set("project", project);
        }
        for &(key, value) in pairs {
            query.set(key, value);
        }
        let query = String::from(query.to_string());
        Ok(if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        })
    }

    fn set_error(&self, selector: &str, error: Option<&JsValue>) -> Result<(), JsValue> {
        let notice = self.element(selector)?;
        let message = error.map(|error| {
            if field(error, "name") == "AbortError" {
                return self
                    .text(
                        "登录状态已更新，请重试。当前输入已保留。",
                        "Your sign-in was renewed. Please retry. Your input is preserved.",
                    )
                    .to_owned();
            }
            field(error, "message").as_string().unwrap_or_else(|| {
                self.text("请求失败，请重试。", "Request failed. Please try again.")
                    .into()
            })
        });
        notice.set_text_content(message.as_deref());
        notice.toggle_attribute_with_force("hidden", error.is_none())?;
        Ok(())
    }

    fn hide(&self, selector: &str, hidden: bool) -> Result<(), JsValue> {
        self.element(selector)?
            .toggle_attribute_with_force("hidden", hidden)?;
        Ok(())
    }

    fn refresh(self: &Rc<Self>) -> Result<(), JsValue> {
        let url = self.url("changes", &[])?;
        self.clear_poll();
        let signal = replace_read(&self.summary_read)?;
        let view = Rc::downgrade(self);
        let transport = self.transport.clone();
        spawn_local(async move {
            let result = read_item::<Summary>(&transport, url, &signal).await;
            let Some(view) = view.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.summary_read.take();
            let now = Date::now();
            let retry_at = result
                .as_ref()
                .err()
                .and_then(|error| field(error, "retryAt").as_f64())
                .unwrap_or(0.0);
            view.next_poll.set((now + f64::from(POLL_MS)).max(retry_at));
            report(view.show_summary(result));
            report(view.schedule_poll());
        });
        Ok(())
    }

    fn show_summary(&self, result: Result<Summary, JsValue>) -> Result<(), JsValue> {
        self.hide("[data-changes-loading]", true)?;
        self.set_error("[data-changes-read-error]", result.as_ref().err())?;
        self.hide("[data-changes-retry]", result.is_ok())?;
        match result {
            Ok(summary) => {
                if self.summary.borrow().as_ref() != Some(&summary) {
                    self.summary.replace(Some(summary));
                    self.render_summary()?;
                }
            }
            Err(error) if matches!(error_status(&error), Some(401 | 403 | 404)) => {
                self.summary.take();
                self.render_summary()?;
            }
            Err(_) => {}
        }
        Ok(())
    }

    fn render_summary(&self) -> Result<(), JsValue> {
        let root = self.element("[data-changes-summary]")?;
        let summary = self.summary.borrow();
        let Some(summary) = summary.as_ref() else {
            root.set_text_content(None);
            return Ok(());
        };
        if summary.changes.is_empty() {
            root.set_inner_html(&format!(
                r#"<p class="research-empty">{}</p>"#,
                if summary.baseline_created {
                    self.text(
                        "已从本次访问建立已阅基准，后续的任务、检查和人工操作变化会显示在这里。",
                        "Your read baseline starts with this visit. Later task, check and human action changes will appear here.",
                    )
                } else {
                    self.text(
                        "自上次已阅以来，没有新的任务、检查或人工操作变化。",
                        "No task, check or human action has changed since your last read position.",
                    )
                }
            ));
            return Ok(());
        }
        let Counts { task, check, human } = summary.counts;
        let mut html = format!(
            r#"<p class="journey-change-count" role="status">{task} {} · {check} {} · {human} {}</p>
            <p>{}: {}</p><div class="journey-changes-list">"#,
            self.text("项任务变化", "task changes"),
            self.text("项检查变化", "check changes"),
            self.text("项人工操作变化", "human action changes"),
            self.text("对照已阅位置", "Compared with your read position"),
            escape(&stamp(self.english, &summary.read_at)),
        );
        let all = self.all.get();
        let visible = if all {
            summary.changes.len()
        } else {
            VISIBLE_CHANGES
        };
        for (index, change) in summary.changes.iter().take(visible).enumerate() {
            let label = match change.change.as_str() {
                "added" => self.text("新增", "Added"),
                "removed" => self.text("移出当前路线", "Removed from current route"),
                _ => self.text("已更新", "Updated"),
            };
            write!(
                html,
                r#"<article data-research-change="{}" data-change="{}"><div><span>{label}</span>
                <h3 data-change-title="{index}"></h3></div><div class="research-actions">"#,
                escape(&change.kind),
                escape(&change.change),
            )
            .unwrap();
            for (side, record, label) in [
                (
                    "before",
                    &change.before,
                    self.text("查看原记录", "Read previous record"),
                ),
                (
                    "after",
                    &change.after,
                    self.text("查看这次变化", "Read changed record"),
                ),
            ] {
                if let Some(record) = record {
                    write!(
                        html,
                        r#"<a class="text-button" data-research-change-link data-change-index="{index}" data-change-side="{side}" href="{}">{label} →</a>"#,
                        escape(&record.href),
                    ).unwrap();
                }
            }
            html.push_str("</div></article>");
        }
        html.push_str("</div>");
        if summary.changes.len() > VISIBLE_CHANGES {
            let count = summary.changes.len();
            let label = if all {
                self.text("收起", "Show fewer").to_owned()
            } else if self.english {
                format!("Read all {count} changes")
            } else {
                format!("查看全部 {count} 项变化")
            };
            write!(html, r#"<button class="text-button" type="button" aria-expanded="{all}" data-changes-action="toggle">{label}</button>"#).unwrap();
        }
        write!(html, r#"<div class="research-actions">
            <button class="button" data-research-mark-read data-changes-action="mark" type="button"></button>
            <button class="text-button" data-changes-action="refresh" type="button">{}</button></div>"#,
            self.text("刷新摘要", "Refresh changes"),
        ).unwrap();
        root.set_inner_html(&html);
        for (index, change) in summary.changes.iter().take(visible).enumerate() {
            self.prose.render_route(
                &element(&root, &format!("[data-change-title='{index}']"))?,
                &change.title,
                false,
            )?;
        }
        self.render_mark_button()
    }

    fn render_mark_button(&self) -> Result<(), JsValue> {
        if let Some(button) = self.root.query_selector("[data-research-mark-read]")? {
            let button: HtmlButtonElement = button.dyn_into()?;
            let busy = self.writing.get();
            button.set_disabled(busy);
            button.set_text_content(Some(if busy {
                self.text("正在保存…", "Saving…")
            } else {
                self.text("将本次变化标记已阅", "Mark these changes as read")
            }));
        }
        Ok(())
    }

    fn mark_read(self: &Rc<Self>) -> Result<(), JsValue> {
        let Some(input) = self.summary.borrow().as_ref().map(|viewed| {
            json!({
                "expectedRevision": viewed.revision,
                "snapshotDigest": viewed.snapshot_digest,
            })
        }) else {
            return Ok(());
        };
        let payload: Object = JSON::parse(&input.to_string())?.dyn_into()?;
        let url = self.url("changes/read", &[])?;
        let Some(packet) = self
            .mutation
            .borrow_mut()
            .begin("POST".into(), url, &payload)?
        else {
            return Ok(());
        };
        self.writing.set(true);
        self.render_mark_button()?;
        self.set_error("[data-changes-write-error]", None)?;
        self.hide("[data-changes-write-refresh]", true)?;
        self.hide("[data-changes-saved]", true)?;

        let view = Rc::downgrade(self);
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&packet.method);
            options.set_body_opt_str(Some(&packet.body));
            options.set_signal(Some(&signal));
            let result = transport
                .request(packet.url, options.unchecked_into())
                .await;
            let Some(view) = view.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.mutation
                .borrow_mut()
                .finish(result.is_ok(), result.as_ref().err().and_then(error_status));
            view.writing.set(false);
            report(view.finish_mark(result));
        });
        Ok(())
    }

    fn finish_mark(self: &Rc<Self>, result: Result<JsValue, JsValue>) -> Result<(), JsValue> {
        self.render_mark_button()?;
        if let Err(cause) = result {
            return self.write_error(&cause);
        }
        self.hide("[data-changes-saved]", false)?;
        self.refresh()
    }

    fn write_error(&self, cause: &JsValue) -> Result<(), JsValue> {
        self.set_error("[data-changes-write-error]", Some(cause))?;
        self.hide("[data-changes-write-refresh]", false)
    }

    fn choose_record(self: &Rc<Self>, key: RecordKey) -> Result<(), JsValue> {
        if self.selected.borrow().as_ref() == Some(&key) {
            return Ok(());
        }
        if self.selected.borrow().is_none() {
            self.return_focus.replace(
                self.root
                    .owner_document()
                    .and_then(|document| document.active_element())
                    .and_then(|element| element.dyn_into::<HtmlElement>().ok()),
            );
        }
        self.selected.replace(Some(key));
        self.close_source()?;
        self.record_source.take();
        self.element("[data-change-record-body]")?
            .set_text_content(None);
        self.set_error("[data-record-error]", None)?;
        self.hide("[data-record-retry]", true)?;
        self.hide("[data-research-change-record]", false)?;
        self.element("[data-research-change-record] h3")?
            .dyn_into::<HtmlElement>()?
            .focus()?;
        self.refresh_record()
    }

    fn refresh_record(self: &Rc<Self>) -> Result<(), JsValue> {
        let Some(key) = self.selected.borrow().clone() else {
            return Ok(());
        };
        let url = self.url(
            "journey/record",
            &[("snapshot", &key.snapshot_digest), ("record", &key.id)],
        )?;
        let signal = replace_read(&self.record_read)?;
        if !self.element("[data-change-record-body]")?.has_child_nodes() {
            self.hide("[data-record-loading]", false)?;
        }
        let view = Rc::downgrade(self);
        let transport = self.transport.clone();
        spawn_local(async move {
            let result = read_item::<SavedRecord>(&transport, url, &signal).await;
            let Some(view) = view.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.record_read.take();
            report(view.show_record(result));
        });
        Ok(())
    }

    fn show_record(&self, result: Result<SavedRecord, JsValue>) -> Result<(), JsValue> {
        self.hide("[data-record-loading]", true)?;
        self.set_error("[data-record-error]", result.as_ref().err())?;
        self.hide("[data-record-retry]", result.is_ok())?;
        let record = match result {
            Ok(record) => record,
            Err(error) => {
                if matches!(error_status(&error), Some(401 | 403 | 404)) {
                    self.close_source()?;
                    self.record_source.take();
                    self.element("[data-change-record-body]")?
                        .set_text_content(None);
                }
                return Ok(());
            }
        };
        let root = self.element("[data-change-record-body]")?;
        let mut html = format!(
            "<h4></h4><p>{}: <code>{}</code></p>",
            self.text("版本", "Version"),
            escape(&record.version),
        );
        let mut prose = Vec::new();
        for section in record
            .sections
            .into_iter()
            .filter(|section| !section.text.is_empty())
        {
            let label = escape(self.section_label(&section.title));
            match section.title.as_str() {
                "Recorded result" | "Recorded action" => {
                    write!(html, r#"<details><summary>{label}</summary><pre tabindex="0"><code>{}</code></pre></details>"#, escape(&section.text)).unwrap();
                }
                title => {
                    let text = if matches!(title, "Status" | "Delivery" | "Decision" | "Execution")
                    {
                        section
                            .text
                            .split(" · ")
                            .map(|status| research_journey_status(status, self.english))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else {
                        section.text
                    };
                    let index = prose.len();
                    prose.push(text);
                    write!(html, r#"<section><h5>{label}</h5><div data-record-prose="{index}"></div></section>"#).unwrap();
                }
            }
        }
        if record.source.is_some() {
            write!(html, r#"<button class="button" type="button" data-changes-action="open-source">{} →</button>"#, self.text("打开对应源码版本", "Open corresponding source version")).unwrap();
        }
        root.set_inner_html(&html);
        self.prose
            .render_route(&element(&root, "h4")?, &record.title, false)?;
        for (index, text) in prose.iter().enumerate() {
            self.prose.render_route(
                &element(&root, &format!("[data-record-prose='{index}']"))?,
                text,
                true,
            )?;
        }
        self.record_source.replace(record.source);
        Ok(())
    }

    fn section_label<'a>(&self, label: &'a str) -> &'a str {
        match label {
            "Status" => self.text("记录状态", "Recorded status"),
            "Statement" => self.text("陈述", "Statement"),
            "Premises" => self.text("前提", "Premises"),
            "Derivation" => self.text("推导", "Derivation"),
            "Dependencies" => self.text("依赖步骤", "Dependencies"),
            "Finding" => self.text("结论", "Finding"),
            "Feedback" => self.text("反馈", "Feedback"),
            "Check receipt" => self.text("检查回执", "Check receipt"),
            "Recorded result" => self.text("检查结果", "Recorded result"),
            "Human action" => self.text("人工操作", "Human action"),
            "Delivery" => self.text("投递", "Delivery"),
            "Decision" => self.text("采纳决定", "Decision"),
            "Reason" => self.text("理由", "Reason"),
            "Execution" => self.text("执行", "Execution"),
            "Evidence" => self.text("引用证据", "Evidence"),
            "Recorded action" => self.text("完整操作记录", "Full action record"),
            _ => label,
        }
    }

    fn close_record(&self) -> Result<(), JsValue> {
        self.selected.take();
        abort_read(&self.record_read);
        self.close_source()?;
        self.record_source.take();
        self.element("[data-change-record-body]")?
            .set_text_content(None);
        self.set_error("[data-record-error]", None)?;
        self.hide("[data-record-retry]", true)?;
        self.hide("[data-record-loading]", true)?;
        self.hide("[data-research-change-record]", true)?;
        if let Some(focus) = self.return_focus.take().filter(|node| node.is_connected()) {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            focus.focus_with_options(&options)?;
        }
        Ok(())
    }

    fn open_source(&self) -> Result<(), JsValue> {
        if self.source_view.borrow().is_some() {
            return Ok(());
        }
        if let Some(reference) = self.record_source.borrow().as_ref() {
            let root = self.element("[data-change-source]")?;
            let host = self
                .window
                .document()
                .ok_or("Missing document")?
                .create_element("section")?;
            root.append_child(&host)?;
            let source = ResearchJourneySourceReader::new(
                host,
                self.english,
                &self.transport,
                &json!({ "reference": reference }).to_string(),
                self.source_close
                    .as_ref()
                    .unchecked_ref::<js_sys::Function>()
                    .clone(),
            )?;
            self.source_view.replace(Some(source));
        }
        Ok(())
    }

    fn close_source(&self) -> Result<(), JsValue> {
        self.source_view.take();
        self.element("[data-change-source]")?.set_text_content(None);
        Ok(())
    }

    fn click(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(target) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return Ok(());
        };
        if let Some(link) = target.closest("[data-research-change-link]")?
            && let Some(mouse) = event.dyn_ref::<MouseEvent>()
            && !(mouse.button() != 0
                || mouse.ctrl_key()
                || mouse.meta_key()
                || mouse.shift_key()
                || mouse.alt_key())
        {
            event.prevent_default();
            let key = link
                .get_attribute("data-change-index")
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| {
                    let summary = self.summary.borrow();
                    let change = summary.as_ref()?.changes.get(index)?;
                    let record =
                        if link.get_attribute("data-change-side").as_deref() == Some("before") {
                            change.before.as_ref()?
                        } else {
                            change.after.as_ref()?
                        };
                    Some(record.key.clone())
                });
            if let Some(key) = key {
                self.choose_record(key)?;
            }
            return Ok(());
        }
        let Some(button) = target.closest("[data-changes-action]")? else {
            return Ok(());
        };
        match button.get_attribute("data-changes-action").as_deref() {
            Some("refresh") => self.refresh()?,
            Some("mark") => {
                if let Err(cause) = self.mark_read() {
                    self.write_error(&cause)?;
                }
            }
            Some("toggle") => {
                self.all.set(!self.all.get());
                self.render_summary()?;
                self.element("[data-changes-action='toggle']")?
                    .dyn_into::<HtmlElement>()?
                    .focus()?;
            }
            Some("retry-record") => self.refresh_record()?,
            Some("close-record") => self.close_record()?,
            Some("open-source") => self.open_source()?,
            _ => {}
        }
        Ok(())
    }

    fn clear_poll(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule_poll(&self) -> Result<(), JsValue> {
        if self.summary_read.borrow().is_some()
            || !self
                .window
                .document()
                .is_some_and(|document| !document.hidden())
        {
            return Ok(());
        }
        self.clear_poll();
        self.timer.set(Some(
            self.window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    self.poll_callback.as_ref().unchecked_ref(),
                    (self.next_poll.get() - Date::now()).max(0.0).ceil() as i32,
                )?,
        ));
        Ok(())
    }
}

fn replace_read(read: &RefCell<Option<AbortController>>) -> Result<AbortSignal, JsValue> {
    let controller = AbortController::new()?;
    let signal = controller.signal();
    abort_read(read);
    read.replace(Some(controller));
    Ok(signal)
}

fn abort_read(read: &RefCell<Option<AbortController>>) {
    if let Some(controller) = read.take() {
        controller.abort();
    }
}

fn error_status(error: &JsValue) -> Option<u16> {
    field(error, "status").as_f64().map(|status| status as u16)
}

pub(crate) async fn read_item<T: serde::de::DeserializeOwned>(
    transport: &ResearchTransport,
    url: String,
    signal: &AbortSignal,
) -> Result<T, JsValue> {
    let options = RequestInit::new();
    options.set_signal(Some(signal));
    let value = loop {
        match transport
            .request(url.clone(), options.clone().unchecked_into())
            .await
        {
            Err(error)
                if !signal.aborted()
                    && transport.is_bound()
                    && matches!(
                        field(&error, "name").as_string().as_deref(),
                        Some("AbortError" | "ResearchSessionChangedError")
                    ) =>
            {
                continue;
            }
            result => break result?,
        }
    };
    let item = Reflect::get(&value, &"item".into())?;
    serde_json::from_str(&String::from(JSON::stringify(&item)?))
        .map_err(|error| js_sys::Error::new(&error.to_string()).into())
}

fn report(result: Result<(), JsValue>) {
    if let Err(cause) = result {
        web_sys::console::error_1(&cause);
    }
}

#[wasm_bindgen]
pub struct ResearchChangesPanel {
    panel: Rc<Panel>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchChangesPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        run: String,
        project: Option<String>,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing document")?;
        let params = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let prose = Prose::workbench(window.clone(), document.clone())?;
        let lifetime = AbortController::new()?;
        let panel = Rc::new_cyclic(|panel: &std::rc::Weak<Panel>| {
            let source_view = panel.clone();
            let poll_view = panel.clone();
            Panel {
                root,
                window,
                english,
                transport: transport.clone(),
                prose,
                run,
                project,
                summary: RefCell::default(),
                summary_read: RefCell::default(),
                record_read: RefCell::default(),
                next_poll: Cell::default(),
                timer: Cell::default(),
                poll_callback: Closure::new(move || {
                    if let Some(view) = poll_view.upgrade() {
                        view.timer.take();
                        if view
                            .window
                            .document()
                            .is_some_and(|document| !document.hidden())
                        {
                            report(view.refresh());
                        }
                    }
                }),
                lifetime,
                all: Cell::default(),
                selected: RefCell::default(),
                return_focus: RefCell::default(),
                record_source: RefCell::default(),
                source_view: RefCell::default(),
                source_close: Closure::new(move || {
                    if let Some(view) = source_view.upgrade() {
                        report(view.close_source());
                    }
                }),
                mutation: RefCell::default(),
                writing: Cell::default(),
            }
        });
        panel.init();
        let view = panel.clone();
        let click = Listener::new(panel.root.clone().into(), "click", move |event| {
            report(view.click(event))
        })?;
        let view = panel.clone();
        let visible = Listener::new(document.into(), "visibilitychange", move |_| {
            report(view.schedule_poll())
        })?;
        let mounted = Self {
            panel,
            _listeners: [click, visible],
        };
        mounted.panel.refresh()?;
        if let (Some(snapshot_digest), Some(id)) =
            (params.get("snapshot"), params.get("changeRecord"))
            && !snapshot_digest.is_empty()
            && !id.is_empty()
        {
            mounted.panel.choose_record(RecordKey {
                id,
                snapshot_digest,
            })?;
        }
        Ok(mounted)
    }
}

impl Drop for ResearchChangesPanel {
    fn drop(&mut self) {
        self.panel.clear_poll();
        self.panel.lifetime.abort();
        abort_read(&self.panel.summary_read);
        report(self.panel.close_record());
        self.panel.root.set_text_content(None);
    }
}
