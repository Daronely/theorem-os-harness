use super::{Detail, LABELS, mathematics};
use js_sys::{JSON, encode_uri_component};
use serde_json::json;
use wasm_bindgen::prelude::*;
use web_sys::Url;

#[wasm_bindgen]
pub fn installed_library_reference(
    detail: &JsValue,
    declaration: &str,
    source: &str,
) -> Result<JsValue, JsValue> {
    let detail: Detail = serde_json::from_str(&String::from(JSON::stringify(detail)?))
        .map_err(|cause| JsValue::from_str(&cause.to_string()))?;
    let module = &detail.module;
    let Some(entry) = module
        .entries
        .iter()
        .find(|entry| entry.name == declaration)
    else {
        return Ok(JsValue::NULL);
    };
    let labels = LABELS.get(&module.name);
    let definition = detail.definitions.get(declaration);
    let context = detail.contexts.get(declaration);
    let definition_notes = definition
        .map(|value| value.context.documentation.as_str())
        .filter(|notes| !notes.is_empty());
    let documentation = definition_notes
        .or_else(|| context.map(|value| value.documentation.as_str()))
        .unwrap_or_default();
    let scope = context
        .or_else(|| definition.map(|value| &value.context))
        .map(|value| value.context.as_slice())
        .unwrap_or_default();
    let view = mathematics::interface(
        &entry.name,
        &entry.kind,
        &entry.ty,
        definition.map(|value| value.body.as_str()),
        documentation,
        scope,
    );
    let (zh, en) = view.summary();
    let conditions: Vec<_> = view
        .scope
        .iter()
        .chain(&view.conditions)
        .map(|item| {
            json!({
                "expression": item.expression,
                "meaning": { "zh": item.meaning.0, "en": item.meaning.1 },
            })
        })
        .collect();
    let source = Url::new(source)?;
    source.search_params().set("source", "installed");
    source.search_params().set("module", &module.file);
    source
        .search_params()
        .set("catalogDigest", &detail.library.catalog_digest);
    let anchor = String::from(encode_uri_component(&entry.name));
    source.set_hash(&format!("declaration-{anchor}"));
    JSON::parse(
        &json!({
            "catalogDigest": detail.library.catalog_digest,
            "file": module.file,
            "declaration": entry.name,
            "title": {
                "zh": labels.map_or(&module.name, |value| &value.zh.title),
                "en": labels.map_or(&module.name, |value| &value.en.title),
            },
            "summary": { "zh": zh, "en": en },
            "expression": view.expression,
            "type": entry.ty,
            "import": module.import,
            "source": source.href(),
            "conditions": conditions,
            "context": scope,
        })
        .to_string(),
    )
}
