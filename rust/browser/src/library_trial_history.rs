use crate::{
    browser::Listener, browser_prose::Prose, markup_text::escape_html as escape,
    research_transport::ResearchTransport, workbench_messages::localize,
};
use js_sys::{Function, JSON, Reflect, encode_uri_component};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlSelectElement, RequestInit, Url, UrlSearchParams, Window,
};

#[derive(Default)]
struct Resource {
    request: RefCell<Option<AbortController>>,
    saved: RefCell<Option<Value>>,
}

impl Resource {
    fn reset(&self) {
        if let Some(request) = self.request.take() {
            request.abort();
        }
        self.saved.take();
    }
}

struct Panel {
    window: Window,
    root: Element,
    english: bool,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    stamp: Function,
    run: String,
    asset: String,
    filter: RefCell<String>,
    offset: Cell<u64>,
    selected: RefCell<String>,
    list: Resource,
    evidence: Resource,
}

#[derive(Clone, Copy)]
enum View {
    List,
    Evidence,
}

impl Panel {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn status(&self, status: &str) -> &str {
        match status {
            "prepared" => self.text("待检查", "Prepared"),
            "checking" => self.text("检查中", "Checking"),
            "passed" => self.text("局部检查通过", "Local check passed"),
            "failed" => self.text("检查未通过", "Check failed"),
            _ => self.text("全部试用", "All trials"),
        }
    }

    fn date(&self, value: &str) -> String {
        self.stamp
            .call1(&JsValue::UNDEFINED, &value.into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| value.to_owned())
    }

