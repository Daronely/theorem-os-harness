use js_sys::{Array, JSON, JsString, Map, Object, Reflect};
use wasm_bindgen::{JsCast, prelude::*};

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &JsValue::from_str(key)).unwrap_or(JsValue::UNDEFINED)
}

fn record(value: &JsValue) -> bool {
    value.is_object() && !value.is_null() && !Array::is_array(value)
}

fn localized(value: &JsValue) -> bool {
    record(value) && field(value, "zh").is_string() && field(value, "en").is_string()
}

fn object(fields: &[(&str, JsValue)]) -> Object {
    let result = Object::new();
    for (key, value) in fields {
        Reflect::set(&result, &JsValue::from_str(key), value)
            .expect("setting a plain object field");
    }
    result
}

fn copy_localized(value: &JsValue) -> JsValue {
    let entries = Object::entries(value.unchecked_ref::<Object>());
    Object::from_entries(&entries)
        .expect("copying localized text fields")
        .into()
}

#[wasm_bindgen]
pub fn library_reference_id(item: &JsValue) -> Result<JsString, JsValue> {
    JSON::stringify(&Array::of3(
        &field(item, "catalogDigest"),
        &field(item, "file"),
        &field(item, "declaration"),
    ))
}

fn parse(item: &JsValue) -> Option<Object> {
    if !record(item) {
        return None;
    }
    let catalog_digest = field(item, "catalogDigest");
    let file = field(item, "file");
    let declaration = field(item, "declaration");
    let title = field(item, "title");
    let summary = field(item, "summary");
    let expression = field(item, "expression");
    let kind = field(item, "type");
    let import = field(item, "import");
    let source = field(item, "source");
    if ![
        &catalog_digest,
        &file,
        &declaration,
        &expression,
        &kind,
        &import,
    ]
    .iter()
    .all(|value| value.is_string())
        || !localized(&title)
        || !localized(&summary)
    {
        return None;
    }
    let url = source.dyn_ref::<JsString>()?;
    if !(url.starts_with("https://", 0) || url.starts_with("http://", 0)) {
        return None;
    }
    let context = field(item, "context").dyn_into::<Array>().ok()?;
    if !context.every(&mut |part, _, _| part.is_string()) {
        return None;
    }
    let conditions = field(item, "conditions").dyn_into::<Array>().ok()?;
    if !conditions.every(&mut |part, _, _| {
        record(&part)
            && field(&part, "expression").is_string()
            && localized(&field(&part, "meaning"))
    }) {
        return None;
    }
    let conditions: Array<Object> = conditions.map(&mut |part, _, _| {
        object(&[
            ("expression", field(&part, "expression")),
            ("meaning", copy_localized(&field(&part, "meaning"))),
        ])
    });
    Some(object(&[
        ("catalogDigest", catalog_digest),
        ("file", file),
        ("declaration", declaration),
        ("title", copy_localized(&title)),
        ("summary", copy_localized(&summary)),
        ("expression", expression),
        ("type", kind),
        ("import", import),
        ("source", source),
        ("context", Array::from(&context).into()),
        ("conditions", conditions.into()),
    ]))
}

#[wasm_bindgen]
pub fn decode_library_references(value: JsValue) -> Array {
    let Ok(input) = value.dyn_into::<Array>() else {
        return Array::new();
    };
    let items = Map::<JsString, Object>::new_typed();
    for item in input.iter() {
        if let Some(reference) = parse(&item)
            && let Ok(id) = library_reference_id(&reference)
        {
            items.set(&id, &reference);
        }
    }
    Array::from(&items.values())
}

fn reference_message(item: &JsValue, language: &str) -> JsValue {
    let declaration = field(item, "declaration");
    let code = Array::of2(
        &field(item, "import"),
        &JsString::from("#check @").concat(&declaration),
    );
    code.push_many(&Array::from(&field(item, "context")).to_vec());
    code.push(&field(item, "type"));
    let code = code.join("\n\n");
    // Keep the original JS string for the message. Conversion here only counts ASCII backticks.
    let max_ticks = String::from(&code)
        .as_bytes()
        .split(|byte| *byte != b'`')
        .map(<[u8]>::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat(3.max(max_ticks + 1));
    let code = JsString::from(format!("{fence}lean\n"))
        .concat(&code)
        .concat(&JsValue::from_str(&format!("\n{fence}")));
    let title = if language == "zh" {
        "引用数学库："
    } else {
        "Mathematical library reference: "
    };
    Array::of5(
        &JsString::from(title).concat(&declaration),
        &field(&field(item, "summary"), language),
        &code,
        &JsString::from("Source: ").concat(&field(item, "source")),
        &JsString::from("Catalog SHA-256: ").concat(&field(item, "catalogDigest")),
    )
    .join("\n\n")
    .into()
}

#[wasm_bindgen]
pub fn with_library_references(question: JsString, references: Array, language: &str) -> JsString {
    let messages = references.map(&mut |item, _, _| reference_message(&item, language));
    Array::of1(&question).concat(&messages).join("\n\n")
}
