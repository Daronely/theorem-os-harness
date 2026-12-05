use crate::chat_reference::decode_library_references;
use crate::task_draft::{matches, own, put, record};
use js_sys::{Array, Function, JSON, JsString, Object};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::Storage;

const SCHEMA: &str = "theorem-os.chat-draft.v1";
const DRAFT: &str = "theorem-os.chat-draft";
const READING: &str = "theorem-os.chat-reading";
const SUBMISSION: &str = "theorem-os.chat-submission.v1";
const ID: &str = r"^[A-Za-z0-9_-]{1,64}$";
const REQUEST_ID: &str = r"^[A-Za-z0-9_-]{1,128}$";
const DIGEST: &str = r"^[a-f0-9]{64}$";
type Validation<T> = Result<T, JsValue>;

fn invalid() -> JsValue {
    JsValue::UNDEFINED
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_namespace = JSON, js_name = parse)]
    fn parse_string(raw: &JsString) -> Validation<JsValue>;

    type DraftStorage;

    #[wasm_bindgen(method, catch, structural, js_name = getItem)]
    fn get_item(this: &DraftStorage, key: &str) -> Validation<Option<JsString>>;

    #[wasm_bindgen(method, catch, structural, js_name = setItem)]
    fn set_item(this: &DraftStorage, key: &str, value: &JsString) -> Validation<()>;
}

fn field(object: &Object, key: &str) -> JsValue {
    own(object, key).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: JsValue) -> Validation<JsString> {
    value
        .is_string()
        .then(|| value.unchecked_into())
        .ok_or_else(invalid)
}

fn text(object: &Object, key: &str) -> Validation<JsString> {
    string(own(object, key)?)
}

fn bounded(value: JsValue, limit: u32) -> Validation<JsString> {
    let value = string(value)?;
    (value.length() > 0 && value.length() <= limit)
        .then_some(value)
        .ok_or_else(invalid)
}

fn pattern(object: &Object, key: &str, regex: &str) -> Validation<JsValue> {
    let value = own(object, key)?;
    matches(&value, regex).then_some(value).ok_or_else(invalid)
}

fn choice(value: JsValue, options: &[&str]) -> Validation<JsValue> {
    options
        .iter()
        .any(|&option| value == option)
        .then_some(value)
        .ok_or_else(invalid)
}

fn budget(value: &JsValue) -> Validation<f64> {
    value
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .ok_or_else(invalid)
}

fn settings(value: JsValue) -> Validation<Object> {
    const EFFORT: &[&str] = &["low", "high", "max"];
    const LANGUAGE: &[&str] = &["zh", "en"];
    let value = record(value)?;
    let result = Object::new();
    for key in ["providerId", "model"] {
        put(&result, key, text(&value, key)?.as_ref())?;
    }
    for (key, options, optional) in [
        ("environment", &["standard", "mathlib"][..], false),
        ("effort", EFFORT, false),
        ("participation", &["guided", "automatic"][..], false),
        ("researchEffort", EFFORT, true),
        ("explanationLanguage", LANGUAGE, true),
    ] {
        let value = field(&value, key);
        if !optional || !value.is_undefined() {
            put(&result, key, &choice(value, options)?)?;
        }
    }
    let auto_explain = field(&value, "autoExplain");
    if !auto_explain.is_undefined() {
        auto_explain.as_bool().ok_or_else(invalid)?;
        put(&result, "autoExplain", &auto_explain)?;
    }
    for key in ["maxRunSeconds", "maxTotalTokens"] {
        put(&result, key, &budget(&own(&value, key)?)?.into())?;
    }
    let research = record(own(&value, "research")?)?;
    let research_result = Object::new();
    for key in ["maxRunSeconds", "maxTotalTokens", "maxTurns"] {
        put(
            &research_result,
            key,
            &budget(&own(&research, key)?)?.into(),
        )?;
    }
    put(&result, "research", research_result.as_ref())?;
    Ok(result)
}

fn original(value: JsValue) -> Validation<Object> {
    let value = record(value)?;
    let result = Object::new();
    put(&result, "text", text(&value, "text")?.as_ref())?;
    if let Ok(settings) = settings(field(&value, "settings")) {
        put(&result, "settings", settings.as_ref())?;
    }
    Ok(result)
}

