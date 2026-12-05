use crate::{
    browser::Listener,
    research_mutation::ResearchMutation,
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Function, Object, encode_uri_component};
use serde::Deserialize;
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
    RequestInit,
};

const GRANTS: [(&str, &str, &str); 4] = [
    ("guidance", "数学指导", "Guidance"),
    ("edit", "计划修改", "Plan edit"),
    ("approve", "计划批准", "Plan approval"),
    ("proof", "候选证明", "Proof submission"),
];

#[derive(Deserialize)]
struct Permissions {
    revision: u32,
    exposure: String,
    grants: std::collections::HashMap<String, bool>,
}

struct View {
    english: bool,
    transport: ResearchTransport,
    endpoint: String,
    run: String,
    statement: String,
    refresh: Function,
    latest: RefCell<Permissions>,
    baseline: Cell<u32>,
    saving: Cell<bool>,
    mutation: RefCell<ResearchMutation>,
    lifetime: AbortController,
    exposure: HtmlSelectElement,
    grants: Vec<(&'static str, HtmlInputElement)>,
    changed: HtmlElement,
    error: HtmlElement,
    saved: HtmlElement,
    reload: HtmlButtonElement,
    submit: HtmlButtonElement,
}

fn label<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

impl View {
    fn stale(&self) -> bool {
        self.baseline.get() < self.latest.borrow().revision
    }

    fn controls(&self) {
        self.changed.set_hidden(!self.stale());
        self.submit.set_disabled(self.saving.get() || self.stale());
        self.reload.set_disabled(self.saving.get());
    }

    fn load_latest(&self) {
        let latest = self.latest.borrow();
        self.exposure.set_value(&latest.exposure);
        for (name, input) in &self.grants {
            input.set_checked(latest.grants.get(*name).copied().unwrap_or(false));
        }
        self.baseline.set(latest.revision);
        self.error.set_hidden(true);
        self.saved.set_hidden(true);
        drop(latest);
        self.controls();
    }

    fn show_error(&self, cause: &JsValue) {
        let message = if field(cause, "name") == "AbortError" {
            label(
                self.english,
                "登录状态已更新，请重试。当前输入已保留。",
                "Your sign-in was renewed. Please retry. Your input is preserved.",
            )
            .into()
        } else {
            field(cause, "message").as_string().unwrap_or_else(|| {
                label(
                    self.english,
                    "请求失败，请重试。",
                    "Request failed. Please retry.",
                )
                .into()
            })
        };
        self.error.set_text_content(Some(&message));
        self.error.set_hidden(false);
    }

