use crate::{
    browser::Listener,
    research_mutation::{ResearchMutation, ResearchMutationRequest},
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Array, Date, Function, JSON, Object, encode_uri_component};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlOptionElement,
    HtmlSelectElement, HtmlTextAreaElement, RequestInit, Storage,
};

fn label<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

fn endpoint(project: &str) -> String {
    format!(
        "/api/research/theorems/{}",
        String::from(encode_uri_component(project))
    )
}

fn show(node: &HtmlElement, text: &str) {
    node.set_text_content(Some(text));
    node.set_hidden(text.is_empty());
}

fn error_text(english: bool, error: &JsValue) -> String {
    if field(error, "name") == "AbortError" {
        return label(
            english,
            "登录状态已更新，请重试。当前输入已保留。",
            "Your sign-in was renewed. Please retry. Your input is preserved.",
        )
        .into();
    }
    field(error, "message")
        .as_string()
        .or_else(|| error.as_string())
        .unwrap_or_else(|| {
            label(
                english,
                "请求失败，请重试。",
                "Request failed. Please retry.",
            )
            .into()
        })
}

struct Form {
    english: bool,
    transport: ResearchTransport,
    endpoint: String,
    form: Element,
    button: HtmlButtonElement,
    error: HtmlElement,
    saved: HtmlElement,
    lifetime: AbortController,
    mutation: RefCell<ResearchMutation>,
}

impl Form {
    fn new(
        root: &Element,
        english: bool,
        transport: &ResearchTransport,
        endpoint: String,
    ) -> Result<Self, JsValue> {
        Ok(Self {
            english,
            transport: transport.clone(),
            endpoint,
            form: root.clone(),
            button: element(root, "button[type=submit]")?.dyn_into()?,
            error: element(root, "[data-form-error]")?.dyn_into()?,
            saved: element(root, "[data-form-saved]")?.dyn_into()?,
            lifetime: AbortController::new()?,
            mutation: RefCell::default(),
        })
    }

    fn begin(
        &self,
        method: &str,
        input: Value,
    ) -> Result<Option<ResearchMutationRequest>, JsValue> {
        let input = JSON::parse(&input.to_string())?.dyn_into::<Object>()?;
        let packet =
            self.mutation
                .borrow_mut()
                .begin(method.to_owned(), self.endpoint.clone(), &input)?;
        if packet.is_some() {
            self.button.set_disabled(true);
            show(&self.error, "");
            show(&self.saved, "");
        }
        Ok(packet)
    }

    fn finish(&self, result: &Result<JsValue, JsValue>) {
        self.mutation.borrow_mut().finish(
            result.is_ok(),
            result
                .as_ref()
                .err()
                .and_then(|error| field(error, "status").as_f64())
                .map(|status| status as u16),
        );
        self.button.set_disabled(false);
        match result {
            Ok(_) => show(&self.saved, label(self.english, "已保存。", "Saved.")),
            Err(error) => self.show_error(error),
        }
    }

    fn show_error(&self, error: &JsValue) {
        show(&self.error, &error_text(self.english, error));
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        self.lifetime.abort();
    }
}

fn submit<T: 'static>(
    view: &Rc<T>,
    form: &Form,
    packet: ResearchMutationRequest,
    received: impl FnOnce(&T, Result<JsValue, JsValue>) + 'static,
) {
    let transport = form.transport.clone();
    let signal = form.lifetime.signal();
    let weak = Rc::downgrade(view);
    spawn_local(async move {
        let init = RequestInit::new();
        init.set_method(&packet.method);
        init.set_body_opt_str(Some(&packet.body));
        init.set_signal(Some(&signal));
        let response = transport.request(packet.url, init.unchecked_into()).await;
        if let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) {
            received(&view, response);
        }
    });
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Project {
    title: String,
    description: String,
    fields: Vec<String>,
    visibility: String,
    candidate_delivery_policy: Option<String>,
    revision: u32,
}

struct ProjectView {
    form: Form,
    latest: RefCell<Project>,
    revision: Cell<u32>,
    title: HtmlInputElement,
    description: HtmlTextAreaElement,
    fields: HtmlInputElement,
    visibility: HtmlSelectElement,
    policy: HtmlSelectElement,
    change: HtmlElement,
    refresh: Function,
}

