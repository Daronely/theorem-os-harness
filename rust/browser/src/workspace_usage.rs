use crate::{
    browser::Listener,
    markup_text::{escape_html as escape, text},
    research_mutation::ResearchMutation,
};
use js_sys::{Date, Function, JSON, Number, Object, Promise, Reflect};
use serde::Deserialize;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, AbortSignal, Element, Event, HtmlButtonElement, HtmlElement, HtmlInputElement,
    HtmlSelectElement, UrlSearchParams, Window,
};

const LEDGER: &str = "/api/research/workspace/usage";
const RATES: &str = "/api/research/workspace/rates";
const POLL_MS: f64 = 15_000.;

#[derive(Deserialize)]
struct Ledger {
    groups: Vec<Group>,
    rates: Vec<Rate>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group {
    id: String,
    title: String,
    href: String,
    entries: Vec<Entry>,
    known_tokens: f64,
    attempts: u64,
    accepted_attempts: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    id: String,
    stage: String,
    href: String,
    status: String,
    model: String,
    provider_id: Option<String>,
    tokens: Option<f64>,
    token_limit: Option<f64>,
    started_at: String,
    duration_ms: Option<f64>,
    shared: bool,
    estimate: Option<Estimate>,
}

#[derive(Deserialize)]
struct Estimate {
    amount: f64,
    currency: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Rate {
    provider_id: String,
    model: String,
    currency: String,
    per_million: f64,
}

#[derive(PartialEq)]
struct Model {
    key: String,
    provider: String,
    name: String,
}

struct View {
    root: Element,
    window: Window,
    english: bool,
    authenticated: bool,
    request: Function,
    format: Function,
    rich: Function,
    filter: String,
    selected_model: String,
    models: Vec<Model>,
    ledger: Option<Ledger>,
    previous_json: String,
    fetch: Option<AbortController>,
    lifetime: AbortController,
    timer: Option<i32>,
    tick: Option<Closure<dyn FnMut()>>,
    skipped: bool,
    retry_at: f64,
    mutation: ResearchMutation,
    saving: bool,
}

#[wasm_bindgen]
pub struct WorkspaceUsageView {
    view: Rc<RefCell<View>>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkspaceUsageView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        authenticated: bool,
        request: Function,
        format: Function,
        rich: Function,
    ) -> Result<Self, JsValue> {
        let document = root.owner_document().ok_or("Missing usage document")?;
        let window = document.default_view().ok_or("Missing browser window")?;
        let filter = UrlSearchParams::new_with_str(&window.location().search()?)?
            .get("run")
            .unwrap_or_default();
        root.set_inner_html(&shell(english));
        let view = Rc::new(RefCell::new(View {
            root: root.clone(),
            window,
            english,
            authenticated,
            request,
            format,
            rich,
            filter,
            selected_model: String::new(),
            models: Vec::new(),
            ledger: None,
            previous_json: String::new(),
            fetch: None,
            lifetime: AbortController::new()?,
            timer: None,
            tick: None,
            skipped: false,
            retry_at: 0.,
            mutation: ResearchMutation::new(),
            saving: false,
        }));
        let weak = Rc::downgrade(&view);
        view.borrow_mut().tick = Some(Closure::new(move || {
            if let Some(view) = weak.upgrade() {
                let mut state = view.borrow_mut();
                state.timer.take();
                if state.hidden() {
                    state.skipped = true;
                    return;
                }
                drop(state);
                report(read(&view));
            }
        }));
        let listeners = vec![
            listen(&view, root.clone().into(), "click", |view, event| {
                if target(&event).is_some_and(|node| node.has_attribute("data-usage-retry")) {
                    read(view)?;
                }
                Ok(())
            })?,
            listen(&view, root.clone().into(), "input", |view, event| {
                if target(&event).is_some_and(|node| node.has_attribute("data-usage-price")) {
                    view.borrow().sync_save_button()?;
                }
                Ok(())
            })?,
            listen(&view, root.clone().into(), "change", |view, event| {
                let Some(select) =
                    target(&event).and_then(|node| node.dyn_into::<HtmlSelectElement>().ok())
                else {
                    return Ok(());
                };
                let mut state = view.borrow_mut();
                if select.has_attribute("data-usage-group-filter") {
                    state.filter = select.value();
                    state.render_totals()?;
                } else if select.has_attribute("data-usage-model") {
                    state.selected_model = select.value();
                    state.price_input()?.set_value("");
                    state.render_rate()?;
                }
                Ok(())
            })?,
            listen(&view, root.into(), "submit", |view, event| {
                if target(&event).is_some_and(|node| node.has_attribute("data-usage-rate-form")) {
                    event.prevent_default();
                    save_rate(view)?;
                }
                Ok(())
            })?,
            listen(&view, document.into(), "visibilitychange", |view, _| {
                let mut state = view.borrow_mut();
                if state.hidden() || !state.skipped {
                    return Ok(());
                }
                let remaining = state.retry_at - Date::now();
                state.skipped = false;
                if remaining > 0. {
                    state.schedule(remaining)?;
                } else {
                    drop(state);
                    read(view)?;
                }
                Ok(())
            })?,
        ];
        read(&view)?;
        Ok(Self {
            view,
            _listeners: listeners,
        })
    }
}

impl Drop for WorkspaceUsageView {
    fn drop(&mut self) {
        let mut state = self.view.borrow_mut();
        state.cancel_read();
        state.lifetime.abort();
        let _ = state.mount_titles(false);
        state.root.set_text_content(None);
    }
}

fn listen(
    view: &Rc<RefCell<View>>,
    target: web_sys::EventTarget,
    kind: &'static str,
    callback: impl Fn(&Rc<RefCell<View>>, Event) -> Result<(), JsValue> + 'static,
) -> Result<Listener, JsValue> {
    let weak = Rc::downgrade(view);
    Listener::new(target, kind, move |event| {
        if let Some(view) = weak.upgrade() {
            report(callback(&view, event));
        }
    })
}

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        wasm_bindgen::throw_val(error);
    }
}

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn hide(node: &Element, hidden: bool) {
    node.unchecked_ref::<HtmlElement>().set_hidden(hidden);
}

