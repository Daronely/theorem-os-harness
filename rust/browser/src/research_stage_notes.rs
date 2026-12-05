use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::escape_html as escape,
    research_inbox::stamp,
    research_mutation::ResearchMutation,
    research_page::{element, field},
    research_problem_routes as route,
    research_transport::ResearchTransport,
    solution_route_ui::SolutionRouteView,
};
use js_sys::{Function, JSON, Object, encode_uri_component};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlElement, HtmlInputElement, HtmlTextAreaElement, RequestInit,
    Storage, UrlSearchParams, Window,
};

const STAGES: &str = "/api/research/workspace/problem";
const FIELDS: [(&str, &str, &str); 5] = [
    ("title", "阶段名称", "Stage title"),
    ("conclusion", "已确认的结论", "Confirmed conclusion"),
    ("boundaries", "适用条件与边界", "Conditions and boundaries"),
    ("unresolved", "未解决的问题", "Unresolved questions"),
    ("next", "下一步", "Next step"),
];

#[derive(Clone, Copy)]
struct Label(bool);

impl Label {
    fn text<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        if self.0 { en } else { zh }
    }
}

fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn uri(value: &str) -> String {
    encode_uri_component(value).into()
}

fn href(path: &str, values: &[(&str, &str)]) -> Result<String, JsValue> {
    let query = UrlSearchParams::new()?;
    for (key, value) in values {
        query.set(key, value);
    }
    Ok(format!("{path}?{}", String::from(query.to_string())))
}

fn notice(el: &Element, message: Option<&str>) {
    el.set_text_content(message);
    let _ = el.toggle_attribute_with_force("hidden", message.is_none());
}

fn read_field(root: &Element, name: &str) -> Result<String, JsValue> {
    let control = element(root, &format!("[name={name}]"))?;
    if let Some(input) = control.dyn_ref::<HtmlInputElement>() {
        Ok(input.value())
    } else {
        Ok(control.dyn_into::<HtmlTextAreaElement>()?.value())
    }
}

fn field_markup(name: &str, label: &str, multiline: bool, required: bool, limit: usize) -> String {
    let required = if required { " required" } else { "" };
    let control = if multiline {
        format!(r#"<textarea name="{name}" rows="4" maxlength="{limit}"{required}></textarea>"#)
    } else {
        format!(r#"<input type="text" name="{name}" maxlength="{limit}"{required}>"#)
    };
    format!(r#"<label class="research-field"><span>{label}</span>{control}</label>"#)
}

fn panel(title: &str, content: &str) -> String {
    format!(
        r#"<section class="research-panel"><div class="research-section-head"><div><h2>{title}</h2></div></div>{content}</section>"#
    )
}

const ACTION_STATE: &str = r#"<p class="research-error" role="alert" data-stage-error hidden></p><p class="research-status" role="status" data-stage-saved hidden></p>"#;

struct Action {
    label: Label,
    root: Element,
    mutation: RefCell<ResearchMutation>,
    lifetime: AbortController,
    busy: Cell<bool>,
}

impl Action {
    fn new(label: Label, root: Element) -> Result<Rc<Self>, JsValue> {
        Ok(Rc::new(Self {
            label,
            root,
            mutation: RefCell::default(),
            lifetime: AbortController::new()?,
            busy: Cell::default(),
        }))
    }

    fn error(&self, error: &JsValue) {
        let fallback = self
            .label
            .text("请求失败，请重试。", "Request failed. Please retry.");
        let message = if field(error, "name") == "AbortError" {
            self.label
                .text(
                    "登录状态已更新，请重试。当前输入已保留。",
                    "Your sign-in was renewed. Please retry. Your input is preserved.",
                )
                .to_owned()
        } else {
            field(error, "message")
                .as_string()
                .or_else(|| error.as_string())
                .unwrap_or_else(|| fallback.to_owned())
        };
        if let Ok(el) = element(&self.root, "[data-stage-error]") {
            notice(&el, Some(&message));
        }
    }

    fn send(
        self: &Rc<Self>,
        transport: &ResearchTransport,
        url: String,
        body: &str,
        complete: impl FnOnce(Result<JsValue, JsValue>) + 'static,
    ) -> Result<bool, JsValue> {
        let input = JSON::parse(body)?.dyn_into::<Object>()?;
        let Some(packet) = self
            .mutation
            .borrow_mut()
            .begin("POST".into(), url, &input)?
        else {
            return Ok(false);
        };
        self.busy.set(true);
        let error = element(&self.root, "[data-stage-error]")?;
        let saved = element(&self.root, "[data-stage-saved]")?;
        notice(&error, None);
        notice(&saved, None);
        let transport = transport.clone();
        let signal = self.lifetime.signal();
        let action = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&packet.method);
            options.set_body_opt_str(Some(&packet.body));
            options.set_signal(Some(&signal));
            let result = transport
                .request(packet.url, options.unchecked_into())
                .await;
            let Some(action) = action.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            action.mutation.borrow_mut().finish(
                result.is_ok(),
                result
                    .as_ref()
                    .err()
                    .and_then(|error| field(error, "status").as_f64())
                    .map(|status| status as u16),
            );
            action.busy.set(false);
            match &result {
                Ok(_) => notice(&saved, Some(action.label.text("已保存。", "Saved."))),
                Err(error) => action.error(error),
            }
            complete(result);
        });
        Ok(true)
    }
}