impl ProjectView {
    fn load(&self) {
        let latest = self.latest.borrow();
        self.title.set_value(&latest.title);
        self.description.set_value(&latest.description);
        self.fields.set_value(&latest.fields.join(", "));
        self.visibility.set_value(&latest.visibility);
        self.policy.set_value(
            latest
                .candidate_delivery_policy
                .as_deref()
                .unwrap_or("direct"),
        );
        self.revision.set(latest.revision);
        drop(latest);
        self.render_revision();
    }

    fn render_revision(&self) {
        self.change
            .set_hidden(self.revision.get() == self.latest.borrow().revision);
    }

    fn save(self: &Rc<Self>) -> Result<(), JsValue> {
        let fields = self.fields.value();
        let fields: Vec<_> = fields
            .split([',', '，', '\n'])
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .collect();
        let Some(packet) = self.form.begin(
            "PATCH",
            json!({
                "title": self.title.value(),
                "description": self.description.value(),
                "fields": fields,
                "visibility": self.visibility.value(),
                "candidateDeliveryPolicy": self.policy.value(),
                "expectedRevision": self.revision.get(),
            }),
        )?
        else {
            return Ok(());
        };
        submit(self, &self.form, packet, |view, result| {
            view.form.finish(&result);
            if let Ok(reply) = result {
                if let Some(revision) = field(&field(&reply, "item"), "revision").as_f64() {
                    view.revision.set(revision as u32);
                }
                view.render_revision();
                let _ = view.refresh.call0(&JsValue::UNDEFINED);
            }
        });
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchProjectEditor {
    view: Rc<ProjectView>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchProjectEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        project_id: String,
        data: &str,
        refresh: Function,
    ) -> Result<Self, JsValue> {
        let latest: Project = serde_json::from_str(data).map_err(|error| error.to_string())?;
        let t = |zh, en| label(english, zh, en);
        root.set_inner_html(&format!(r#"
            <label class="research-field"><span>{}</span><input name="title" required maxlength="200"></label>
            <label class="research-field"><span>{}</span><textarea name="description" rows="4"></textarea></label>
            <label class="research-field"><span>{}</span><input name="fields"></label>
            <label class="research-field">{}<select name="visibility">
                <option value="private">{}</option><option value="members">{}</option><option value="public">{}</option>
            </select></label>
            <label>{}<select data-candidate-policy>
                <option value="direct">{}</option><option value="reviewed">{}</option>
            </select></label>
            <p class="research-status" data-project-change hidden>{} <button class="text-button" type="button">{}</button></p>
            <p class="research-error" role="alert" data-form-error hidden></p>
            <p class="research-status" role="status" data-form-saved hidden></p>
            <button class="button" type="submit">{}</button>
        "#,
            t("名称", "Title"),
            t("描述", "Description"),
            t("领域", "Fields"),
            t("可见范围", "Visibility"),
            t("仅自己", "Private"),
            t("项目成员", "Project members"),
            t("公开", "Public"),
            t("候选投递方式", "Candidate delivery"),
            t("检查通过后直接投递", "Send after passing the check"),
            t("检查通过后由另一位成员批准", "Require another member’s approval after the check"),
            t("项目已有更新；载入最新资料后再保存。", "The project has changed. Load its latest values before saving."),
            t("载入最新", "Load latest"),
            t("保存题目信息", "Save project information"),
        ));
        let view = Rc::new(ProjectView {
            form: Form::new(&root, english, transport, endpoint(&project_id))?,
            latest: RefCell::new(latest),
            revision: Cell::new(0),
            title: element(&root, "[name=title]")?.dyn_into()?,
            description: element(&root, "[name=description]")?.dyn_into()?,
            fields: element(&root, "[name=fields]")?.dyn_into()?,
            visibility: element(&root, "[name=visibility]")?.dyn_into()?,
            policy: element(&root, "[data-candidate-policy]")?.dyn_into()?,
            change: element(&root, "[data-project-change]")?.dyn_into()?,
            refresh,
        });
        view.load();
        let weak = Rc::downgrade(&view);
        let save = Listener::new(root.clone().into(), "submit", move |event| {
            event.prevent_default();
            if let Some(view) = weak.upgrade()
                && let Err(error) = view.save()
            {
                view.form.show_error(&error);
            }
        })?;
        let weak = Rc::downgrade(&view);
        let reload = Listener::new(
            element(&root, "button[type=button]")?.into(),
            "click",
            move |_| {
                if let Some(view) = weak.upgrade() {
                    view.load();
                }
            },
        )?;
        Ok(Self {
            view,
            _listeners: [save, reload],
        })
    }

    pub fn update(&self, data: &str) -> Result<(), JsValue> {
        let latest = serde_json::from_str(data).map_err(|error| error.to_string())?;
        self.view.latest.replace(latest);
        self.view.render_revision();
        Ok(())
    }
}

const DRAFT_SCHEMA: &str = "theorem-os.research-project-draft.v1";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatementDraft {
    statement: String,
    source: String,
    environment: String,
    assumptions: String,
    targets: String,
    confirmed: bool,
    imported_run: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    formalization_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    environment_digest: Option<String>,
}

impl StatementDraft {
    fn blank(environment: String) -> Self {
        Self {
            statement: String::new(),
            source: String::new(),
            environment,
            assumptions: String::new(),
            targets: String::new(),
            confirmed: false,
            imported_run: String::new(),
            formalization_id: None,
            environment_digest: None,
        }
    }