fn guidance(value: JsValue, legacy: Option<(&JsString, &Array)>) -> Validation<Object> {
    let value = record(value)?;
    let run = bounded(own(&value, "runId")?, 512)?;
    let result = Object::new();
    let (draft, references) = match legacy {
        Some((draft, references)) => (draft.clone(), references.clone()),
        None => (
            text(&value, "text")?,
            decode_library_references(field(&value, "references")),
        ),
    };
    put(&result, "text", draft.as_ref())?;
    put(
        &result,
        "active",
        &(legacy.is_some() || field(&value, "active").as_bool() == Some(true)).into(),
    )?;
    put(&result, "runId", run.as_ref())?;
    let task = field(&value, "taskRef");
    if !task.is_undefined() {
        let task = record(task)?;
        let selected = Object::new();
        for key in ["id", "version"] {
            put(&selected, key, bounded(own(&task, key)?, 512)?.as_ref())?;
        }
        put(&result, "taskRef", selected.as_ref())?;
    }
    if references.length() > 0 {
        put(&result, "references", references.as_ref())?;
    }
    Ok(result)
}

fn pending_message(value: JsValue, question_limit: u32) -> Validation<Object> {
    let value = record(value)?;
    let id = pattern(&value, "requestId", REQUEST_ID)?;
    let draft = text(&value, "text")?;
    let trimmed = draft.trim().length();
    if trimmed == 0 || trimmed > question_limit {
        return Err(invalid());
    }
    let result = Object::new();
    put(&result, "requestId", &id)?;
    put(&result, "text", draft.as_ref())?;
    Ok(result)
}

fn pending_guidance(value: JsValue) -> Validation<Object> {
    let value = record(value)?;
    let run = bounded(own(&value, "runId")?, 512)?;
    let input = record(own(&value, "input")?)?;
    let draft = record(own(&value, "draft")?)?;
    let draft_text = text(&draft, "text")?;
    let locale = choice(own(&draft, "locale")?, &["zh", "en"])?;
    let id = pattern(&input, "id", ID)?;
    let message = text(&input, "text")?;
    if message.trim().length() == 0 {
        return Err(invalid());
    }
    let observation = record(own(&input, "observationRef")?)?;
    let sequence = budget(&own(&observation, "sequence")?)?;
    if sequence == 0.0 || sequence.fract() != 0.0 {
        return Err(invalid());
    }
    let observation_output = Object::new();
    put(&observation_output, "sequence", &sequence.into())?;
    put(
        &observation_output,
        "stateDigest",
        &pattern(&observation, "stateDigest", DIGEST)?,
    )?;

    let recipient = record(own(&input, "recipient")?)?;
    let kind = choice(own(&recipient, "kind")?, &["lead", "task"])?;
    let task = field(&input, "taskRef");
    let input_output = Object::new();
    let recipient_output = Object::new();
    put(&recipient_output, "kind", &kind)?;
    if kind == "task" {
        let task = record(task)?;
        let task_id = pattern(&task, "id", ID)?;
        if field(&recipient, "id") != task_id {
            return Err(invalid());
        }
        let task_output = Object::new();
        put(&task_output, "id", &task_id)?;
        put(
            &task_output,
            "version",
            bounded(own(&task, "version")?, 128)?.as_ref(),
        )?;
        put(&recipient_output, "id", &task_id)?;
        put(&input_output, "taskRef", task_output.as_ref())?;
    } else if !task.is_undefined() {
        return Err(invalid());
    }
    put(&input_output, "id", &id)?;
    put(&input_output, "text", message.as_ref())?;
    put(&input_output, "observationRef", observation_output.as_ref())?;
    put(&input_output, "recipient", recipient_output.as_ref())?;

    let draft_output = Object::new();
    put(&draft_output, "text", draft_text.as_ref())?;
    put(&draft_output, "locale", &locale)?;
    let result = Object::new();
    put(&result, "runId", run.as_ref())?;
    put(&result, "draft", draft_output.as_ref())?;
    put(&result, "input", input_output.as_ref())?;
    Ok(result)
}

