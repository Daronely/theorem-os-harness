use js_sys::{Array, Function};
use wasm_bindgen::JsValue;

pub(crate) fn translated(translator: &Function, key: &str, args: &[&str]) -> String {
    let values = Array::new();
    values.push(&key.into());
    for &arg in args {
        values.push(&arg.into());
    }
    translator
        .apply(&JsValue::UNDEFINED, &values)
        .ok()
        .and_then(|text| text.as_string())
        .unwrap_or_else(|| key.to_owned())
}
