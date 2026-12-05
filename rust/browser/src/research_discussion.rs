use js_sys::{Array, JSON, Object, Reflect};
use wasm_bindgen::prelude::*;
use web_sys::UrlSearchParams;

fn context_fields(context: &JsValue) -> Result<[JsValue; 7], JsValue> {
    let observation = get(context, "observationRef")?;
    let task = get(context, "taskRef")?;
    Ok([
        get(context, "runId")?,
        get(context, "statementVersionId")?,
        get(&observation, "sequence")?,
        get(&observation, "stateDigest")?,
        get(&task, "id")?,
        get(&task, "version")?,
        get(context, "commit")?,
    ])
}

fn get(value: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(value, &name.into())
}

#[wasm_bindgen]
pub fn discussion_context_key(context: &JsValue) -> Result<String, JsValue> {
    if context.is_null() || context.is_undefined() {
        return Ok(String::new());
    }
    let mut fields = context_fields(context)?;
    if fields[6].is_null() || fields[6].is_undefined() {
        fields[6] = "".into();
    }
    let values = fields.into_iter().collect::<Array>();
    JSON::stringify(values.as_ref()).map(String::from)
}

#[wasm_bindgen]
pub fn discussion_draft_matches(draft: &Object, baseline: &Object) -> Result<bool, JsValue> {
    let saved = get(draft.as_ref(), "baseline")?;
    let baseline = baseline.as_ref();
    Ok(
        get(&saved, "statementVersionId")? == get(baseline, "statementVersionId")?
            && get(&saved, "sourceDigest")? == get(baseline, "sourceDigest")?
            && discussion_context_key(&get(&saved, "context")?)?
                == discussion_context_key(&get(baseline, "context")?)?,
    )
}

#[wasm_bindgen]
pub fn discussion_context_href(project: &str, context: &Object) -> Result<String, JsValue> {
    let [run, _, sequence, state, task, version, commit] = context_fields(context.as_ref())?;
    let fields = Object::new();
    // Let URLSearchParams apply the same string conversion and encoding as the old links.
    for (name, value) in [
        ("project", project.into()),
        ("run", run),
        ("tab", "route".into()),
        ("task", task),
        ("taskVersion", version),
        ("at", sequence),
        ("atState", state),
    ] {
        Reflect::set(&fields, &name.into(), &value)?;
    }
    if commit.is_truthy() {
        Reflect::set(&fields, &"commit".into(), &commit)?;
    }
    let query = UrlSearchParams::new_with_record_from_str_to_str(&fields)?;
    Ok(format!("problem.html?{}", String::from(query.to_string())))
}