fn project(value: &Object, question_limit: u32, restore: bool) -> Validation<(Object, bool)> {
    let draft = text(value, "text")?;
    let references = decode_library_references(field(value, "references"));
    let split = guidance(field(value, "guidanceDraft"), None).ok();
    let legacy = if restore && split.is_none() {
        guidance(field(value, "guidance"), Some((&draft, &references))).ok()
    } else {
        None
    };
    let migrated = legacy.is_some();
    let result = Object::new();
    if !restore {
        put(&result, "schema", &SCHEMA.into())?;
    }
    if migrated {
        put(&result, "text", &"".into())?;
    } else {
        put(&result, "text", draft.as_ref())?;
        if references.length() > 0 {
            put(&result, "references", references.as_ref())?;
        }
    }
    if let Some(guidance) = split.or(legacy) {
        put(&result, "guidanceDraft", guidance.as_ref())?;
    }
    for (key, field) in [
        ("settings", settings(field(value, "settings"))),
        (
            "pendingGuidance",
            pending_guidance(field(value, "pendingGuidance")),
        ),
        (
            "pendingMessage",
            pending_message(field(value, "pendingMessage"), question_limit),
        ),
        ("originalBackup", original(field(value, "originalBackup"))),
    ] {
        if let Ok(field) = field {
            put(&result, key, field.as_ref())?;
        }
    }
    Ok((result, migrated))
}

fn decode(raw: &JsString, question_limit: u32) -> (Object, bool) {
    if let Ok(parsed) = parse_string(raw).and_then(record)
        && field(&parsed, "schema") == SCHEMA
        && let Ok(draft) = project(&parsed, question_limit, true)
    {
        return draft;
    }
    let result = Object::new();
    let _ = put(&result, "text", raw.as_ref());
    (result, false)
}

#[wasm_bindgen]
pub fn encode_chat_draft(value: JsValue, question_limit: u32) -> Validation<JsString> {
    JSON::stringify(project(&record(value)?, question_limit, false)?.0.as_ref())
}

#[wasm_bindgen]
pub fn decode_chat_draft(raw: JsString, question_limit: u32, legacy: Option<Function>) -> Object {
    let (draft, migrated) = decode(&raw, question_limit);
    if migrated && let Some(legacy) = legacy {
        let _ = legacy.call0(&JsValue::UNDEFINED);
    }
    draft
}

fn tab_storage() -> Option<Storage> {
    web_sys::window()?.session_storage().ok().flatten()
}

fn draft_key(scope: &str, id: &str) -> String {
    format!("{DRAFT}.{scope}.{id}")
}

fn remove_draft(storage: &Storage, key: &str) -> Validation<()> {
    for suffix in ["", ".quotes", ".position", ".guidance.position"] {
        storage.remove_item(&format!("{key}{suffix}"))?;
    }
    Ok(())
}

fn saved(storage: &Storage, key: &str) -> Option<JsString> {
    storage
        .unchecked_ref::<DraftStorage>()
        .get_item(key)
        .ok()
        .flatten()
}

fn saved_json(storage: &Storage, key: &str) -> Option<JsValue> {
    parse_string(&saved(storage, key)?).ok()
}

#[wasm_bindgen]
pub fn save_chat_draft(
    scope: &str,
    id: &str,
    draft: Object,
    question_limit: u32,
    quotes: Array,
    editor: Option<String>,
    position: Option<Object>,
) -> bool {
    let Some(storage) = tab_storage() else {
        return false;
    };
    let key = draft_key(scope, id);
    let write = || -> Validation<()> {
        let encoded = encode_chat_draft(draft.clone().into(), question_limit)?;
        storage.set_item(&key, &String::from(encoded))?;
        let quote_key = format!("{key}.quotes");
        if quotes.length() > 0 {
            storage.set_item(&quote_key, &String::from(JSON::stringify(quotes.as_ref())?))?;
        } else {
            storage.remove_item(&quote_key)?;
        }
        if let Some(editor) = editor {
            let key = format!("{}.position", draft_key(scope, &editor));
            if let Some(position) = position {
                storage.set_item(&key, &String::from(JSON::stringify(position.as_ref())?))?;
            } else {
                storage.remove_item(&key)?;
            }
        }
        Ok(())
    };
    if write().is_ok() {
        return true;
    }
    // An uncertain send must retain its saved identity even if the next edit fails to save.
    if !field(&draft, "pendingGuidance").is_truthy() {
        let _ = remove_draft(&storage, &key);
    }
    false
}