impl Drop for Action {
    fn drop(&mut self) {
        self.lifetime.abort();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Draft {
    title: String,
    conclusion: String,
    boundaries: String,
    unresolved: String,
    next: String,
    evidence_digest: String,
}

impl Draft {
    fn empty(digest: &str) -> Self {
        Self {
            title: String::new(),
            conclusion: String::new(),
            boundaries: String::new(),
            unresolved: String::new(),
            next: String::new(),
            evidence_digest: digest.to_owned(),
        }
    }

    fn get(&self, field: &str) -> &str {
        match field {
            "title" => &self.title,
            "conclusion" => &self.conclusion,
            "boundaries" => &self.boundaries,
            "unresolved" => &self.unresolved,
            "next" => &self.next,
            _ => unreachable!("stage form field"),
        }
    }

    fn read(form: &Element, digest: String) -> Result<Self, JsValue> {
        Ok(Self {
            title: read_field(form, "title")?,
            conclusion: read_field(form, "conclusion")?,
            boundaries: read_field(form, "boundaries")?,
            unresolved: read_field(form, "unresolved")?,
            next: read_field(form, "next")?,
            evidence_digest: digest,
        })
    }

    fn has_text(&self) -> bool {
        FIELDS
            .iter()
            .any(|(field, _, _)| !self.get(field).is_empty())
    }
}

struct Form {
    root: Element,
    storage: Option<Storage>,
    key: String,
    action: Rc<Action>,
    transport: ResearchTransport,
    refresh: Function,
    digest: RefCell<String>,
    latest: RefCell<String>,
    endpoint: RefCell<String>,
    edits: Cell<u64>,
}

impl Form {
    fn new(
        root: &Element,
        key: String,
        digest: &str,
        label: Label,
        window: &Window,
        transport: &ResearchTransport,
        refresh: Function,
    ) -> Result<(Rc<Self>, Vec<Listener>), JsValue> {
        let t = |zh, en| label.text(zh, en);
        let fields = FIELDS
            .into_iter()
            .map(|(field, zh, en)| {
                field_markup(
                    field,
                    t(zh, en),
                    field != "title",
                    matches!(field, "title" | "conclusion"),
                    if field == "title" { 200 } else { 8000 },
                )
            })
            .collect::<String>();
        root.set_inner_html(&panel(t("记录研究判断", "Record a research note"), &format!(
            r#"<p>{}</p><form class="research-form">{fields}
            <p class="research-status" role="status" data-stage-draft-status></p>
            <p role="status" data-stage-evidence-changed hidden>{} <button type="button" class="text-button">{}</button></p>
            {ACTION_STATE}<button type="submit" class="button button-primary">{}</button></form>"#,
            t("由你定稿，保存当前引用的路线与检查版本。它记录研究判断，证明结果仍读取独立验收。", "Your conclusion saves the route and check versions you reviewed. Proof status continues to come from independent acceptance."),
            t("研究证据已有更新，文字草稿已保留。请核对路线与检查后继续。", "Research evidence changed. Your text is preserved. Review the route and checks before continuing."),
            t("已核对最新证据", "I reviewed the latest evidence"),
            t("保存阶段结论", "Save stage conclusion"),
        )));
        let root = element(root, "form")?;
        let storage = window.local_storage().ok().flatten();
        let draft = storage
            .as_ref()
            .and_then(|storage| storage.get_item(&key).ok().flatten())
            .and_then(|saved| serde_json::from_str::<Draft>(&saved).ok())
            .unwrap_or_else(|| Draft::empty(digest));
        let form = Rc::new(Self {
            key,
            storage,
            action: Action::new(label, root.clone())?,
            root: root.clone(),
            transport: transport.clone(),
            refresh,
            digest: RefCell::new(draft.evidence_digest.clone()),
            latest: RefCell::new(digest.to_owned()),
            endpoint: RefCell::default(),
            edits: Cell::default(),
        });
        form.populate(&draft)?;
        form.persist()?;
        form.controls()?;
        let live = Rc::downgrade(&form);
        let input = Listener::new(root.clone().into(), "input", move |_| {
            if let Some(form) = live.upgrade() {
                form.edits.set(form.edits.get() + 1);
                if let Err(error) = form.persist() {
                    form.action.error(&error);
                }
            }
        })?;
        let live = Rc::downgrade(&form);
        let acknowledge = Listener::new(
            element(&root, "[data-stage-evidence-changed] button")?.into(),
            "click",
            move |_| {
                if let Some(form) = live.upgrade() {
                    form.edits.set(form.edits.get() + 1);
                    form.digest.replace(form.latest.borrow().clone());
                    if let Err(error) = form.persist().and_then(|_| form.controls()) {
                        form.action.error(&error);
                    }
                }
            },
        )?;
        let live = Rc::downgrade(&form);
        let submit = Listener::new(root.into(), "submit", move |event| {
            event.prevent_default();
            if let Some(form) = live.upgrade()
                && let Err(error) = form.submit()
            {
                form.action.error(&error);
            }
        })?;
        Ok((form, vec![input, acknowledge, submit]))
    }

    fn update(&self, evidence: &str, run: &str, project: Option<&str>) -> Result<(), JsValue> {
        let mut url = format!("{STAGES}/{}/stages", uri(run));
        if let Some(project) = project {
            url = href(&url, &[("project", project)])?;
        }
        self.endpoint.replace(url);
        // A blank, unedited form can follow the live evidence without a confirmation.
        if !Draft::read(&self.root, self.digest.borrow().clone())?.has_text()
            && self.digest.borrow().as_str() == self.latest.borrow().as_str()
            && !self.action.busy.get()
        {
            self.digest.replace(evidence.to_owned());
        }
        self.latest.replace(evidence.to_owned());
        self.controls()
    }

    fn populate(&self, draft: &Draft) -> Result<(), JsValue> {
        for (field, _, _) in FIELDS {
            let control = element(&self.root, &format!("[name={field}]"))?;
            if let Some(input) = control.dyn_ref::<HtmlInputElement>() {
                input.set_value(draft.get(field));
            } else {
                control
                    .dyn_into::<HtmlTextAreaElement>()?
                    .set_value(draft.get(field));
            }
        }
        Ok(())
    }

    fn persist(&self) -> Result<(), JsValue> {
        let draft = Draft::read(&self.root, self.digest.borrow().clone())?;
        let saved = self.storage.as_ref().is_some_and(|storage| {
            if draft.has_text() {
                serde_json::to_string(&draft)
                    .ok()
                    .is_some_and(|data| storage.set_item(&self.key, &data).is_ok())
            } else {
                storage.remove_item(&self.key).is_ok()
            }
        });
        let label = self.action.label;
        let message = if !saved {
            label.text(
                "此浏览器无法保存草稿，请在离开前定稿。",
                "This browser cannot save drafts. Save the conclusion before leaving.",
            )
        } else if !draft.title.is_empty() || !draft.conclusion.is_empty() {
            label.text("草稿已保存在此浏览器", "Draft saved in this browser")
        } else {
            label.text(
                "定稿后保存在你的账号中",
                "Saved to your account when finalized",
            )
        };
        notice(
            &element(&self.root, "[data-stage-draft-status]")?,
            Some(message),
        );
        Ok(())
    }

    fn controls(&self) -> Result<(), JsValue> {
        let changed = self.digest.borrow().as_str() != self.latest.borrow().as_str();
        element(&self.root, "[data-stage-evidence-changed]")?
            .toggle_attribute_with_force("hidden", !changed)?;
        element(&self.root, "[type=submit]")?
            .toggle_attribute_with_force("disabled", changed || self.action.busy.get())?;
        Ok(())
    }

    fn submit(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.digest.borrow().as_str() != self.latest.borrow().as_str() {
            return Ok(());
        }
        let draft = Draft::read(&self.root, self.digest.borrow().clone())?;
        let request = serde_json::to_string(&draft).map_err(|error| error.to_string())?;
        let endpoint = self.endpoint.borrow().clone();
        let edits = self.edits.get();
        let live = Rc::downgrade(self);
        self.action
            .send(&self.transport, endpoint, &request, move |result| {
                let Some(form) = live.upgrade() else { return };
                if result.is_ok() {
                    if form.edits.get() == edits {
                        let digest = form.latest.borrow().clone();
                        form.digest.replace(digest.clone());
                        if let Err(error) = form
                            .populate(&Draft::empty(&digest))
                            .and_then(|_| form.persist())
                        {
                            form.action.error(&error);
                        }
                    }
                    let _ = form.refresh.call0(&JsValue::UNDEFINED);
                }
                if let Err(error) = form.controls() {
                    form.action.error(&error);
                }
            })?;
        self.controls()
    }
}

#[derive(Clone)]
struct Display {
    label: Label,
    window: Window,
    prose: Rc<Prose>,
}

impl Display {
    fn new(root: &Element, english: bool) -> Result<Self, JsValue> {
        let document = root.owner_document().ok_or("Missing stage document")?;
        let window = document.default_view().ok_or("Missing stage window")?;
        Ok(Self {
            label: Label(english),
            prose: Prose::workbench(window.clone(), document)?,
            window,
        })
    }

    fn render(
        &self,
        host: &Element,
        stage: &Value,
        shared: bool,
    ) -> Result<SolutionRouteView, JsValue> {
        let t = |zh, en| self.label.text(zh, en);
        let id = string(&stage[if shared { "stageId" } else { "id" }]);
        let brief = &stage["snapshot"];
        let created = string(&stage["createdAt"]);
        let stamp = escape(&stamp(self.label.0, created));
        let mut content = if shared {
            let person = string(&stage["author"]["id"]);
            let href = self.person_href(person)?;
            format!(
                r#"<header><h5>{}</h5><p><a href="{}">{}</a> · <time datetime="{}">{stamp}</time></p></header><h5 data-stage-title></h5>"#,
                t("引用的阶段结论", "Referenced stage conclusion"),
                escape(&href),
                escape(string(&stage["author"]["displayName"])),
                escape(created),
            )
        } else {
            format!(
                r#"<header><h3 data-stage-title></h3><time datetime="{}">{stamp}</time></header>"#,
                escape(created)
            )
        };
        let heading = if shared { "h6" } else { "h4" };
        for (name, zh, en) in FIELDS.into_iter().skip(1) {
            if !string(&stage[name]).is_empty() {
                content.push_str(&format!(
                    r#"<section><{heading}>{}</{heading}><div data-stage-prose="{name}"></div></section>"#,
                    t(zh, en)
                ));
            }
        }
        let receipt_label = if shared {
            t("定稿时的独立验收", "Acceptance recorded at that stage")
        } else {
            t("独立验收记录", "Recorded acceptance")
        };
        content.push_str(&format!(
            r#"<details data-stage-reference-evidence><summary>{}</summary><p><code>{}</code></p><div data-stage-statement></div><p>{receipt_label}: {}</p><div class="solution-route-host"></div><div data-stage-tasks></div>"#,
            t("定稿时的路线与证据", "Frozen route and evidence"),
            escape(string(&stage["evidenceDigest"])),
            escape(route::outcome(string(&brief["acceptance"]["status"]), self.label.0)),
        ));
        let run_id = string(&brief["selectedRunId"]);
        let run_href = if shared {
            string(&brief["runHref"]).to_owned()
        } else {
            let mut query = vec![("run", run_id), ("tab", "route")];
            if let Some(project) = stage["projectId"].as_str() {
                query.push(("project", project));
            }
            href("problem.html", &query)?
        };
        let run_link = format!(
            r#"<a href="{}">{}</a>"#,
            escape(&run_href),
            t("查看所引用的运行", "Open the referenced run"),
        );
        if shared {
            content.push_str(&run_link);
            content.push_str("</details>");
        } else {
            content.push_str("</details><div data-stage-share-host hidden></div>");
            content.push_str(&run_link);
        }
        host.set_inner_html(&content);
        self.prose.render_route(
            &element(host, "[data-stage-title]")?,
            string(&stage["title"]),
            false,
        )?;
        for (name, _, _) in FIELDS.into_iter().skip(1) {
            if !string(&stage[name]).is_empty() {
                self.prose.render_route(
                    &element(host, &format!("[data-stage-prose={name}]"))?,
                    string(&stage[name]),
                    true,
                )?;
            }
        }
        self.prose.render_route(
            &element(host, "[data-stage-statement]")?,
            string(&brief["statement"]),
            true,
        )?;
        let tasks = array(&brief["tasks"]);
        self.render_tasks(&element(host, "[data-stage-tasks]")?, tasks, shared)?;
        let links = tasks
            .iter()
            .map(|task| {
                (
                    string(&task["id"]).to_owned(),
                    string(&task["href"]).to_owned(),
                )
            })
            .collect::<Vec<_>>();
        let window = self.window.clone();
        let open = Closure::<dyn Fn(String)>::new(move |target| {
            if let Some((_, href)) = links.iter().find(|(key, _)| *key == target) {
                let _ = window.location().assign(href);
            }
        });
        let prose = self.prose.clone();
        let scope = if shared { "stage-reference" } else { "stage" };
        SolutionRouteView::with_rich_renderer(
            element(host, ".solution-route-host")?.dyn_into::<HtmlElement>()?,
            &route::model(format!("{scope}:{id}"), brief, self.label.0).to_string(),
            false,
            None,
            Some(open.into_js_value().unchecked_into()),
            Some(Box::new(move |host, text, block| {
                let _ = prose.render_route(host, text, block);
            })),
        )
    }

    fn person_href(&self, person: &str) -> Result<String, JsValue> {
        let query = UrlSearchParams::new_with_str(&self.window.location().search()?)?;
        let mut values = vec![("id", person)];
        let context = crate::research_chrome::workbench_context(&query);
        for (key, value) in ["workbenchChat", "workbenchRun", "workbenchEdit"]
            .into_iter()
            .zip(&context)
        {
            if let Some(value) = value {
                values.push((key, value));
            }
        }
        href("people.html", &values)
    }

    fn render_tasks(&self, host: &Element, tasks: &[Value], shared: bool) -> Result<(), JsValue> {
        let t = |zh, en| self.label.text(zh, en);
        let mut markup = String::new();
        for task in tasks {
            markup.push_str(&format!(
                "<p><span data-stage-task-title></span> · <code>{}</code>",
                escape(string(&task["version"]))
            ));
            if !shared && let Some(commit) = task["commit"].as_str().filter(|s| !s.is_empty()) {
                markup.push_str(&format!(" · <code>{}</code>", escape(commit)));
            }
            for check in array(&task["checks"]) {
                let status = if check["passed"] == true {
                    t("检查通过", "Check passed")
                } else {
                    t("检查未过", "Check failed")
                };
                markup.push_str(&format!(
                    " <span>· {status} <code>{}</code></span>",
                    escape(string(&check["id"]))
                ));
            }
            markup.push_str("</p>");
        }
        host.set_inner_html(&markup);
        let titles = host.query_selector_all("[data-stage-task-title]")?;
        for (index, task) in tasks.iter().enumerate() {
            if let Some(title) = titles
                .item(index as u32)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                self.prose
                    .render_route(&title, string(&task["title"]), false)?;
            }
        }
        Ok(())
    }
}

struct Share {
    host: Element,
    project: String,
    stage_id: String,
    run_id: String,
    transport: ResearchTransport,
    action: Rc<Action>,
    refresh: Function,
    issue: RefCell<Option<String>>,
}

impl Share {
    fn new(
        host: &Element,
        project: &str,
        stage: &Value,
        display: &Display,
        transport: &ResearchTransport,
        refresh: Function,
    ) -> Result<(Rc<Self>, Listener), JsValue> {
        let label = display.label;
        let t = |zh, en| label.text(zh, en);
        let id = string(&stage["id"]);
        host.set_attribute("data-stage-reference-control", id)?;
        host.set_class_name("research-stage-reference-control");
        let fields = format!(
            "{}{}",
            field_markup("title", t("议题名称", "Issue title"), false, true, 200),
            field_markup(
                "text",
                t("希望共同讨论什么", "What should the project discuss?"),
                true,
                true,
                4000
            ),
        );
        let brief = &stage["snapshot"];
        let digest = string(&stage["evidenceDigest"])
            .chars()
            .take(16)
            .collect::<String>();
        host.set_inner_html(&format!(
            r#"<details><summary>{}</summary><p>{}</p><form class="research-form">{fields}
            <div class="collaboration-resolution"><strong data-reference-title></strong><div data-reference-conclusion></div>
            <p>{}: <code>{}</code> · {} {}</p></div>
            <button type="submit" class="button" data-stage-reference-submit>{}</button>
            {ACTION_STATE}</form></details><p role="status" hidden><a data-stage-reference-link>{}</a></p>"#,
            t("引用到项目议题", "Reference in a project issue"),
            t("将这份结论、作者和定稿时的路线与检查版本加入项目议题，项目成员可见。", "Add this conclusion, its author, and the saved route and check versions to an issue visible to project members."),
            t("引用证据", "Referenced evidence"), escape(&digest), array(&brief["tasks"]).len(),
            t("个路线节点", "route nodes"),
            t("创建项目议题并引用", "Create issue with this reference"),
            t("继续讨论这份阶段结论", "Continue the discussion of this conclusion"),
        ));
        display.prose.render_route(
            &element(host, "[data-reference-title]")?,
            string(&stage["title"]),
            false,
        )?;
        display.prose.render_route(
            &element(host, "[data-reference-conclusion]")?,
            string(&stage["conclusion"]),
            true,
        )?;
        let form = element(host, "form")?;
        element(&form, "[name=title]")?
            .dyn_into::<HtmlInputElement>()?
            .set_value(string(&stage["title"]));
        element(&form, "[name=text]")?
            .dyn_into::<HtmlTextAreaElement>()?
            .set_value(t(
                "请基于这份阶段结论讨论下一步。",
                "Discuss the next step using this stage conclusion.",
            ));
        let share = Rc::new(Self {
            host: host.clone(),
            project: project.to_owned(),
            stage_id: id.to_owned(),
            run_id: string(&brief["selectedRunId"]).to_owned(),
            transport: transport.clone(),
            refresh,
            action: Action::new(label, form.clone())?,
            issue: RefCell::default(),
        });
        let live = Rc::downgrade(&share);
        let listener = Listener::new(form.into(), "submit", move |event| {
            event.prevent_default();
            if let Some(share) = live.upgrade()
                && let Err(error) = share.submit()
            {
                share.action.error(&error);
            }
        })?;
        Ok((share, listener))
    }

