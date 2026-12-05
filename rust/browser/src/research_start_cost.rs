use crate::{browser::Listener, browser_translate::translated, markup_text::escape_html};
use js_sys::{Array, Function, Intl, JsString, Number, Object, Promise, Reflect};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlSelectElement,
};

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

#[wasm_bindgen]
#[allow(deprecated)]
pub fn parse_research_rate(raw: &str) -> Option<f64> {
    if JsString::from(raw).trim().length() == 0 {
        return None;
    }
    let rate = Number::new(&raw.into()).value_of();
    (0.0..=1_000_000.0).contains(&rate).then_some(rate)
}

#[wasm_bindgen]
pub fn estimate_research_amounts(tokens: &[f64], rate: f64) -> Option<Vec<f64>> {
    if !rate.is_finite()
        || rate < 0.0
        || tokens
            .iter()
            .any(|&value| !(1.0..=MAX_SAFE_INTEGER).contains(&value) || value.fract() != 0.0)
    {
        return None;
    }
    Some(
        tokens
            .iter()
            .map(|count| (count / 1_000_000.0) * rate)
            .collect(),
    )
}

#[wasm_bindgen]
pub struct ResearchStartCostView {
    state: Rc<RefCell<State>>,
    _listeners: Vec<Listener>,
}

struct View {
    section: Element,
    rate: HtmlInputElement,
    currency: HtmlSelectElement,
    save: HtmlButtonElement,
    limit: HtmlButtonElement,
    figures: HtmlElement,
    unavailable: HtmlElement,
    invalid: HtmlElement,
    error: HtmlElement,
    error_text: Element,
    notice: HtmlElement,
}

struct State {
    view: View,
    provider: String,
    model: String,
    account: bool,
    request: Function,
    adjust: Function,
    translate: Function,
    money: Function,
    english: bool,
    formalization: Option<f64>,
    proof: f64,
    locked: bool,
    can_adjust: bool,
    edited: bool,
    busy: bool,
    loading: Option<AbortController>,
}

#[wasm_bindgen]
impl ResearchStartCostView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        provider: String,
        model: String,
        account: bool,
        locale: &str,
        translate: Function,
        request: Function,
        adjust: Function,
    ) -> Result<Self, JsValue> {
        let view = View::new(&root, &provider, &model, account, &translate)?;
        let options = Object::new();
        Reflect::set(&options, &"minimumFractionDigits".into(), &2.into())?;
        Reflect::set(&options, &"maximumFractionDigits".into(), &4.into())?;
        let locales = Array::of1(&JsValue::from_str(locale));
        let money = Intl::NumberFormat::new(&locales, &options).format();
        let state = Rc::new(RefCell::new(State {
            view,
            provider,
            model: String::from(JsString::from(model).trim()),
            account,
            request,
            adjust,
            translate,
            money,
            english: locale == "en-US",
            formalization: None,
            proof: 0.0,
            locked: false,
            can_adjust: false,
            edited: false,
            busy: false,
            loading: None,
        }));
        let section = state.borrow().view.section.clone();
        let rate = state.borrow().view.rate.clone();
        let currency = state.borrow().view.currency.clone();
        let listeners = vec![
            Listener::new(rate.into(), "input", {
                let state = Rc::clone(&state);
                move |_| state.borrow_mut().edited()
            })?,
            Listener::new(currency.into(), "change", {
                let state = Rc::clone(&state);
                move |_| state.borrow_mut().edited()
            })?,
            Listener::new(section.into(), "click", {
                let state = Rc::clone(&state);
                move |event| {
                    let Some(button) = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlButtonElement>().ok())
                    else {
                        return;
                    };
                    if button.disabled() {
                        return;
                    }
                    if button.has_attribute("data-start-rate-save") {
                        save(&state);
                    } else if button.has_attribute("data-start-rate-reload") {
                        load(&state);
                    } else if button.has_attribute("data-cost-set-limit") {
                        let adjust = state.borrow().adjust.clone();
                        let _ = adjust.call0(&JsValue::UNDEFINED);
                    }
                }
            })?,
        ];
        if account {
            load(&state);
        } else {
            state.borrow().render();
        }
        Ok(Self {
            state,
            _listeners: listeners,
        })
    }

    pub fn update(&self, formalization: Option<f64>, proof: f64, locked: bool, can_adjust: bool) {
        let mut state = self.state.borrow_mut();
        if (
            state.formalization,
            state.proof,
            state.locked,
            state.can_adjust,
        ) == (formalization, proof, locked, can_adjust)
        {
            return;
        }
        state.formalization = formalization;
        state.proof = proof;
        state.locked = locked;
        state.can_adjust = can_adjust;
        state.render();
    }
}

impl Drop for ResearchStartCostView {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(load) = state.loading.take() {
            load.abort();
        }
        state.view.section.remove();
    }
}

