use crate::login_return::{EXAMPLE_ENVIRONMENT, public_example_template};
use js_sys::{Array, Object, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::{Url, UrlSearchParams};

#[wasm_bindgen]
pub fn resolve_public_research_entry(search: &str, templates: &Array) -> Result<JsValue, JsValue> {
    let query = UrlSearchParams::new_with_str(search)?;
    let entry = query.get("entry").unwrap_or_default();
    let language = query.get("lang").unwrap_or_else(|| "zh".into());
    let Some(id) = public_example_template(
        &entry,
        query.get("template").as_deref(),
        query.get("environment").as_deref(),
    ) else {
        return Ok(JsValue::UNDEFINED);
    };
    if !matches!(language.as_str(), "zh" | "en") {
        return Ok(JsValue::UNDEFINED);
    }

    let result = Object::new();
    Reflect::set(&result, &"language".into(), &language.as_str().into())?;
    // Use only templates from the authenticated session. The URL supplies no draft content.
    for template in templates.iter() {
        if Reflect::get(&template, &"id".into())? != id
            || Reflect::get(&template, &"environment".into())? != EXAMPLE_ENVIRONMENT
        {
            continue;
        }
        Reflect::set(&result, &"kind".into(), &entry.as_str().into())?;
        Reflect::set(&result, &"template".into(), &template)?;
        if entry == "statement" {
            let statement = if language == "en" {
                "For every natural number n, prove that n + 0 = n."
            } else {
                "对任意自然数 n，证明 n + 0 = n。"
            };
            Reflect::set(&result, &"statement".into(), &statement.into())?;
        }
        break;
    }
    Ok(result.into())
}

#[wasm_bindgen]
pub fn complete_public_research_entry(language: &str) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("Window unavailable")?;
    let address = Url::new(&window.location().href()?)?;
    let query = address.search_params();
    for key in ["entry", "template", "environment"] {
        query.delete(key);
    }
    query.set("lang", language);
    window
        .history()?
        .replace_state_with_url(&JsValue::NULL, "", Some(&address.href()))
}