    fn submit(self: &Rc<Self>) -> Result<(), JsValue> {
        let form = &self.action.root;
        let body = serde_json::json!({
            "projectId": self.project, "title": read_field(form, "title")?, "text": read_field(form, "text")?,
        }).to_string();
        let live = Rc::downgrade(self);
        self.action.send(
            &self.transport,
            format!(
                "{STAGES}/{}/stages/{}/reference",
                uri(&self.run_id),
                uri(&self.stage_id)
            ),
            &body,
            move |result| {
                let Some(share) = live.upgrade() else { return };
                if let Ok(result) = result {
                    if let Some(issue) = field(&field(&result, "item"), "id").as_string()
                        && let Err(error) = share.show_issue(&issue)
                    {
                        share.action.error(&error);
                    }
                    let _ = share.refresh.call0(&JsValue::UNDEFINED);
                }
                if let Err(error) = share.controls() {
                    share.action.error(&error);
                }
            },
        )?;
        self.controls()
    }

    fn controls(&self) -> Result<(), JsValue> {
        element(&self.host, "[data-stage-reference-submit]")?
            .toggle_attribute_with_force("disabled", self.action.busy.get())?;
        Ok(())
    }

    fn show_issue(&self, issue: &str) -> Result<(), JsValue> {
        let address = href(
            "problem.html",
            &[
                ("project", &self.project),
                ("run", &self.run_id),
                ("tab", "discussion"),
            ],
        )?;
        element(&self.host, "[data-stage-reference-link]")?
            .set_attribute("href", &format!("{address}#issue-{}", uri(issue)))?;
        element(&self.host, ":scope > details")?.set_attribute("hidden", "")?;
        element(&self.host, ":scope > [role=status]")?.remove_attribute("hidden")?;
        self.issue.replace(Some(issue.to_owned()));
        Ok(())
    }
}

struct Card {
    id: String,
    host: Element,
    _route: SolutionRouteView,
    share: Option<(Rc<Share>, Listener)>,
}

impl Card {
    fn new(root: &Element, stage: &Value, display: &Display) -> Result<Self, JsValue> {
        let id = string(&stage["id"]).to_owned();
        let host = root
            .owner_document()
            .ok_or("Missing stage document")?
            .create_element("article")?;
        host.set_class_name("problem-stage");
        host.set_attribute("data-stage-id", &id)?;
        root.append_child(&host)?;
        let view = display.render(&host, stage, false)?;
        Ok(Self {
            id,
            host,
            _route: view,
            share: None,
        })
    }