impl View {
    fn new(
        root: &HtmlElement,
        provider: &str,
        model: &str,
        account: bool,
        translate: &Function,
    ) -> Result<Self, JsValue> {
        let label = |key| escape_html(&translated(translate, key, &[]));
        let save = if account {
            String::new()
        } else {
            format!(
                "<p>{}</p>",
                label("登录前也可估算；登录后可以将单价保存到账号。")
            )
        };
        let model = if model.is_empty() {
            label("尚未选择模型")
        } else {
            escape_html(model)
        };
        root.set_inner_html(&format!(
            r#"<section class="research-start-cost" data-start-cost>
  <div class="research-start-cost-summary" aria-live="polite">
    <strong>{heading}</strong><div data-cost-figures hidden></div><p data-cost-unavailable hidden></p>
    <button type="button" class="text-button" data-cost-set-limit hidden>{limit}</button>
  </div>
  <details data-start-rate>
    <summary>{set_rate}</summary>
    <p class="research-start-cost-model">{provider} · {model}</p>
    <div class="research-start-cost-fields">
      <label>{price}<input data-start-rate-value type="number" min="0" max="1000000" step="any"></label>
      <label>{currency}<select data-start-rate-currency><option>CNY</option><option>USD</option></select></label>
    </div>
    <p role="alert" data-rate-invalid hidden>{invalid}</p>
    <button type="button" class="text-button" data-start-rate-save hidden></button>{save}
  </details>
  <p class="research-start-cost-note">{note}</p>
  <p role="alert" data-rate-error hidden><span></span> <button type="button" class="text-button" data-start-rate-reload>{reload}</button></p>
  <p role="status" data-start-rate-saved hidden></p>
</section>"#,
            heading = label("按本次 Token 上限估算"),
            limit = label("设置 Token 上限"),
            set_rate = label("设置模型单价"),
            provider = escape_html(provider),
            price = label("每百万 Token 综合单价"),
            currency = label("币种"),
            invalid = label("请输入 0 到 1000000 之间的有效单价。"),
            note = label("采用你填写的综合单价；实际费用以服务商账单为准，在途请求可能超过 Token 上限。"),
            reload = label("重新读取单价"),
        ));
        fn get<T: JsCast>(root: &HtmlElement, selector: &str) -> Result<T, JsValue> {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))?
                .dyn_into()
                .map_err(Into::into)
        }
        Ok(Self {
            section: get(root, "[data-start-cost]")?,
            rate: get(root, "[data-start-rate-value]")?,
            currency: get(root, "[data-start-rate-currency]")?,
            save: get(root, "[data-start-rate-save]")?,
            limit: get(root, "[data-cost-set-limit]")?,
            figures: get(root, "[data-cost-figures]")?,
            unavailable: get(root, "[data-cost-unavailable]")?,
            invalid: get(root, "[data-rate-invalid]")?,
            error: get(root, "[data-rate-error]")?,
            error_text: get(root, "[data-rate-error] > span")?,
            notice: get(root, "[data-start-rate-saved]")?,
        })
    }
}

impl State {
    fn text(&self, key: &str) -> String {
        translated(&self.translate, key, &[])
    }

    fn edited(&mut self) {
        self.edited = true;
        self.view.notice.set_hidden(true);
        self.render();
    }

    fn error(&self, error: Option<JsValue>) {
        self.view.error.set_hidden(error.is_none());
        self.view
            .error_text
            .set_text_content(error.as_ref().and_then(JsValue::as_string).as_deref());
    }

