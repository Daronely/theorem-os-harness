use crate::browser::Listener;
use js_sys::{Date, Function, Math, Number, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlButtonElement, HtmlElement};

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn number(value: &JsValue, key: &str) -> f64 {
    field(value, key).as_f64().unwrap_or_default()
}

fn label<'a>(english: bool, chinese: &'a str, english_text: &'a str) -> &'a str {
    if english { english_text } else { chinese }
}

fn number_text(value: f64) -> String {
    Number::from(value).to_string_with_radix(10).unwrap().into()
}

fn fixed(value: f64) -> String {
    Number::from(value).to_fixed(1).unwrap().into()
}

fn minutes(seconds: f64, english: bool) -> String {
    if seconds == 0.0 || seconds.is_nan() {
        label(english, "不限", "Unlimited").to_owned()
    } else {
        format!(
            "{} {}",
            number_text(seconds / 60.0),
            label(english, "分钟", "min")
        )
    }
}

fn tokens(value: f64, english: bool) -> String {
    if value == 0.0 || value.is_nan() {
        return label(english, "不限", "Unlimited").to_owned();
    }
    let amount = if english && value >= 1e6 {
        format!("{}M", fixed(value / 1e6))
    } else if english && value >= 1e4 {
        format!("{}K", number_text(Math::round(value / 1e3)))
    } else if value >= 1e8 {
        format!("{} 亿", fixed(value / 1e8))
    } else if value >= 1e6 {
        format!("{} 万", number_text(Math::round(value / 1e4)))
    } else if value >= 1e4 {
        let amount = fixed(value / 1e4);
        format!("{} 万", amount.strip_suffix(".0").unwrap_or(&amount))
    } else {
        number_text(value)
    };
    format!("{amount} Token")
}

fn turns(value: f64, english: bool) -> String {
    if value == 0.0 || value.is_nan() {
        label(english, "不限", "Unlimited").to_owned()
    } else {
        format!("{} {}", number_text(value), label(english, "轮", "turns"))
    }
}

#[wasm_bindgen]
pub struct FirstResearchStartView {
    english: bool,
    date_options: Object,
    limit_status: Element,
    stages: Element,
    adjust: HtmlButtonElement,
    statement: Element,
    proof: Element,
    quota: HtmlElement,
    quota_counts: web_sys::Node,
    quota_end: HtmlElement,
    cost: HtmlElement,
    cost_note: HtmlElement,
    _adjust_listener: Listener,
}

