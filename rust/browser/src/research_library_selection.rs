use crate::{
    browser::Listener,
    markup_text::escape_html as escape,
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Array, Function, JSON, Promise, encode_uri_component};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, future_to_promise, spawn_local};
use web_sys::{AbortController, AbortSignal, Element, HtmlElement, HtmlSelectElement, RequestInit};

#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    asset_id: String,
    version: String,
    name: String,
    href: String,
}

struct View {
    root: Element,
    english: bool,
    transport: ResearchTransport,
    action: Function,
    selection: RefCell<Vec<Release>>,
    environment: HtmlSelectElement,
    outcome: HtmlElement,
    error: HtmlElement,
    validated: RefCell<Option<(String, String)>>,
    active: RefCell<Option<AbortController>>,
    busy: Cell<bool>,
}

impl View {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn init(&self) -> Result<(), JsValue> {
        for (selector, label) in [
            (
                "[data-selection-environment]",
                self.text("目标环境", "Target environment"),
            ),
            (
                "[data-selection-open]",
                self.text("带入工作台", "Open in workbench"),
            ),
            ("[data-selection-clear]", self.text("清空", "Clear")),
            (
                "[data-selection-details] summary",
                self.text("查看固定配置身份", "View fixed configuration identity"),
            ),
            (
                "[data-selection-env-label]",
                self.text("环境", "Environment"),
            ),
            (
                "[data-selection-digest-label]",
                self.text("配置摘要", "Digest"),
            ),
        ] {
            element(&self.root, selector)?.set_text_content(Some(label));
        }
        self.root.set_attribute(
            "aria-label",
            self.text("研究配置选择", "Research configuration selection"),
        )?;
        self.render_state()
    }

    fn update(&self, data: &JsValue) -> Result<(), JsValue> {
        let values: Vec<Release> = serde_json::from_str(&String::from(JSON::stringify(data)?))
            .map_err(|err| err.to_string())?;
        let changed = {
            let previous = self.selection.borrow();
            if *previous == values {
                return Ok(());
            }
            !previous
                .iter()
                .map(|r| (&r.asset_id, &r.version))
                .eq(values.iter().map(|r| (&r.asset_id, &r.version)))
        };
        self.selection.replace(values);
        if changed {
            self.reset();
        }
        let values = self.selection.borrow();
        let heading = format!(
            "{} ({})",
            self.text("研究配置选择", "Research configuration selection"),
            values.len()
        );
        element(&self.root, "h2")?.set_text_content(Some(&heading));
        let mut rows = String::new();
        for (index, release) in values.iter().enumerate() {
            write!(rows, r#"<li class="research-list-item"><div class="research-actions"><a href="{}">{} · {}</a><button type="button" class="text-button" data-selection-remove="{index}">{}</button></div></li>"#,
                escape(&release.href), escape(&release.name), escape(&release.version), self.text("移除", "Remove"),
            ).unwrap();
        }
        element(&self.root, ".research-list")?.set_inner_html(&rows);
        self.render_state()
    }

    fn reset(&self) {
        if let Some(controller) = self.active.take() {
            controller.abort();
        }
        self.busy.set(false);
        self.validated.take();
        self.show_error(None);
    }

    fn show_error(&self, error: Option<&str>) {
        self.error.set_hidden(error.is_none());
        self.error.set_text_content(error);
    }

    fn render_state(&self) -> Result<(), JsValue> {
        let busy = self.busy.get();
        let controls = self.root.query_selector_all("button, select")?;
        for index in 0..controls.length() {
            if let Some(node) = controls
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                node.toggle_attribute_with_force("disabled", busy)?;
            }
        }
        let check = element(&self.root, "[data-selection-check]")?;
        check.set_text_content(Some(if busy {
            self.text("正在检查…", "Checking…")
        } else {
            self.text("检查组合", "Check configuration")
        }));
        let validated = self.validated.borrow();
        self.outcome.set_text_content(Some(if validated.is_some() {
            self.text(
                "组合检查通过，版本与依赖已固定。",
                "Configuration checked. Versions and dependencies are fixed.",
            )
        } else {
            self.text(
                "检查依赖、环境和研究规则后带入工作台。",
                "Check dependencies, environment and research rules before opening the workbench.",
            )
        }));
        element(&self.root, "[data-selection-details]")?
            .toggle_attribute_with_force("hidden", validated.is_none())?;
        if let Some((environment, digest)) = validated.as_ref() {
            element(&self.root, "[data-selection-env-value]")?.set_text_content(Some(environment));
            element(&self.root, "[data-selection-digest-value]")?.set_text_content(Some(digest));
        }
        Ok(())
    }

    fn check(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.busy.get() || self.selection.borrow().is_empty() {
            return Ok(());
        }
        self.reset();
        let controller = AbortController::new()?;
        let signal = controller.signal();
        self.active.replace(Some(controller));
        self.busy.set(true);
        self.render_state()?;
        let transport = self.transport.clone();
        let english = self.english;
        let selection = self.selection.borrow().clone();
        let environment = self.environment.value();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = validate(&transport, &signal, english, selection, &environment).await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.active.take();
            view.busy.set(false);
            match result {
                Ok(value) => {
                    let item = field(&value, "item");
                    let environment = field(&item, "environment")
                        .as_string()
                        .unwrap_or(environment);
                    let digest = field(&item, "digest").as_string().unwrap_or_default();
                    view.validated.replace(Some((environment, digest)));
                }
                Err(cause) => view.show_error(Some(&error_text(&cause, english))),
            }
            let _ = view.render_state();
        });
        Ok(())
    }

    fn perform(&self, action: &str, value: &JsValue) -> Result<(), JsValue> {
        self.action
            .call2(&JsValue::UNDEFINED, &action.into(), value)?;
        Ok(())
    }
}