fn money(value: f64) -> String {
    Number::from(value)
        .to_fixed(4)
        .map(String::from)
        .unwrap_or_default()
}

impl View {
    fn node(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| selector.into())
    }

    fn hidden(&self) -> bool {
        self.root
            .owner_document()
            .is_some_and(|document| document.hidden())
    }

    fn cancel_read(&mut self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
        if let Some(fetch) = self.fetch.take() {
            fetch.abort();
        }
    }

    fn schedule(&mut self, delay: f64) -> Result<(), JsValue> {
        if self.hidden() {
            self.skipped = true;
        } else if let Some(tick) = &self.tick {
            self.timer = Some(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        tick.as_ref().unchecked_ref(),
                        delay.ceil() as i32,
                    )?,
            );
        }
        Ok(())
    }

    fn error_text(&self, error: &JsValue) -> String {
        field(error, "message").as_string().unwrap_or_else(|| {
            text(
                self.english,
                "请求失败，请重试。",
                "Request failed. Please retry.",
            )
            .into()
        })
    }

    fn status(&self, selector: &str, value: &str) -> Result<(), JsValue> {
        let node = self.node(selector)?;
        node.set_text_content(Some(value));
        hide(&node, value.is_empty());
        Ok(())
    }

    fn price_input(&self) -> Result<HtmlInputElement, JsValue> {
        self.node("[data-usage-price]")?
            .dyn_into()
            .map_err(Into::into)
    }

    fn price(&self) -> Result<Option<f64>, JsValue> {
        let input = self.price_input()?;
        let price = input.value_as_number();
        Ok((price.is_finite() && (0.0..=1_000_000.0).contains(&price)).then_some(price))
    }

    fn model(&self) -> Option<&Model> {
        self.models
            .iter()
            .find(|model| model.key == self.selected_model)
    }

    fn sync_save_button(&self) -> Result<(), JsValue> {
        let button = self
            .node("[data-usage-save]")?
            .dyn_into::<HtmlButtonElement>()?;
        button.set_disabled(
            !self.authenticated || self.saving || self.model().is_none() || self.price()?.is_none(),
        );
        Ok(())
    }

    fn formatted(&self, kind: &str, value: JsValue) -> Result<String, JsValue> {
        Ok(self
            .format
            .call2(&JsValue::UNDEFINED, &kind.into(), &value)?
            .as_string()
            .unwrap_or_default())
    }

    fn mount_titles(&self, mount: bool) -> Result<(), JsValue> {
        let nodes = self.root.query_selector_all("[data-usage-title]")?;
        for index in 0..nodes.length() {
            if let Some(node) = nodes.get(index) {
                let title = if mount {
                    node.dyn_ref::<Element>()
                        .and_then(|node| node.get_attribute("data-usage-title"))
                        .into()
                } else {
                    JsValue::UNDEFINED
                };
                self.rich.call2(&JsValue::UNDEFINED, &node, &title)?;
            }
        }
        Ok(())
    }
}