    fn from_run(run: &JsValue) -> Self {
        let inspection = field(&field(run, "observation"), "inspection");
        let problem = field(&inspection, "problem");
        let assumptions = field(&problem, "assumptions").dyn_into::<Array>().ok();
        let targets = field(&problem, "targets").dyn_into::<Array>().ok();
        Self {
            statement: field(&field(run, "formalization"), "original")
                .as_string()
                .unwrap_or_else(|| text(run, "task")),
            source: text(run, "source"),
            environment: text(run, "environment"),
            assumptions: assumptions
                .map(|items| String::from(items.join("\n")))
                .unwrap_or_default(),
            targets: targets
                .map(|items| {
                    items
                        .iter()
                        .map(|target| {
                            format!(
                                "{} | {}",
                                text(&target, "theoremName"),
                                text(&target, "proofPath")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
            confirmed: false,
            imported_run: text(run, "id"),
            formalization_id: field(run, "formalizationId").as_string(),
            environment_digest: field(&field(&inspection, "configuration"), "environmentDigest")
                .as_string(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct StoredDraft {
    schema: String,
    owner: String,
    revision: String,
    value: StatementDraft,
}

fn text(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn stored(storage: Option<&Storage>, key: &str) -> Option<StoredDraft> {
    serde_json::from_str(&storage?.get_item(key).ok()??).ok()
}

struct StatementView {
    form: Form,
    owner: String,
    revision: Cell<u32>,
    draft_revision: RefCell<String>,
    draft_key: String,
    storage: Option<Storage>,
    persisted: Cell<bool>,
    note: HtmlElement,
    origin: HtmlElement,
    runs_error: HtmlElement,
    run_choice: HtmlSelectElement,
    runs: RefCell<Array>,
    imported_run: RefCell<String>,
    formalization_id: RefCell<Option<String>>,
    environment_digest: RefCell<Option<String>>,
    statement: HtmlTextAreaElement,
    source: HtmlTextAreaElement,
    environment: HtmlSelectElement,
    assumptions: HtmlTextAreaElement,
    targets: HtmlTextAreaElement,
    confirmed: HtmlInputElement,
    on_saved: Function,
    status_label: Function,
}

impl StatementView {
    fn apply(&self, draft: StatementDraft) {
        self.statement.set_value(&draft.statement);
        self.source.set_value(&draft.source);
        self.environment.set_value(&draft.environment);
        self.assumptions.set_value(&draft.assumptions);
        self.targets.set_value(&draft.targets);
        self.confirmed.set_checked(draft.confirmed);
        self.run_choice.set_value(&draft.imported_run);
        self.imported_run.replace(draft.imported_run);
        self.formalization_id.replace(draft.formalization_id);
        self.environment_digest.replace(draft.environment_digest);
        self.render_origin();
    }

    fn render_origin(&self) {
        let id = self.formalization_id.borrow();
        let hint = id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(|id| {
                format!(
                    "{}{id}",
                    label(
                        self.form.english,
                        "保留的形式化来源：",
                        "Preserved formalization source: "
                    )
                )
            })
            .unwrap_or_default();
        show(&self.origin, &hint);
    }

    fn note(&self, restored: bool) {
        let text = if restored {
            label(
                self.form.english,
                "已恢复此题目的未发送陈述。",
                "Restored your unsent statement for this project.",
            )
        } else {
            label(
                self.form.english,
                "未发送内容会在此标签页自动保存。",
                "Unsent input is saved automatically in this tab.",
            )
        };
        self.note.set_text_content(Some(text));
    }

    fn value(&self) -> StatementDraft {
        StatementDraft {
            statement: self.statement.value(),
            source: self.source.value(),
            environment: self.environment.value(),
            assumptions: self.assumptions.value(),
            targets: self.targets.value(),
            confirmed: self.confirmed.checked(),
            imported_run: self.imported_run.borrow().clone(),
            formalization_id: self.formalization_id.borrow().clone(),
            environment_digest: self.environment_digest.borrow().clone(),
        }
    }

    fn persist(&self) -> Result<(), JsValue> {
        let revision = web_sys::window()
            .ok_or("Missing window")?
            .crypto()?
            .random_uuid();
        self.draft_revision.replace(revision.clone());
        let entry = StoredDraft {
            schema: DRAFT_SCHEMA.into(),
            owner: self.owner.clone(),
            revision,
            value: self.value(),
        };
        self.persisted
            .set(self.storage.as_ref().is_some_and(|storage| {
                serde_json::to_string(&entry)
                    .ok()
                    .is_some_and(|value| storage.set_item(&self.draft_key, &value).is_ok())
            }));
        Ok(())
    }

    fn clear_origin(&self) {
        self.run_choice.set_value("");
        self.imported_run.borrow_mut().clear();
        self.formalization_id.replace(None);
        self.environment_digest.replace(None);
        self.confirmed.set_checked(false);
        self.render_origin();
    }

    fn change(&self, name: &str) -> Result<(), JsValue> {
        match name {
            "run" => {
                let selected = self.run_choice.value();
                if selected.is_empty() {
                    self.clear_origin();
                } else if let Some(run) = self
                    .runs
                    .borrow()
                    .iter()
                    .find(|run| field(run, "id") == selected.as_str())
                {
                    self.apply(StatementDraft::from_run(&run));
                }
            }
            "source" | "environment" => self.clear_origin(),
            "statement" => self.confirmed.set_checked(false),
            "assumptions" | "targets" | "confirmed" => {}
            _ => return Ok(()),
        }
        self.persist()
    }

    fn clear_submitted(&self, revision: &str) -> bool {
        if *self.draft_revision.borrow() != revision {
            return false;
        }
        if self.persisted.get()
            && let Some(storage) = &self.storage
        {
            match storage.get_item(&self.draft_key) {
                Ok(value) => {
                    if value
                        .and_then(|value| serde_json::from_str::<StoredDraft>(&value).ok())
                        .is_none_or(|saved| saved.revision != revision)
                    {
                        return false;
                    }
                    let _ = storage.remove_item(&self.draft_key);
                }
                Err(_) => {}
            }
        }
        self.apply(StatementDraft::blank(self.environment.value()));
        self.draft_revision.borrow_mut().clear();
        self.persisted.set(false);
        self.note(false);
        true
    }

    fn save(self: &Rc<Self>) -> Result<(), JsValue> {
        let draft = self.value();
        let revision = self.draft_revision.borrow().clone();
        let targets: Vec<_> = input_lines(&draft.targets).map(|line| {
            let mut parts = line.split('|').map(str::trim);
            json!({ "theoremName": parts.next().unwrap_or(""), "proofPath": parts.next().unwrap_or("Main.lean") })
        }).collect();
        let mut body = json!({
            "statement": draft.statement,
            "source": draft.source,
            "environment": draft.environment,
            "assumptions": input_lines(&draft.assumptions).collect::<Vec<_>>(),
            "confirmation": { "confirmed": draft.confirmed },
            "expectedRevision": self.revision.get(),
        });
        if !targets.is_empty() {
            body["targets"] = targets.into();
        }
        if let Some(id) = draft.formalization_id.filter(|value| !value.is_empty()) {
            body["formalizationId"] = id.into();
        }
        if let Some(digest) = draft.environment_digest.filter(|value| !value.is_empty()) {
            body["environmentDigest"] = digest.into();
        }
        let Some(packet) = self.form.begin("POST", body)? else {
            return Ok(());
        };
        let english = self.form.english;
        self.form
            .button
            .set_text_content(Some(label(english, "正在保存…", "Saving…")));
        submit(self, &self.form, packet, move |view, result| {
            view.form.finish(&result);
            view.form.button.set_text_content(Some(label(
                english,
                "保存新版本",
                "Save new version",
            )));
            if let Ok(reply) = result {
                let project = field(&reply, "item");
                let current = field(&project, "currentStatementVersionId");
                if let Ok(versions) = field(&project, "versions").dyn_into::<Array>()
                    && let Some(added) = versions.iter().find(|item| field(item, "id") == current)
                {
                    if !view.clear_submitted(&revision) {
                        show(
                            &view.form.saved,
                            label(
                                english,
                                "陈述版本已保存，期间的新编辑已保留。",
                                "Statement version saved. Your newer edits are preserved.",
                            ),
                        );
                    }
                    let _ = view.on_saved.call1(&JsValue::UNDEFINED, &added);
                }
            }
        });
        Ok(())
    }

    fn runs(self: &Rc<Self>) {
        let transport = self.form.transport.clone();
        let signal = self.form.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = loop {
                let init = RequestInit::new();
                init.set_signal(Some(&signal));
                let response = transport
                    .request("/api/runs".into(), init.unchecked_into())
                    .await;
                if let Err(error) = &response
                    && !signal.aborted()
                    && transport.is_bound()
                    && field(error, "retryAt").as_f64().unwrap_or_default() <= Date::now()
                    && matches!(
                        field(error, "name").as_string().as_deref(),
                        Some("AbortError" | "ResearchSessionChangedError")
                    )
                {
                    continue;
                }
                break response;
            };
            if let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) {
                match result {
                    Ok(reply) => {
                        if let Ok(runs) = field(&reply, "runs").dyn_into::<Array>() {
                            view.render_runs(runs);
                        }
                    }
                    Err(error) => show(&view.runs_error, &error_text(view.form.english, &error)),
                }
            }
        });
    }

    fn render_runs(&self, runs: Array) {
        if let Some(document) = self.form.form.owner_document() {
            for run in runs.iter() {
                let Ok(option) = document
                    .create_element("option")
                    .and_then(|node| node.dyn_into::<HtmlOptionElement>().map_err(JsValue::from))
                else {
                    continue;
                };
                let status = self
                    .status_label
                    .call1(&JsValue::UNDEFINED, &field(&run, "status"))
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_else(|| text(&run, "status"));
                option.set_value(&text(&run, "id"));
                option.set_text(&format!("{} · {status}", text(&run, "title")));
                let _ = self.run_choice.append_child(&option);
            }
        }
        let selected = self.imported_run.borrow();
        if runs
            .iter()
            .any(|run| field(&run, "id") == selected.as_str())
        {
            self.run_choice.set_value(&selected);
        }
        self.runs.replace(runs);
    }
}

fn input_lines(value: &str) -> impl Iterator<Item = &str> {
    value
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
}

#[wasm_bindgen]
pub struct ResearchStatementEditor {
    view: Rc<StatementView>,
    _listeners: [Listener; 3],
}

#[wasm_bindgen]
impl ResearchStatementEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        project_id: String,
        owner: String,
        revision: u32,
        on_saved: Function,
        status_label: Function,
    ) -> Result<Self, JsValue> {
        let t = |zh, en| label(english, zh, en);
        root.set_inner_html(&format!(r#"
            <label>{}<select name="run"><option value="">{}</option></select></label>
            <p class="research-error" role="alert" data-runs-error hidden></p>
            <p class="research-field-note" data-project-draft-note></p>
            <label class="research-field"><span>{}</span><textarea name="statement" rows="4" required></textarea></label>
            <label class="research-field"><span>{}</span><textarea name="source" rows="9" class="research-code" spellcheck="false" required></textarea></label>
            <label>{}<select name="environment"><option value="mathlib">mathlib</option><option value="standard">Lean standard</option></select></label>
            <p class="research-field-note" data-statement-origin hidden></p>
            <label class="research-field"><span>{}</span><textarea name="assumptions" rows="2"></textarea></label>
            <label class="research-field"><span>{}</span><textarea name="targets" rows="2" class="research-code" spellcheck="false" placeholder="Main.theorem | Main.lean"></textarea></label>
            <label class="research-check"><input name="confirmed" type="checkbox">{}</label>
            <p class="research-error" role="alert" data-form-error hidden></p>
            <p class="research-status" role="status" data-form-saved hidden></p>
            <button class="button" type="submit">{}</button>
        "#,
            t("从我的已有运行导入原题（可选）", "Import the statement from one of my runs (optional)"),
            t("直接填写新陈述", "Write a new statement"),
            t("自然语言 / TeX 原题", "Original statement / TeX"),
            t("完整 Lean 源码", "Complete Lean source"),
            t("证明环境", "Proof environment"),
            t("前提，每行一条", "Assumptions, one per line"),
            t("目标声明，每行：限定名 | 文件", "Target declarations, one per line: qualified name | file"),
            t("我已核对自然语言题意与 Lean 陈述一致", "I have checked that the Lean statement matches the intended problem"),
            t("保存新版本", "Save new version"),
        ));
        let scope: Array = [owner.as_str(), &project_id, "statement", "", ""]
            .into_iter()
            .map(JsValue::from)
            .collect();
        let key = format!(
            "{DRAFT_SCHEMA}.{}",
            String::from(encode_uri_component(&String::from(JSON::stringify(
                &scope
            )?)))
        );
        let storage = web_sys::window().and_then(|window| window.session_storage().ok().flatten());
        let restored = stored(storage.as_ref(), &key).filter(|saved| {
            saved.schema == DRAFT_SCHEMA
                && saved.owner == owner
                && matches!(saved.value.environment.as_str(), "standard" | "mathlib")
        });
        let view = Rc::new(StatementView {
            form: Form::new(
                &root,
                english,
                transport,
                format!("{}/versions", endpoint(&project_id)),
            )?,
            owner,
            revision: Cell::new(revision),
            draft_revision: RefCell::default(),
            draft_key: key,
            storage,
            persisted: Cell::new(restored.is_some()),
            note: element(&root, "[data-project-draft-note]")?.dyn_into()?,
            origin: element(&root, "[data-statement-origin]")?.dyn_into()?,
            runs_error: element(&root, "[data-runs-error]")?.dyn_into()?,
            run_choice: element(&root, "[name=run]")?.dyn_into()?,
            runs: RefCell::new(Array::new()),
            imported_run: RefCell::default(),
            formalization_id: RefCell::default(),
            environment_digest: RefCell::default(),
            statement: element(&root, "[name=statement]")?.dyn_into()?,
            source: element(&root, "[name=source]")?.dyn_into()?,
            environment: element(&root, "[name=environment]")?.dyn_into()?,
            assumptions: element(&root, "[name=assumptions]")?.dyn_into()?,
            targets: element(&root, "[name=targets]")?.dyn_into()?,
            confirmed: element(&root, "[name=confirmed]")?.dyn_into()?,
            on_saved,
            status_label,
        });
        view.note(restored.is_some());
        if let Some(restored) = restored {
            view.draft_revision.replace(restored.revision);
            view.apply(restored.value);
        }
        let weak = Rc::downgrade(&view);
        let save = Listener::new(root.clone().into(), "submit", move |event| {
            event.prevent_default();
            if let Some(view) = weak.upgrade()
                && let Err(error) = view.save()
            {
                view.form.show_error(&error);
            }
        })?;
        let listen = |event_name, tag| {
            let weak = Rc::downgrade(&view);
            Listener::new(root.clone().into(), event_name, move |event| {
                let Some(view) = weak.upgrade() else {
                    return;
                };
                let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                else {
                    return;
                };
                if (target.tag_name() == "TEXTAREA") == tag
                    && let Some(name) = target.get_attribute("name")
                    && let Err(error) = view.change(&name)
                {
                    view.form.show_error(&error);
                }
            })
        };
        let input = listen("input", true)?;
        let change = listen("change", false)?;
        view.runs();
        Ok(Self {
            view,
            _listeners: [save, input, change],
        })
    }

    pub fn update(&self, revision: u32) {
        self.view.revision.set(revision);
    }
}