    fn update_share(
        &mut self,
        stage: &Value,
        project: Option<&str>,
        issues: &[Value],
        display: &Display,
        transport: &ResearchTransport,
        refresh: &Function,
    ) -> Result<(), JsValue> {
        let host = element(&self.host, "[data-stage-share-host]")?;
        let Some(project) = project else {
            if self.share.take().is_some() {
                host.set_text_content(None);
                host.remove_attribute("data-stage-reference-control")?;
                host.set_attribute("hidden", "")?;
            }
            return Ok(());
        };
        if self
            .share
            .as_ref()
            .is_none_or(|(share, _)| share.project != project)
        {
            self.share.replace(Share::new(
                &host,
                project,
                stage,
                display,
                transport,
                refresh.clone(),
            )?);
            host.remove_attribute("hidden")?;
        }
        let (share, _) = self.share.as_ref().expect("stage reference form");
        if share.issue.borrow().is_none()
            && let Some(issue) = issues
                .iter()
                .find(|issue| issue["stageReference"]["stageId"] == self.id)
        {
            share.show_issue(string(&issue["id"]))?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchStageNotesPanel {
    display: Display,
    root: Element,
    rows: Element,
    form: Option<Rc<Form>>,
    cards: RefCell<Vec<Card>>,
    transport: ResearchTransport,
    refresh: Function,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchStageNotesPanel {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        refresh: Function,
        owner: Option<String>,
        problem: &str,
    ) -> Result<Self, JsValue> {
        let problem = serde_json::from_str::<Value>(problem).map_err(|error| error.to_string())?;
        let display = Display::new(&root, english)?;
        let mut listeners = Vec::new();
        let (form, rows) = if let Some(owner) = owner {
            let t = |zh, en| display.label.text(zh, en);
            let list = panel(
                t("研究记录", "Research notes"),
                &format!(
                    r#"<div data-stage-list></div><p class="research-empty" data-stage-empty>{}</p>"#,
                    t(
                        "还没有人工定稿的阶段结论。",
                        "No human stage conclusion has been saved yet."
                    ),
                ),
            );
            root.set_inner_html(&format!(r#"<div data-stage-editor></div>{list}"#));
            let key = format!(
                "theoremos.stage-draft.v1:{owner}:{}:{}",
                string(&problem["key"]),
                string(&problem["brief"]["selectedRunId"])
            );
            let (form, form_listeners) = Form::new(
                &element(&root, "[data-stage-editor]")?,
                key,
                string(&problem["evidenceDigest"]),
                display.label,
                &display.window,
                transport,
                refresh.clone(),
            )?;
            listeners.extend(form_listeners);
            (Some(form), element(&root, "[data-stage-list]")?)
        } else {
            (None, root.clone())
        };
        let panel = Self {
            display,
            root,
            rows,
            form,
            cards: RefCell::default(),
            transport: transport.clone(),
            refresh,
            _listeners: listeners,
        };
        panel.render(&problem)?;
        Ok(panel)
    }

    pub fn update(&self, problem: &str) -> Result<(), JsValue> {
        let problem = serde_json::from_str::<Value>(problem).map_err(|error| error.to_string())?;
        self.render(&problem)
    }
}

impl ResearchStageNotesPanel {
    fn render(&self, problem: &Value) -> Result<(), JsValue> {
        let project = problem["project"]["id"].as_str();
        if let Some(form) = &self.form {
            form.update(
                string(&problem["evidenceDigest"]),
                string(&problem["brief"]["selectedRunId"]),
                project,
            )?;
        }
        let issues = array(&problem["collaboration"]["issues"]);
        let writable_project =
            project.filter(|_| problem["project"]["permissions"]["edit"] == true);
        let stages = array(&problem["stages"]);
        let latest_only = self.form.is_none();
        let mut cards = self.cards.borrow_mut();
        cards.retain(|card| {
            let keep = if latest_only {
                stages.last().is_some_and(|stage| stage["id"] == card.id)
            } else {
                stages.iter().any(|stage| stage["id"] == card.id)
            };
            if !keep {
                card.host.remove();
            }
            keep
        });
        let limit = if latest_only { 1 } else { stages.len() };
        for (index, stage) in stages.iter().rev().take(limit).enumerate() {
            let id = string(&stage["id"]);
            let card_index = if let Some(i) = cards.iter().position(|card| card.id == id) {
                i
            } else {
                cards.push(Card::new(&self.rows, stage, &self.display)?);
                cards.len() - 1
            };
            let card = &mut cards[card_index];
            card.update_share(
                stage,
                writable_project,
                issues,
                &self.display,
                &self.transport,
                &self.refresh,
            )?;
            let current = self.rows.child_nodes().item(index as u32);
            if current
                .as_ref()
                .is_some_and(|node| !node.is_same_node(Some(&card.host)))
            {
                self.rows.insert_before(&card.host, current.as_ref())?;
            }
        }
        if !latest_only {
            element(&self.root, "[data-stage-empty]")?
                .toggle_attribute_with_force("hidden", !stages.is_empty())?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchSharedStage {
    _route: SolutionRouteView,
    _display: Display,
}

#[wasm_bindgen]
impl ResearchSharedStage {
    #[wasm_bindgen(constructor)]
    pub fn new(root: Element, english: bool, reference: &str) -> Result<Self, JsValue> {
        let reference =
            serde_json::from_str::<Value>(reference).map_err(|error| error.to_string())?;
        let display = Display::new(&root, english)?;
        root.set_class_name("collaboration-stage-reference");
        root.set_attribute("data-shared-stage-reference", string(&reference["stageId"]))?;
        let route = display.render(&root, &reference, true)?;
        Ok(Self {
            _route: route,
            _display: display,
        })
    }
}