    fn element(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| format!("Missing trial history element: {selector}").into())
    }

    fn init(&self) -> Result<(), JsValue> {
        let options = ["", "prepared", "checking", "passed", "failed"]
            .into_iter()
            .map(|status| {
                format!(
                    r#"<option value="{status}">{}</option>"#,
                    self.status(status)
                )
            })
            .collect::<String>();
        self.root.set_inner_html(&format!(
            r#"<section class="research-panel"><div class="research-section-head"><div><h2>{}</h2></div></div>
            <p>{}</p><label>{}<select data-trial-history-filter>{options}</select></label>
            <div data-trial-list-notice></div><div data-trial-list></div>
            <section class="research-trial-review" data-trial-reader hidden><div data-trial-evidence-notice></div><div data-trial-evidence></div></section></section>"#,
            self.text("我的数学库试用", "My Library trials"),
            self.text("找回保存的候选、参数和检查回执。局部检查结果独立于原题验收。", "Find saved candidates, arguments and check receipts. Local checks are separate from acceptance of the original problem."),
            self.text("试用状态", "Trial status"),
        ));
        Ok(())
    }

    fn request_url(&self, view: View) -> Result<Option<String>, JsValue> {
        Ok(match view {
            View::List => {
                let query = UrlSearchParams::new()?;
                query.set("offset", &self.offset.get().to_string());
                for (name, value) in [
                    ("run", self.run.as_str()),
                    ("asset", self.asset.as_str()),
                    ("status", self.filter.borrow().as_str()),
                ] {
                    if !value.is_empty() {
                        query.set(name, value);
                    }
                }
                Some(format!(
                    "/api/research/library-trials?{}",
                    String::from(query.to_string())
                ))
            }
            View::Evidence => {
                let id = self.selected.borrow();
                (!id.is_empty()).then(|| {
                    format!(
                        "/api/research/library-trials/{}/history",
                        String::from(encode_uri_component(&id))
                    )
                })
            }
        })
    }

    fn resource(&self, view: View) -> (&Resource, &str) {
        match view {
            View::List => (&self.list, "[data-trial-list-notice]"),
            View::Evidence => (&self.evidence, "[data-trial-evidence-notice]"),
        }
    }

    fn refresh(self: &Rc<Self>, view: View) -> Result<(), JsValue> {
        let (resource, selector) = self.resource(view);
        if resource.request.borrow().is_some() {
            return Ok(());
        }
        let Some(url) = self.request_url(view)? else {
            return Ok(());
        };
        let notice = self.element(selector)?;
        if resource.saved.borrow().is_none()
            && notice.text_content().unwrap_or_default().is_empty()
            && matches!(view, View::List)
        {
            notice.set_inner_html(&format!(
                r#"<p role="status">{}</p>"#,
                self.text("正在读取试用记录…", "Loading trial history…")
            ));
        }
        let controller = AbortController::new()?;
        let signal = controller.signal();
        resource.request.replace(Some(controller));
        let transport = self.transport.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let result = transport.request(url, options.unchecked_into()).await;
            let Some(panel) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            let (resource, _) = panel.resource(view);
            resource.request.take();
            match result.and_then(|result| {
                let serialized = JSON::stringify(&result)?;
                serde_json::from_str::<Value>(&String::from(serialized))
                    .map_err(|cause| cause.to_string().into())
            }) {
                Ok(value) => {
                    notice.set_text_content(None);
                    if resource.saved.borrow().as_ref() == Some(&value) {
                        return;
                    }
                    let rendered = match view {
                        View::List => panel.render_list(&value),
                        View::Evidence => panel.render_record(&value["item"]),
                    };
                    if rendered.is_ok() {
                        resource.saved.replace(Some(value));
                    }
                }
                Err(error) => {
                    let field = |key: &str| {
                        Reflect::get(&error, &key.into())
                            .ok()
                            .and_then(|value| value.as_string())
                    };
                    if field("name").as_deref() == Some("AbortError") && panel.transport.is_bound()
                    {
                        let _ = panel.refresh(view);
                    } else if field("name").as_deref() != Some("ResearchSessionChangedError") {
                        let (action, label) = match view {
                            View::List => (
                                "list",
                                panel.text("重新读取试用记录", "Reload trial history"),
                            ),
                            View::Evidence => (
                                "evidence",
                                panel.text("重新读取固定证据", "Reload fixed evidence"),
                            ),
                        };
                        let message = field("message")
                            .or_else(|| error.as_string())
                            .unwrap_or_else(|| panel.text("请求失败", "Request failed").to_owned());
                        notice.set_inner_html(&format!(r#"<p class="research-error" role="alert">{}</p><button class="text-button" type="button" data-reload-trial="{action}">{label}</button>"#, escape(&message)));
                    }
                }
            }
        });
        Ok(())
    }

    fn select(self: &Rc<Self>, id: String) -> Result<(), JsValue> {
        if *self.selected.borrow() == id {
            return Ok(());
        }
        self.evidence.reset();
        let reader = self.element("[data-trial-reader]")?;
        reader.toggle_attribute_with_force("hidden", id.is_empty())?;
        if id.is_empty() {
            reader.remove_attribute("data-trial-history-reader")?;
        } else {
            reader.set_attribute("data-trial-history-reader", &id)?;
        }
        self.selected.replace(id);
        self.element("[data-trial-evidence]")?
            .set_text_content(None);
        self.element("[data-trial-evidence-notice]")?
            .set_text_content(None);
        self.refresh(View::Evidence)
    }

    fn navigate(self: &Rc<Self>, id: String) -> Result<(), JsValue> {
        let url = Url::new(&self.window.location().href()?)?;
        url.search_params().set("trial", &id);
        self.window
            .history()?
            .push_state_with_url(&JsValue::NULL, "", Some(&url.href()))?;
        self.select(id)
    }

    fn update_list(self: &Rc<Self>, offset: u64) -> Result<(), JsValue> {
        self.list.reset();
        self.offset.set(offset);
        self.element("[data-trial-list]")?.set_text_content(None);
        self.element("[data-trial-list-notice]")?
            .set_text_content(None);
        self.refresh(View::List)
    }

    fn render_list(&self, data: &Value) -> Result<(), JsValue> {
        let total = data["total"].as_u64().unwrap_or(0);
        let mut html = if self.english {
            format!("<p>{total} trials</p>")
        } else {
            format!("<p>共 {total} 次试用</p>")
        };
        let items = values(&data["items"]);
        if items.is_empty() {
            write!(
                html,
                r#"<p class="research-empty">{}</p>"#,
                self.text("没有符合条件的试用记录。", "No trials match these filters.")
            )
            .unwrap();
        }
        for (index, item) in items.iter().enumerate() {
            let id = string(&item["id"]);
            let history = if matches!(item["current"].as_bool(), Some(true)) {
                ""
            } else {
                self.text(" · 历史版本", " · Historical version")
            };
            write!(
                html, r#"<article class="research-event" data-trial-history-item="{id}">
                <h4><span data-trial-row-run="{index}"></span> · <span data-trial-row-task="{index}"></span></h4>
                <p><code>{decl}</code> · {release} · {date}</p><p>{status}{history}</p>
                <button class="button" type="button" data-open-trial-history data-trial-id="{id}">{open}</button></article>"#,
                id = escape(id),
                decl = escape(string(&item["declaration"])),
                release = escape(string(&item["release"]["version"])),
                date = escape(&self.date(string(&item["createdAt"]))),
                status = self.status(string(&item["status"])),
                open = self.text("查看固定候选与回执", "Read fixed candidate and receipt"),
            ).unwrap();
        }
        html.push_str(r#"<div class="research-actions">"#);
        for (offset, label) in [
            (
                (self.offset.get() > 0).then(|| self.offset.get().saturating_sub(30)),
                self.text("上一页", "Previous"),
            ),
            (data["nextOffset"].as_u64(), self.text("下一页", "Next")),
        ] {
            if let Some(offset) = offset {
                write!(html, r#"<button class="text-button" type="button" data-trial-offset="{offset}">{label}</button>"#).unwrap();
            }
        }
        html.push_str("</div>");
        self.element("[data-trial-list]")?.set_inner_html(&html);
        for (index, item) in items.iter().enumerate() {
            self.prose.render_route(
                &self.element(&format!("[data-trial-row-run='{index}']"))?,
                string(&item["runTitle"]),
                false,
            )?;
            self.prose.render_route(
                &self.element(&format!("[data-trial-row-task='{index}']"))?,
                string(&item["taskTitle"]),
                false,
            )?;
        }
        Ok(())
    }

    fn render_record(&self, saved: &Value) -> Result<(), JsValue> {
        let trial = &saved["trial"];
        let target = &trial["target"];
        let reference = &target["ref"];
        let release = &trial["release"];
        let current = saved["current"] == true;
        let mut html = format!(
            r#"<h3>{}</h3><p><span data-trial-task-title></span> · {}</p>"#,
            self.text("这次试用的固定记录", "Fixed record of this trial"),
            self.status(string(&trial["status"])),
        );
        if !current {
            write!(html, r#"<p class="research-status" data-trial-historical>{}</p>"#, self.text(
                "目标或成果已有变化。以下保留当时的候选与回执；继续检查或用于新尝试前，需要重新选择当前目标。",
                "The goal or release has changed. This is the candidate and receipt saved at the time. Select the current goal before checking again or preparing a new attempt.",
            )).unwrap();
        }
        let release_name = format!(
            "{}@{}",
            string(&release["assetId"]),
            string(&release["version"])
        );
        html.push_str(r#"<dl class="research-facts">"#);
        for (title, value) in [
            (
                self.text("任务版本", "Task version"),
                string(&reference["taskVersion"]),
            ),
            (
                self.text("源码提交", "Source commit"),
                string(&reference["commit"]),
            ),
            (self.text("成果版本", "Release"), &release_name),
        ] {
            write!(
                html,
                "<div><dt>{title}</dt><dd><code>{}</code></dd></div>",
                escape(value)
            )
            .unwrap();
        }
        html.push_str("</dl>");
        for name in ["argumentNotes", "missingPremises"] {
            if !string(&trial[name]).is_empty() {
                write!(html, r#"<div data-trial-prose="{name}"></div>"#).unwrap();
            }
        }
        write!(
            html, r#"<details open data-trial-frozen-source><summary>{}</summary><pre class="research-block-code"><code>{}</code></pre></details>"#,
            self.text("当时保存的完整候选", "Complete candidate saved at the time"), escape(string(&trial["source"])),
        ).unwrap();
        let check = &trial["check"];
        if let Some(receipt) = check.get("receipt") {
            let id = string(&check["receiptId"])
                .chars()
                .take(12)
                .collect::<String>();
            let serialized = serde_json::to_string_pretty(receipt).unwrap_or_default();
            write!(
                html,
                r#"<details open data-trial-frozen-receipt><summary>{} · {}</summary><p>{} · {}</p>
                <pre class="research-block-code"><code>{}</code></pre></details>"#,
                self.text("固定检查回执", "Fixed check receipt"),
                escape(&id),
                escape(&self.date(string(&receipt["checkedAt"]))),
                self.text("仅检查这个候选目标", "Checks this candidate goal only"),
                escape(&serialized),
            )
            .unwrap();
        }
        write!(
            html,
            "<details><summary>{}</summary>",
            self.text(
                "当时使用的固定库与依赖",
                "Fixed library and dependencies used at the time"
            )
        )
        .unwrap();
        for file in values(&saved["libraryPack"]["modules"])
            .iter()
            .chain(values(&saved["dependencySources"]))
        {
            write!(html, r#"<details><summary>{}</summary><pre class="research-block-code"><code>{}</code></pre></details>"#, escape(string(&file["file"])), escape(string(&file["source"]))).unwrap();
        }
        let query = UrlSearchParams::new()?;
        query.set("entry", string(&release["assetId"]));
        query.set("version", string(&release["version"]));
        let (action, label) = if current {
            query.set("trial", string(&trial["id"]));
            (
                "data-resume-trial",
                self.text("回到试用编辑器", "Return to the trial editor"),
            )
        } else {
            query.set("run", string(&reference["runId"]));
            query.set("task", string(&reference["taskId"]));
            if let Some(project) = reference["projectId"].as_str() {
                query.set("project", project);
            }
            (
                "data-reprepare-trial",
                self.text(
                    "为当前目标准备新的试用",
                    "Prepare a new trial for the current goal",
                ),
            )
        };
        write!(html, r#"</details><div class="research-actions"><a class="button" {action} href="library.html?{}">{label}</a></div>
        <div class="research-personal-trial-attempt" data-personal-trial-attempt>"#, escape(&String::from(query.to_string()))).unwrap();
        if let Some(reason) = saved["personalAttemptReason"]
            .as_str()
            .filter(|reason| !reason.is_empty())
        {
            write!(
                html,
                r#"<p class="research-status">{}</p>"#,
                escape(&localize(self.english, reason))
            )
            .unwrap();
        }
        if saved["personalAttempt"] == true {
            let query = UrlSearchParams::new()?;
            query.set("libraryTrial", string(&trial["id"]));
            query.set("trialDigest", string(&trial["digest"]));
            write!(html, r#"<p>{}</p><a class="button" data-prepare-personal-trial href="./?{}">{}</a>"#,
                self.text("把这份候选和固定库带入你的新研究草稿，核对配置后再开始。", "Bring this candidate and fixed library into your new research draft. Review the configuration before starting."),
                escape(&String::from(query.to_string())),
                self.text("准备个人新尝试", "Prepare a personal attempt"),
            ).unwrap();
        }
        html.push_str("</div>");
        self.element("[data-trial-evidence]")?.set_inner_html(&html);
        self.prose.render_route(
            &self.element("[data-trial-task-title]")?,
            string(&target["taskTitle"]),
            false,
        )?;
        for name in ["argumentNotes", "missingPremises"] {
            let value = string(&trial[name]);
            if !value.is_empty() {
                self.prose.render_route(
                    &self.element(&format!("[data-trial-prose='{name}']"))?,
                    value,
                    true,
                )?;
            }
        }
        Ok(())
    }
}

fn values(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

#[wasm_bindgen]
pub struct LibraryTrialHistoryPanel {
    panel: Rc<Panel>,
    _listeners: Vec<Listener>,
    timer: i32,
    _poll: Closure<dyn Fn()>,
}

#[wasm_bindgen]
impl LibraryTrialHistoryPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        run: Option<String>,
        asset: Option<String>,
        stamp: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing document")?;
        let search = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let panel = Rc::new(Panel {
            prose: Prose::workbench(window.clone(), document.clone())?,
            window,
            root,
            english,
            transport: transport.clone(),
            stamp,
            run: run.or_else(|| search.get("run")).unwrap_or_default(),
            asset: asset.or_else(|| search.get("asset")).unwrap_or_default(),
            filter: RefCell::default(),
            offset: Cell::default(),
            selected: RefCell::default(),
            list: Resource::default(),
            evidence: Resource::default(),
        });
        panel.init()?;
        let view = panel.clone();
        let click = Listener::new(panel.root.clone().into(), "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|el| el.closest("button").ok().flatten())
            else {
                return;
            };
            if let Some(id) = button.get_attribute("data-trial-id") {
                let _ = view.navigate(id);
            } else if let Some(offset) = button
                .get_attribute("data-trial-offset")
                .and_then(|offset| offset.parse::<u64>().ok())
            {
                let _ = view.update_list(offset);
            } else if let Some(action) = button.get_attribute("data-reload-trial") {
                let _ = view.refresh(if action == "list" {
                    View::List
                } else {
                    View::Evidence
                });
            }
        })?;
        let view = panel.clone();
        let filter = Listener::new(
            panel.element("[data-trial-history-filter]")?.into(),
            "change",
            move |event| {
                if let Some(select) = event
                    .target()
                    .and_then(|el| el.dyn_into::<HtmlSelectElement>().ok())
                {
                    view.filter.replace(select.value());
                    let _ = view.update_list(0);
                }
            },
        )?;
        let view = panel.clone();
        let pop = Listener::new(panel.window.clone().into(), "popstate", move |_| {
            if let Ok(url) = view.window.location().search()
                && let Ok(query) = UrlSearchParams::new_with_str(&url)
            {
                let _ = view.select(query.get("trial").unwrap_or_default());
            }
        })?;
        let view = panel.clone();
        let poll = Closure::<dyn Fn()>::new(move || {
            if !document.hidden() {
                let _ = view.refresh(View::List);
                let _ = view.refresh(View::Evidence);
            }
        });
        let timer = panel
            .window
            .set_interval_with_callback_and_timeout_and_arguments_0(
                poll.as_ref().unchecked_ref(),
                10_000,
            )?;
        let handle = Self {
            panel,
            _listeners: vec![click, filter, pop],
            timer,
            _poll: poll,
        };
        handle
            .panel
            .select(search.get("trial").unwrap_or_default())?;
        handle.panel.refresh(View::List)?;
        Ok(handle)
    }
}

impl Drop for LibraryTrialHistoryPanel {
    fn drop(&mut self) {
        self.panel.window.clear_interval_with_handle(self.timer);
        self.panel.list.reset();
        self.panel.evidence.reset();
    }
}