async fn validate(
    transport: &ResearchTransport,
    signal: &AbortSignal,
    english: bool,
    selection: Vec<Release>,
    environment: &str,
) -> Result<JsValue, JsValue> {
    let reads = Array::new();
    for release in selection {
        let url = format!(
            "/api/research/library/{}/releases/{}",
            String::from(encode_uri_component(&release.asset_id)),
            String::from(encode_uri_component(&release.version))
        );
        let transport = transport.clone();
        let signal = signal.clone();
        reads.push(&future_to_promise(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            transport.request(url, options.unchecked_into()).await
        }));
    }
    let releases: Array = JsFuture::from(Promise::all(&reads)).await?.unchecked_into();
    let mut agent = None;
    let mut skills = Vec::new();
    let mut libraries = Vec::new();
    for entry in releases.iter() {
        let item = field(&entry, "item");
        let release = serde_json::from_str::<Value>(&String::from(JSON::stringify(&item)?))
            .map_err(|err| err.to_string())?;
        let reference = json!({"assetId":release["assetId"],"version":release["version"],"digest":release["digest"]});
        match release["type"].as_str() {
            Some("agent") if agent.is_some() => {
                return Err(if english {
                    "Choose one agent for a research run. Remove the additional agent."
                } else {
                    "一次研究只能选择一个 Agent，请移除多余配置。"
                }
                .into());
            }
            Some("agent") => agent = Some(reference),
            Some("skill") => skills.push(reference),
            _ => libraries.push(reference),
        }
    }
    let mut selection = json!({"skills":skills,"libraries":libraries});
    if let Some(agent) = agent {
        selection["agent"] = agent;
    }
    let body = json!({"environment":environment,"selection":selection}).to_string();
    let options = RequestInit::new();
    options.set_method("POST");
    options.set_body_opt_str(Some(&body));
    options.set_signal(Some(signal));
    transport
        .request(
            "/api/research/configuration".into(),
            options.unchecked_into(),
        )
        .await
}

fn error_text(error: &JsValue, english: bool) -> String {
    field(error, "message")
        .as_string()
        .or_else(|| error.as_string())
        .unwrap_or_else(|| {
            if english {
                "Request failed. Please retry."
            } else {
                "请求失败，请重试。"
            }
            .into()
        })
}

#[wasm_bindgen]
pub struct ResearchLibrarySelection {
    view: Rc<View>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchLibrarySelection {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        action: Function,
    ) -> Result<Self, JsValue> {
        root.set_inner_html(r#"<h2></h2><ul class="research-list"></ul>
            <div class="research-selection"><div><label class="research-field"><span data-selection-environment></span>
            <select><option value="mathlib">mathlib</option><option value="standard">Lean standard</option></select></label>
            <p data-selection-outcome></p></div>
            <div class="research-actions"><button class="button" type="button" data-selection-check></button>
            <button class="button button-primary" type="button" data-selection-open></button>
            <button class="text-button" type="button" data-selection-clear></button></div></div>
            <p class="research-error" role="alert" hidden></p>
            <details data-selection-details hidden><summary></summary>
            <dl class="research-facts"><div><dt data-selection-env-label></dt><dd data-selection-env-value></dd></div>
            <div><dt data-selection-digest-label></dt><dd data-selection-digest-value></dd></div></dl></details>"#);
        let view = Rc::new(View {
            environment: element(&root, "select")?.dyn_into()?,
            outcome: element(&root, "[data-selection-outcome]")?.dyn_into()?,
            error: element(&root, "[role=alert]")?.dyn_into()?,
            root,
            english,
            transport: transport.clone(),
            action,
            selection: RefCell::default(),
            validated: RefCell::default(),
            active: RefCell::default(),
            busy: Cell::default(),
        });
        view.init()?;
        let target = Rc::downgrade(&view);
        let click = Listener::new(view.root.clone().into(), "click", move |event| {
            let Some(view) = target.upgrade().filter(|view| !view.busy.get()) else {
                return;
            };
            let Some(button) = event
                .target()
                .and_then(|node| node.dyn_into::<Element>().ok())
                .and_then(|node| node.closest("button").ok().flatten())
            else {
                return;
            };
            let result = if button.has_attribute("data-selection-check") {
                view.check()
            } else if button.has_attribute("data-selection-clear") {
                view.perform("clear", &JsValue::UNDEFINED)
            } else if button.has_attribute("data-selection-open") {
                let environment = view
                    .validated
                    .borrow()
                    .as_ref()
                    .map(|(env, _)| env.clone())
                    .unwrap_or_else(|| view.environment.value());
                view.perform("open", &environment.into())
            } else if let Some(index) = button
                .get_attribute("data-selection-remove")
                .and_then(|index| index.parse::<u32>().ok())
            {
                view.perform("remove", &index.into())
            } else {
                Ok(())
            };
            if let Err(error) = result {
                view.show_error(Some(&error_text(&error, view.english)));
            }
        })?;
        let target = Rc::downgrade(&view);
        let change = Listener::new(view.environment.clone().into(), "change", move |_| {
            if let Some(view) = target.upgrade() {
                view.reset();
                let _ = view.render_state();
            }
        })?;
        Ok(Self {
            view,
            _listeners: [click, change],
        })
    }

    pub fn update_group(&self, values: &JsValue) -> Result<(), JsValue> {
        self.view.update(values)
    }
}

impl Drop for ResearchLibrarySelection {
    fn drop(&mut self) {
        self.view.reset();
    }
}