async fn request(
    callback: Function,
    url: &str,
    signal: &AbortSignal,
    body: JsValue,
) -> Result<JsValue, JsValue> {
    let request = callback.call3(&JsValue::UNDEFINED, &url.into(), signal.as_ref(), &body)?;
    JsFuture::from(Promise::resolve(&request)).await
}

fn read(view: &Rc<RefCell<View>>) -> Result<(), JsValue> {
    let (callback, signal) = {
        let mut state = view.borrow_mut();
        state.cancel_read();
        let controller = AbortController::new()?;
        let signal = controller.signal();
        state.fetch = Some(controller);
        state.skipped = false;
        state.retry_at = 0.;
        hide(&state.node("[data-usage-loading]")?, state.ledger.is_some());
        (state.request.clone(), signal)
    };
    let weak = Rc::downgrade(view);
    spawn_local(async move {
        if signal.aborted() {
            return;
        }
        let result = request(callback, LEDGER, &signal, JsValue::UNDEFINED).await;
        if signal.aborted() {
            return;
        }
        let Some(view) = weak.upgrade() else { return };
        let mut state = view.borrow_mut();
        state.fetch = None;
        if let Err(error) = &result
            && field(error, "renewed").as_bool() == Some(true)
        {
            drop(state);
            report(read(&view));
            return;
        }
        report(state.read_finished(result));
    });
    Ok(())
}

impl View {
    fn read_finished(&mut self, result: Result<JsValue, JsValue>) -> Result<(), JsValue> {
        hide(&self.node("[data-usage-loading]")?, true);
        let update = result.and_then(|value| {
            let json = String::from(JSON::stringify(&value)?);
            if json != self.previous_json {
                let ledger = serde_json::from_str(&json).map_err(|_| JsValue::UNDEFINED)?;
                self.ledger = Some(ledger);
                self.previous_json = json;
                self.render_data()?;
            }
            Ok(())
        });
        let message = match update {
            Ok(()) => String::new(),
            Err(error) => {
                self.retry_at = field(&error, "retryAt").as_f64().unwrap_or_default();
                if matches!(field(&error, "status").as_f64(), Some(401. | 403. | 404.)) {
                    self.ledger = None;
                    self.previous_json.clear();
                    self.mount_titles(false)?;
                    self.node("[data-usage-display]")?.set_text_content(None);
                    hide(&self.node("[data-usage-ledger]")?, true);
                    hide(&self.node("[data-usage-rates]")?, true);
                }
                self.error_text(&error)
            }
        };
        self.status("[data-usage-read-error]", &message)?;
        hide(&self.node("[data-usage-retry]")?, message.is_empty());
        self.schedule(POLL_MS.max(self.retry_at - Date::now()))
    }
}