#[wasm_bindgen]
pub fn read_chat_draft(scope: &str, id: &str, question_limit: u32) -> Option<Object> {
    let storage = tab_storage()?;
    let key = draft_key(scope, id);
    let (draft, migrated) = decode(&saved(&storage, &key)?, question_limit);
    if migrated
        && let Some(position) = saved(&storage, &format!("{key}.position"))
        && storage
            .unchecked_ref::<DraftStorage>()
            .set_item(&format!("{key}.guidance.position"), &position)
            .is_ok()
    {
        let _ = storage.remove_item(&format!("{key}.position"));
    }
    Some(draft)
}

#[wasm_bindgen]
pub fn read_chat_draft_quotes(scope: &str, id: &str) -> Array {
    let read = || {
        let storage = tab_storage()?;
        let quotes: Array = saved_json(&storage, &format!("{}.quotes", draft_key(scope, id)))?
            .dyn_into()
            .ok()?;
        quotes
            .iter()
            .all(|quote| quote.is_string() && quote.unchecked_into::<JsString>().length() > 0)
            .then_some(quotes)
    };
    read().unwrap_or_default()
}

#[wasm_bindgen]
pub fn read_chat_draft_position(scope: &str, editor: &str) -> Option<Object> {
    let storage = tab_storage()?;
    let position = record(saved_json(
        &storage,
        &format!("{}.position", draft_key(scope, editor)),
    )?)
    .ok()?;
    let start = budget(&field(&position, "start")).ok()?;
    let end = budget(&field(&position, "end")).ok()?;
    budget(&field(&position, "top")).ok()?;
    choice(
        field(&position, "direction"),
        &["forward", "backward", "none"],
    )
    .ok()?;
    (start.fract() == 0.0 && end.fract() == 0.0 && end >= start).then_some(position)
}

#[wasm_bindgen]
pub fn drop_chat_draft(scope: &str, id: &str) {
    if let Some(storage) = tab_storage()
        && remove_draft(&storage, &draft_key(scope, id)).is_ok()
    {
        let _ = storage.remove_item(&format!("{READING}.{scope}.{id}"));
    }
}

#[wasm_bindgen]
pub fn clear_chat_drafts(scope: &str) {
    if let Some(storage) = tab_storage() {
        let draft = format!("{DRAFT}.{scope}.");
        let reading = format!("{READING}.{scope}.");
        for key in storage_keys(&storage) {
            if !(key.starts_with(&draft) || key.starts_with(&reading)) {
                continue;
            }
            let _ = storage.remove_item(&key);
        }
    }
}

fn storage_keys(storage: &Storage) -> Vec<String> {
    (0..storage.length().unwrap_or(0))
        .filter_map(|index| storage.key(index).ok().flatten())
        .collect()
}

#[wasm_bindgen]
pub fn migrate_legacy_chat_drafts(email: &str, scope: &str) {
    let Some(storage) = tab_storage() else {
        return;
    };
    if email == scope {
        return;
    }
    let old_draft = format!("{DRAFT}.{email}.");
    let old_reading = format!("{READING}.{email}.");
    let old_submission = format!("{SUBMISSION}.{email}");
    let native = storage.unchecked_ref::<DraftStorage>();
    let migrate = || -> Validation<()> {
        for key in storage_keys(&storage) {
            let target = if let Some(id) = key.strip_prefix(&old_draft) {
                draft_key(scope, id)
            } else if let Some(id) = key.strip_prefix(&old_reading) {
                format!("{READING}.{scope}.{id}")
            } else if key == old_submission {
                format!("{SUBMISSION}.{scope}")
            } else {
                continue;
            };
            if native.get_item(&target)?.is_none()
                && let Some(value) = native.get_item(&key)?
            {
                native.set_item(&target, &value)?;
            }
            storage.remove_item(&key)?;
        }
        Ok(())
    };
    let _ = migrate();
}
