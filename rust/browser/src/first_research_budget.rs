use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const MIN_TOKEN_BUDGET: f64 = 10_000.0;

#[wasm_bindgen]
pub fn first_research_budget_issues(value: &JsValue, limits: &JsValue) -> Result<Array, JsValue> {
    let research = Reflect::get(value, &"research".into())?;
    let research_limits = Reflect::get(limits, &"research".into())?;
    let fields = [
        (
            "formalize-minutes",
            "minutes",
            "maxRunSeconds",
            value,
            limits,
        ),
        (
            "formalize-tokens",
            "tokens",
            "maxTotalTokens",
            value,
            limits,
        ),
        (
            "research-minutes",
            "minutes",
            "maxRunSeconds",
            &research,
            &research_limits,
        ),
        (
            "research-tokens",
            "tokens",
            "maxTotalTokens",
            &research,
            &research_limits,
        ),
        (
            "research-turns",
            "turns",
            "maxTurns",
            &research,
            &research_limits,
        ),
    ];
    let issues = Array::new();
    for (field, kind, key, budget, cap) in fields {
        let key = JsValue::from_str(key);
        let maximum = Reflect::get(cap, &key)?;
        let valid = Reflect::get(budget, &key)?.as_f64().is_some_and(|value| {
            (0.0..=MAX_SAFE_INTEGER).contains(&value)
                && value.fract() == 0.0
                && !maximum.as_f64().is_some_and(|cap| cap > 0.0 && value > cap)
                && (kind != "minutes" || value % 60.0 == 0.0)
                && (kind != "tokens" || value == 0.0 || value >= MIN_TOKEN_BUDGET)
        });
        if !valid {
            let issue = Object::new();
            Reflect::set(&issue, &"field".into(), &field.into())?;
            Reflect::set(&issue, &"kind".into(), &kind.into())?;
            Reflect::set(&issue, &"maximum".into(), &maximum)?;
            issues.push(&issue);
        }
    }
    Ok(issues)
}