fn save_rate(view: &Rc<RefCell<View>>) -> Result<(), JsValue> {
    let (packet, callback, signal) = {
        let mut state = view.borrow_mut();
        if state.saving || !state.authenticated {
            return Ok(());
        }
        let (Some(model), Some(price)) = (state.model(), state.price()?) else {
            return Ok(());
        };
        let currency = state
            .node("[data-usage-currency]")?
            .dyn_into::<HtmlSelectElement>()?
            .value();
        let input = Object::new();
        Reflect::set(
            &input,
            &"providerId".into(),
            &model.provider.as_str().into(),
        )?;
        Reflect::set(&input, &"model".into(), &model.name.as_str().into())?;
        Reflect::set(&input, &"currency".into(), &currency.into())?;
        Reflect::set(&input, &"perMillion".into(), &price.into())?;
        let Some(packet) = state.mutation.begin("PUT".into(), RATES.into(), &input)? else {
            return Ok(());
        };
        state.saving = true;
        state.status("[data-usage-save-error]", "")?;
        state.status("[data-usage-saved]", "")?;
        state.sync_save_button()?;
        (packet, state.request.clone(), state.lifetime.signal())
    };
    let weak = Rc::downgrade(view);
    spawn_local(async move {
        if signal.aborted() {
            return;
        }
        let result = request(callback, &packet.url, &signal, packet.body.into()).await;
        if signal.aborted() {
            return;
        }
        let Some(view) = weak.upgrade() else { return };
        let mut state = view.borrow_mut();
        state.saving = false;
        let error_status = result
            .as_ref()
            .err()
            .and_then(|error| field(error, "status").as_f64())
            .map(|status| status as u16);
        state.mutation.finish(result.is_ok(), error_status);
        match result {
            Ok(_) => {
                report(state.price_input().map(|input| input.set_value("")));
                report(state.status(
                    "[data-usage-saved]",
                    text(state.english, "已保存。", "Saved."),
                ));
                report(state.sync_save_button());
                drop(state);
                report(read(&view));
            }
            Err(error) => {
                report(state.status("[data-usage-save-error]", &state.error_text(&error)));
                report(state.sync_save_button());
            }
        }
    });
    Ok(())
}

impl View {
    fn render_data(&mut self) -> Result<(), JsValue> {
        let ledger = self.ledger.as_ref().ok_or("Missing usage ledger")?;
        let filter = self
            .node("[data-usage-group-filter]")?
            .dyn_into::<HtmlSelectElement>()?;
        let mut options = format!(
            r#"<option value="">{}</option>"#,
            text(self.english, "全部题目", "All problems")
        );
        for group in &ledger.groups {
            let _ = write!(
                options,
                r#"<option value="{}">{}</option>"#,
                escape(&group.id),
                escape(&group.title)
            );
        }
        if filter.inner_html() != options {
            filter.set_inner_html(&options);
        }

        let mut models = Vec::new();
        for entry in ledger.groups.iter().flat_map(|group| &group.entries) {
            if let Some(provider) = entry
                .provider_id
                .as_ref()
                .filter(|provider| !provider.is_empty())
            {
                let key = serde_json::to_string(&(provider, &entry.model)).unwrap_or_default();
                if !models.iter().any(|model: &Model| model.key == key) {
                    models.push(Model {
                        key,
                        provider: provider.clone(),
                        name: entry.model.clone(),
                    });
                }
            }
        }
        if self.selected_model.is_empty()
            && let Some(first) = models.first()
        {
            self.selected_model.clone_from(&first.key);
        }
        if self.models != models {
            self.models = models;
            let mut options = String::new();
            if !self.selected_model.is_empty() && self.model().is_none() {
                let _ = write!(
                    options,
                    r#"<option value="{}" disabled>{}</option>"#,
                    escape(&self.selected_model),
                    text(
                        self.english,
                        "所选模型已不在账本中，请重新选择",
                        "The selected model is no longer in this ledger. Choose a model."
                    ),
                );
            }
            for model in &self.models {
                let _ = write!(
                    options,
                    r#"<option value="{}">{} · {}</option>"#,
                    escape(&model.key),
                    escape(&model.name),
                    escape(&model.provider)
                );
            }
            let select = self
                .node("[data-usage-model]")?
                .dyn_into::<HtmlSelectElement>()?;
            select.set_inner_html(&options);
            select.set_value(&self.selected_model);
        }
        let has_model = !self.models.is_empty() || !self.selected_model.is_empty();
        hide(&self.node("[data-usage-rate-form]")?, !has_model);
        hide(&self.node("[data-usage-no-model]")?, has_model);
        hide(&self.node("[data-usage-ledger]")?, false);
        hide(&self.node("[data-usage-rates]")?, false);
        self.render_rate()?;
        self.render_totals()
    }