#[wasm_bindgen]
impl FirstResearchStartView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: &Element, english: bool, on_adjust: Function) -> Result<Self, JsValue> {
        let t = |zh, en| label(english, zh, en);
        root.set_class_name("first-research-start");
        root.set_attribute("data-first-research-start", "")?;
        root.set_attribute("data-first-research-more", "")?;
        root.set_inner_html(&format!(
            r#"<summary>{budget}<span></span></summary>
<div class="first-research-content">
<p class="first-research-stages" data-first-research-stages></p>
<div class="first-research-budget-top"><span>{limits}</span><div>
<button type="button" class="text-button" data-first-budget="custom">{adjust}</button>
</div></div>
<dl class="first-research-budgets" data-chat-budget>
<div><dt>{statement}</dt><dd data-statement-budget></dd></div>
<div><dt>{proof}</dt><dd data-proof-budget></dd></div>
</dl>
<p class="first-research-quota" hidden> <span></span></p>
<div data-start-cost-slot hidden></div>
<p class="first-research-cost" hidden>{note}</p>
</div>"#,
            budget = t("预算与费用", "Budget and cost"),
            limits = t("本次上限", "Limits for this run"),
            adjust = t("自定上限", "Custom limits"),
            statement = t("形式化", "Statement"),
            proof = t("证明", "Proof"),
            note = t(
                "预算留空表示不限。模型服务商按实际用量计费。可在设置中调整上限；在途请求可能超额。",
                "Blank budgets mean unlimited. Your model provider bills actual usage. Adjust limits in settings; in-flight requests can exceed them.",
            ),
        ));
        let element = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let adjust: HtmlButtonElement = element("[data-first-budget=custom]")?.dyn_into()?;
        let adjust_listener = Listener::new(adjust.clone().into(), "click", move |_| {
            let _ = on_adjust.call0(&JsValue::UNDEFINED);
        })?;
        let quota: HtmlElement = element(".first-research-quota")?.dyn_into()?;
        let quota_counts = quota.first_child().ok_or("Missing quota counts")?;
        let date_options = Object::new();
        for (key, value) in [
            ("year", "numeric"),
            ("month", "long"),
            ("day", "numeric"),
            ("hour", "2-digit"),
            ("minute", "2-digit"),
        ] {
            Reflect::set(&date_options, &key.into(), &value.into())?;
        }
        Reflect::set(&date_options, &"hour12".into(), &JsValue::FALSE)?;
        Ok(Self {
            english,
            date_options,
            limit_status: element("summary > span")?,
            stages: element("[data-first-research-stages]")?,
            adjust,
            statement: element("[data-statement-budget]")?,
            proof: element("[data-proof-budget]")?,
            quota,
            quota_counts,
            quota_end: element(".first-research-quota > span")?.dyn_into()?,
            cost: element("[data-start-cost-slot]")?.dyn_into()?,
            cost_note: element(".first-research-cost")?.dyn_into()?,
            _adjust_listener: adjust_listener,
        })
    }

    pub fn cost_slot(&self) -> HtmlElement {
        self.cost.clone()
    }

    pub fn update(
        &self,
        budgets: &JsValue,
        guided: bool,
        locked: bool,
        quota: &JsValue,
        has_cost: bool,
    ) -> Result<(), JsValue> {
        let t = |zh, en| label(self.english, zh, en);
        let research = field(budgets, "research");
        let statement_time = number(budgets, "maxRunSeconds");
        let statement_tokens = number(budgets, "maxTotalTokens");
        let proof_time = number(&research, "maxRunSeconds");
        let proof_tokens = number(&research, "maxTotalTokens");
        let proof_turns = number(&research, "maxTurns");
        let limited = [
            statement_time,
            statement_tokens,
            proof_time,
            proof_tokens,
            proof_turns,
        ]
        .into_iter()
        .any(|value| value != 0.0 && !value.is_nan());
        self.limit_status.set_text_content(Some(if limited {
            t("已设上限", "Limits set")
        } else {
            t("未设上限", "No limits set")
        }));
        self.stages.set_text_content(Some(if guided {
            t(
                "生成 Lean 陈述 → 你确认题意 → 拟定计划 → 你批准后证明",
                "Lean statement → your statement review → plan → proof after your approval",
            )
        } else {
            t(
                "生成并核对 Lean 陈述 → 自动开始证明",
                "Generate and check the Lean statement → start proving automatically",
            )
        }));
        self.adjust.set_disabled(locked);
        self.statement.set_text_content(Some(&format!(
            "{} · {}",
            minutes(statement_time, self.english),
            tokens(statement_tokens, self.english),
        )));
        self.proof.set_text_content(Some(&format!(
            "{} · {} · {}",
            minutes(proof_time, self.english),
            tokens(proof_tokens, self.english),
            turns(proof_turns, self.english),
        )));
        self.cost.set_hidden(!has_cost);
        self.cost_note.set_hidden(has_cost);
        self.update_quota(quota)
    }
}

impl FirstResearchStartView {
    fn update_quota(&self, quota: &JsValue) -> Result<(), JsValue> {
        let exists = !quota.is_undefined() && !quota.is_null();
        self.quota.set_hidden(!exists);
        self.quota
            .toggle_attribute_with_force("data-first-research-quota", exists)?;
        if !exists {
            return Ok(());
        }
        let t = |zh, en| label(self.english, zh, en);
        let remaining = |key| {
            let usage = field(quota, key);
            (number(&usage, "limit") - number(&usage, "used")).max(0.0)
        };
        self.quota_counts.set_node_value(Some(&format!(
            "{} {} {} · {} {}",
            t("当前还可开始", "Remaining in this window:"),
            remaining("formalizations"),
            t("次形式化", "statement runs"),
            remaining("runs"),
            t("次证明研究", "proof runs"),
        )));
        let ends_at = field(quota, "windowEndsAt").as_string().unwrap_or_default();
        let date = Date::new(&ends_at.as_str().into());
        let date = if date.get_time().is_finite() {
            date.to_locale_string(t("zh-CN", "en-US"), &self.date_options)
                .into()
        } else {
            ends_at
        };
        self.quota_end.set_title(&date);
        self.quota_end.set_text_content(Some(&format!(
            "{}{date}",
            t(" · 额度恢复时间 ", " · resets ")
        )));
        Ok(())
    }
}