    fn save(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.stale() || self.saving.get() {
            return Ok(());
        }
        let grants: serde_json::Map<_, _> = self
            .grants
            .iter()
            .map(|(name, input)| (name.to_string(), input.checked().into()))
            .collect();
        let input: Object = js_sys::JSON::parse(
            &json!({
                "runId": self.run,
                "statementVersionId": self.statement,
                "exposure": self.exposure.value(),
                "grants": grants,
                "expectedRevision": self.baseline.get(),
            })
            .to_string(),
        )?
        .unchecked_into();
        let Some(packet) =
            self.mutation
                .borrow_mut()
                .begin("POST".into(), self.endpoint.clone(), &input)?
        else {
            return Ok(());
        };
        self.saving.set(true);
        self.controls();
        self.error.set_hidden(true);
        self.saved.set_hidden(true);
        let weak = Rc::downgrade(self);
        let signal = self.lifetime.signal();
        let transport = self.transport.clone();
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_method(&packet.method);
            options.set_body_opt_str(Some(&packet.body));
            options.set_signal(Some(&signal));
            let result = transport
                .request(packet.url, options.unchecked_into())
                .await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.mutation.borrow_mut().finish(
                result.is_ok(),
                result
                    .as_ref()
                    .err()
                    .and_then(|cause| field(cause, "status").as_f64().map(|status| status as u16)),
            );
            view.saving.set(false);
            match result {
                Ok(response) => {
                    if let Some(revision) = field(&field(&response, "item"), "revision").as_f64() {
                        view.baseline.set(revision as u32);
                    }
                    view.saved.set_hidden(false);
                    let _ = view.refresh.call0(&JsValue::UNDEFINED);
                }
                Err(cause) => view.show_error(&cause),
            }
            view.controls();
        });
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchRunSharing {
    view: Rc<View>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchRunSharing {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        project: String,
        run: String,
        statement: String,
        data: &str,
        refresh: Function,
    ) -> Result<Self, JsValue> {
        let latest: Permissions = serde_json::from_str(data).map_err(|error| error.to_string())?;
        let text = |zh: &'static str, en: &'static str| label(english, zh, en);
        let grants = GRANTS.iter().map(|(name, zh, en)| format!(
            r#"<label class="research-check"><input type="checkbox" name="{name}">{}</label>"#,
            text(zh, en),
        )).collect::<String>();
        root.set_inner_html(&format!(r#"
            <summary>{}</summary>
            <form class="research-form">
                <label>{}<select><option value="members">{}</option><option value="public">{}</option></select></label>
                {grants}
                <p class="research-status" role="status" data-sharing-changed hidden>{} <button class="text-button" type="button">{}</button></p>
                <p class="research-error" role="alert" hidden></p>
                <p class="research-status" role="status" data-sharing-saved hidden>{}</p>
                <button class="button" type="submit">{}</button>
            </form>"#,
            text("调整此运行的共享与授权", "Edit run sharing and permissions"),
            text("可见范围", "Visibility"),
            text("项目成员", "Project members"),
            text("公开概况与分享结果", "Public summary and shared results"),
            text("项目已有更新。当前输入已保留，请载入最新授权并核对后保存。", "The project has changed. Your input is preserved. Load and review the latest permissions before saving."),
            text("载入最新授权", "Load latest permissions"),
            text("已保存。", "Saved."),
            text("保存运行授权", "Save run permissions"),
        ));
        let inputs = GRANTS
            .iter()
            .map(|(name, _, _)| {
                Ok((
                    *name,
                    element(&root, &format!("[name={name}]"))?.dyn_into()?,
                ))
            })
            .collect::<Result<_, JsValue>>()?;
        let view = Rc::new(View {
            english,
            transport: transport.clone(),
            endpoint: format!(
                "/api/research/theorems/{}/runs",
                String::from(encode_uri_component(&project))
            ),
            run,
            statement,
            refresh,
            baseline: Cell::new(latest.revision),
            latest: RefCell::new(latest),
            saving: Cell::new(false),
            mutation: RefCell::default(),
            lifetime: AbortController::new()?,
            exposure: element(&root, "select")?.dyn_into()?,
            grants: inputs,
            changed: element(&root, "[data-sharing-changed]")?.dyn_into()?,
            error: element(&root, "[role=alert]")?.dyn_into()?,
            saved: element(&root, "[data-sharing-saved]")?.dyn_into()?,
            reload: element(&root, "button[type=button]")?.dyn_into()?,
            submit: element(&root, "button[type=submit]")?.dyn_into()?,
        });
        view.load_latest();
        let weak = Rc::downgrade(&view);
        let submit = Listener::new(element(&root, "form")?.into(), "submit", move |event| {
            event.prevent_default();
            if let Some(view) = weak.upgrade()
                && let Err(error) = view.save()
            {
                view.show_error(&error);
            }
        })?;
        let weak = Rc::downgrade(&view);
        let reload = Listener::new(view.reload.clone().into(), "click", move |_| {
            if let Some(view) = weak.upgrade() {
                view.load_latest();
            }
        })?;
        Ok(Self {
            view,
            _listeners: [submit, reload],
        })
    }

    pub fn update(&self, data: &str) -> Result<(), JsValue> {
        let latest = serde_json::from_str(data).map_err(|error| error.to_string())?;
        self.view.latest.replace(latest);
        self.view.controls();
        Ok(())
    }
}

impl Drop for ResearchRunSharing {
    fn drop(&mut self) {
        self.view.lifetime.abort();
    }
}