    fn render(&self) {
        let input = self.view.rate.value();
        let rate = parse_research_rate(&input);
        let tokens: Vec<_> = self.formalization.into_iter().chain([self.proof]).collect();
        let amounts = rate.and_then(|rate| estimate_research_amounts(&tokens, rate));
        let view = &self.view;
        view.figures.set_hidden(amounts.is_none());
        view.unavailable.set_hidden(amounts.is_some());
        view.limit
            .set_hidden(amounts.is_some() || rate.is_none() || !self.can_adjust);
        view.limit.set_disabled(self.locked);
        view.invalid.set_hidden(input.is_empty() || rate.is_some());
        view.rate.set_disabled(self.locked || self.busy);
        view.currency.set_disabled(self.locked || self.busy);
        view.save.set_hidden(!self.account);
        view.save.set_disabled(
            self.locked
                || self.busy
                || rate.is_none()
                || self.model.is_empty()
                || self.provider.is_empty(),
        );
        view.save.set_text_content(Some(&self.text(if self.busy {
            "正在保存…"
        } else {
            "保存单价到账号"
        })));
        if let Some(amounts) = amounts {
            let currency = view.currency.value();
            let format_amount = |value: f64| {
                let amount = self
                    .money
                    .call1(&JsValue::UNDEFINED, &value.into())
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_else(|| value.to_string());
                escape_html(&format!("≈ {currency} {amount}"))
            };
            let row = |kind: &str, label, amount| {
                format!(
                    r#"<div><dt>{}</dt><dd data-cost-stage="{kind}">{}</dd></div>"#,
                    escape_html(&self.text(label)),
                    format_amount(amount)
                )
            };
            let proof = row("proof", "证明", *amounts.last().expect("proof amount"));
            let html = if amounts.len() == 2 {
                let statement = row(
                    "formalization",
                    if self.english {
                        "Statement"
                    } else {
                        "形式化"
                    },
                    amounts[0],
                );
                let total_label = escape_html(&self.text("两阶段合计"));
                let total = format_amount(amounts.iter().sum());
                format!(
                    r#"<dl>{statement}{proof}</dl><p data-cost-total>{total_label} {total}</p>"#
                )
            } else {
                format!("<dl>{proof}</dl>")
            };
            view.figures.set_inner_html(&html);
        } else {
            view.figures.set_inner_html("");
            view.unavailable
                .set_text_content(Some(&self.text(if self.loading.is_some() {
                    "正在读取已保存单价…"
                } else if rate.is_none() {
                    "尚不能估算金额，请填写所选模型单价。"
                } else {
                    "尚未设置有效的 Token 上限，暂不能估算金额。"
                })));
        }
    }
}

async fn request(callback: Function, signal: JsValue, body: JsValue) -> Result<JsValue, JsValue> {
    JsFuture::from(
        callback
            .call2(&JsValue::UNDEFINED, &signal, &body)?
            .dyn_into::<Promise>()?,
    )
    .await
}

fn load(state: &Rc<RefCell<State>>) {
    let mut current = state.borrow_mut();
    if !current.account {
        return;
    }
    let Ok(controller) = AbortController::new() else {
        return;
    };
    if let Some(pending) = current.loading.replace(controller.clone()) {
        pending.abort();
    }
    current.error(None);
    current.render();
    let callback = current.request.clone();
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let signal = controller.signal();
        let response = request(callback, signal.clone().into(), JsValue::UNDEFINED).await;
        if signal.aborted() {
            return;
        }
        let Some(state) = weak.upgrade() else { return };
        let mut state = state.borrow_mut();
        state.loading = None;
        match response {
            Ok(reply) if !state.edited => {
                let field = |row: &JsValue, key: &str| {
                    Reflect::get(row, &key.into()).unwrap_or(JsValue::UNDEFINED)
                };
                if let Ok(items) = field(&reply, "items").dyn_into::<Array>() {
                    for item in items.iter() {
                        if field(&item, "providerId").as_string().as_deref()
                            == Some(&state.provider)
                            && field(&item, "model").as_string().as_deref() == Some(&state.model)
                        {
                            if let Some(rate) = field(&item, "perMillion").as_f64() {
                                let value = Number::from(rate)
                                    .to_string_with_radix(10)
                                    .map(String::from)
                                    .unwrap_or_else(|_| rate.to_string());
                                state.view.rate.set_value(&value);
                            }
                            if let Some(currency) = field(&item, "currency").as_string() {
                                state.view.currency.set_value(&currency);
                            }
                            break;
                        }
                    }
                }
            }
            Err(error) => state.error(Some(error)),
            _ => {}
        }
        state.render();
    });
}

fn save(state: &Rc<RefCell<State>>) {
    let mut current = state.borrow_mut();
    let Some(per_million) = parse_research_rate(&current.view.rate.value()) else {
        return;
    };
    if current.view.save.disabled() || !current.account {
        return;
    }
    let Ok(crypto) = web_sys::window()
        .ok_or(JsValue::UNDEFINED)
        .and_then(|window| window.crypto())
    else {
        return;
    };
    let body = serde_json::json!({
        "requestId": crypto.random_uuid(), "providerId": current.provider, "model": current.model,
        "perMillion": per_million, "currency": current.view.currency.value()
    })
    .to_string();
    current.busy = true;
    current.error(None);
    current.view.notice.set_hidden(true);
    current.render();
    let callback = current.request.clone();
    let weak = Rc::downgrade(state);
    spawn_local(async move {
        let result = request(callback, JsValue::UNDEFINED, body.into()).await;
        let Some(state) = weak.upgrade() else { return };
        let mut state = state.borrow_mut();
        state.busy = false;
        match result {
            Ok(_) => {
                state.view.notice.set_text_content(Some(
                    &state.text("单价已保存到账号，后续预算与账本会沿用。"),
                ));
                state.view.notice.set_hidden(false);
            }
            Err(error) => state.error(Some(error)),
        }
        state.render();
    });
}