    fn render_rate(&self) -> Result<(), JsValue> {
        let saved = self.model().and_then(|model| {
            self.ledger
                .as_ref()?
                .rates
                .iter()
                .find(|rate| rate.provider_id == model.provider && rate.model == model.name)
        });
        let value = saved
            .map(|rate| {
                format!(
                    "{}: {} {} / {}",
                    text(self.english, "已保存", "Saved"),
                    rate.currency,
                    rate.per_million,
                    text(self.english, "百万 Token", "million tokens")
                )
            })
            .unwrap_or_default();
        self.status("[data-usage-current-rate]", &value)?;
        self.sync_save_button()
    }

    fn render_totals(&self) -> Result<(), JsValue> {
        let Some(ledger) = &self.ledger else {
            return Ok(());
        };
        let t = |zh, en| text(self.english, zh, en);
        let proof = format!("proof:{}", self.filter);
        let groups: Vec<_> = ledger
            .groups
            .iter()
            .filter(|group| {
                self.filter.is_empty()
                    || group.id == self.filter
                    || group.entries.iter().any(|entry| entry.id == proof)
            })
            .collect();
        let select = self
            .node("[data-usage-group-filter]")?
            .dyn_into::<HtmlSelectElement>()?;
        let selected = if self.filter.is_empty() {
            ""
        } else {
            groups
                .first()
                .map(|group| group.id.as_str())
                .unwrap_or(&self.filter)
        };
        if select.value() != selected {
            select.set_value(selected);
        }

        let mut tokens = 0.0;
        let mut entries = 0;
        let mut missing = 0;
        let mut unpriced = 0;
        let mut prices = [None, None];
        for entry in groups.iter().flat_map(|group| &group.entries) {
            entries += 1;
            if let Some(value) = entry.tokens {
                tokens += value;
            } else {
                missing += 1;
            }
            match entry.estimate.as_ref() {
                Some(estimate) => {
                    let index = match estimate.currency.as_str() {
                        "CNY" => Some(0),
                        "USD" => Some(1),
                        _ => None,
                    };
                    if let Some(index) = index {
                        *prices[index].get_or_insert(0.0) += estimate.amount;
                    }
                }
                None => unpriced += 1,
            }
        }
        let scope = if self.filter.is_empty() {
            t("全部题目合计", "All problems combined")
        } else {
            t("所选题目合计", "Selected problem total")
        };
        let estimate = ["CNY", "USD"]
            .iter()
            .zip(prices)
            .filter_map(|(currency, amount)| {
                amount.map(|value| format!("{currency} {}", money(value)))
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let formatted_tokens = self.formatted("tokens", tokens.into())?;
        let mut markup = format!(
            r#"<p data-usage-scope>{scope}</p><div class="workspace-metrics"><div><strong>{}</strong><span>{}</span></div><div><strong>{entries}</strong><span>{}</span></div><div><strong>{missing}</strong><span>{}</span></div></div>"#,
            escape(&formatted_tokens),
            t("已记录 Token", "Recorded tokens"),
            t("阶段记录", "Stage records"),
            t("尚无用量记录", "Usage unavailable"),
        );
        if !estimate.is_empty() {
            let _ = write!(
                markup,
                r#"<p class="workspace-estimate">{}: {estimate} · {unpriced} {}</p>"#,
                t("按你填写的单价估算", "Estimate using your rates"),
                t("条记录未计价", "unpriced records"),
            );
        }
        let _ = write!(
            markup,
            r#"<p class="research-field-note">{}</p>"#,
            t(
                "缺失用量不计为 0。金额使用你填写的综合单价估算，供应商账单以实际计费为准。共享运行只展示证明阶段用量。",
                "Missing usage is not zero. Cost uses the blended rate you enter; your provider’s bill is authoritative. Shared runs include proof-stage usage only."
            ),
        );
        if groups.is_empty() {
            let empty = if self.filter.is_empty() {
                t(
                    "开始一次研究后，用量会随记录更新。",
                    "Usage will appear after you start a research task.",
                )
            } else {
                t(
                    "没有找到这道题的用量记录。",
                    "No usage records were found for this problem.",
                )
            };
            let _ = write!(markup, r#"<p class="research-empty">{empty}</p>"#);
        }
        for group in groups {
            self.group_markup(&mut markup, group)?;
        }
        let content = self.node("[data-usage-display]")?;
        self.mount_titles(false)?;
        content.set_inner_html(&markup);
        self.mount_titles(true)
    }

    fn group_markup(&self, markup: &mut String, group: &Group) -> Result<(), JsValue> {
        let t = |zh, en| text(self.english, zh, en);
        let _ = write!(
            markup,
            r#"<section class="workspace-usage-group"><header><h3><a href="{}" data-usage-title="{}"></a></h3><p>{} Token · {} {} · {} {}</p></header><div class="workspace-table-scroll" tabindex="0" aria-label="{}"><table class="workspace-table"><thead><tr>"#,
            escape(&group.href),
            escape(&group.title),
            escape(&self.formatted("tokens", group.known_tokens.into())?),
            group.attempts,
            t("次证明研究", "proof attempts"),
            group.accepted_attempts,
            t("次验收通过", "accepted"),
            t("分阶段用量", "Usage by stage"),
        );
        for label in [
            t("阶段", "Stage"),
            t("模型", "Model"),
            "Token",
            t("记录时长", "Elapsed time"),
            t("状态", "Status"),
            t("金额估算", "Estimated cost"),
        ] {
            let _ = write!(markup, r#"<th scope="col">{label}</th>"#);
        }
        markup.push_str("</tr></thead><tbody>");
        for entry in &group.entries {
            self.entry_markup(markup, entry)?;
        }
        markup.push_str("</tbody></table></div></section>");
        Ok(())
    }

    fn entry_markup(&self, markup: &mut String, entry: &Entry) -> Result<(), JsValue> {
        let t = |zh, en| text(self.english, zh, en);
        let stage = match entry.stage.as_str() {
            "formalization" => t("形式化", "Formalization"),
            "proof" => t("证明研究", "Proof research"),
            "explanation" => t("证明讲解", "Proof explanation"),
            _ => "",
        };
        let _ = write!(
            markup,
            r#"<tr><td><a href="{}">{stage}</a>"#,
            escape(&entry.href)
        );
        if entry.shared {
            let _ = write!(markup, "<small>{}</small>", t("共享记录", "Shared record"));
        }
        let _ = write!(
            markup,
            "<small>{}</small></td><td>{}",
            escape(&self.formatted("date", entry.started_at.as_str().into())?),
            escape(&entry.model),
        );
        if let Some(provider) = entry
            .provider_id
            .as_ref()
            .filter(|provider| !provider.is_empty())
        {
            let _ = write!(markup, "<small>{}</small>", escape(provider));
        }
        markup.push_str("</td><td>");
        if let Some(tokens) = entry.tokens {
            markup.push_str(&escape(&self.formatted("tokens", tokens.into())?));
        } else {
            markup.push_str(t("未记录", "Unavailable"));
        }
        if let Some(limit) = entry.token_limit.filter(|limit| *limit != 0.0) {
            let _ = write!(
                markup,
                "<small>{} {}</small>",
                t("上限", "Limit"),
                escape(&self.formatted("tokens", limit.into())?)
            );
        }
        let duration = match entry.duration_ms {
            Some(value) => self.formatted("duration", value.into())?,
            None => "—".into(),
        };
        let status = evidence_status(self.english, &entry.status);
        let status = status.map(str::to_string).map_or_else(
            || self.formatted("status", entry.status.as_str().into()),
            Ok,
        )?;
        let estimate = entry
            .estimate
            .as_ref()
            .map(|price| format!("≈ {} {}", price.currency, money(price.amount)))
            .unwrap_or_else(|| "—".into());
        let _ = write!(
            markup,
            r#"</td><td>{}</td><td><span class="research-state" data-state="{}">{}</span></td><td>{}</td></tr>"#,
            escape(&duration),
            escape(&entry.status),
            escape(&status),
            escape(&estimate),
        );
        Ok(())
    }
}

fn evidence_status(english: bool, status: &str) -> Option<&'static str> {
    let t = |zh, en| text(english, zh, en);
    Some(match status {
        "accepted" => t("验收通过", "Accepted"),
        "confirmed" => t("已确认", "Confirmed"),
        "approved" => t("审核通过", "Approved"),
        "checked" => t("检查通过", "Checked"),
        "applied" => t("已应用", "Applied"),
        "recorded" => t("已记录", "Recorded"),
        "goal" => t("原题目标", "Original goal"),
        "lemma" => t("辅助引理", "Helper lemma"),
        "research" => t("研究任务", "Research task"),
        "sketch" => t("证明思路", "Proof sketch"),
        "evaluated_passed" => t("完整原题验收通过", "Full problem accepted"),
        "limit_reached" => t("达到预算后结束", "Stopped at the budget limit"),
        "evaluated_failed" | "evaluated_rejected" => t("验收未通过", "Acceptance failed"),
        _ => return None,
    })
}

fn shell(english: bool) -> String {
    let t = |zh, en| text(english, zh, en);
    format!(
        r#"<section class="research-panel">
<div class="research-section-head"><div><h2>{}</h2><p>{}</p></div></div>
<p class="research-error" role="alert" data-usage-read-error hidden></p>
<button type="button" class="button" data-usage-retry hidden>{}</button>
<p role="status" data-usage-loading>{}</p>
<div data-usage-ledger hidden>
<label class="workspace-select">{}<select data-usage-group-filter></select></label>
<div data-usage-display></div>
</div>
</section>
<section class="research-panel" data-usage-rates hidden>
<div class="research-section-head"><div><h2>{}</h2></div></div>
<details>
<summary>{}</summary>
<form class="research-form" data-usage-rate-form hidden>
<label>{}<select data-usage-model></select></label>
<p data-usage-current-rate hidden></p>
<div class="research-form-row">
<label>{}<input type="number" step="any" min="0" max="1000000" data-usage-price required></label>
<label>{}<select data-usage-currency><option value="CNY">CNY</option><option value="USD">USD</option></select></label>
</div>
<button class="button" type="submit" data-usage-save disabled>{}</button>
<p class="research-error" role="alert" data-usage-save-error hidden></p>
<p class="research-status" role="status" data-usage-saved hidden></p>
</form>
<p class="research-empty" data-usage-no-model hidden>{}</p>
</details>
</section>"#,
        t("研究用量", "Research usage"),
        t(
            "形式化、历次证明和讲解分别记账。同一道题的共享运行只计一次。",
            "Formalization, proof attempts and explanations are counted separately. Shared runs are counted once."
        ),
        t("重新读取", "Try again"),
        t("正在汇总…", "Loading usage…"),
        t("题目", "Problem"),
        t("模型单价", "Model rates"),
        t(
            "填写综合单价，查看金额估算",
            "Enter a blended rate to estimate cost"
        ),
        t("模型与服务商", "Model and provider"),
        t("每百万 Token 综合单价", "Blended price per million tokens"),
        t("币种", "Currency"),
        t("保存单价", "Save rate"),
        t(
            "有模型用量记录后，可以填写单价。",
            "Rates can be set once a model appears in your records."
        ),
    )
}
