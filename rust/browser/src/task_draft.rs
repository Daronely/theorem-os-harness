use js_sys::{
    Array, ArrayBuffer, Function, JSON, JsString, Number, Object, Promise, Reflect, RegExp,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;

pub(crate) const SCHEMA: &str = "theorem-os.web-draft.v1";
const FILE_BYTES: u32 = 16 * 1024 * 1024;
const SOURCE_BYTES: u32 = 128 * 1024;
const TASK_BYTES: u32 = 8_000;
const INVALID: &str = "任务草稿格式无效";
const READ_ERROR: &str = "无法读取任务文件";
const ARCHIVES: &[&str] = &[
    "theorem-os.web-export.v1",
    "theorem-os.web-archive.v1",
    "theorem-os.web-archive.v2",
];
const REQUIRED: &[&str] = &[
    "providerId",
    "model",
    "source",
    "task",
    "maxTurns",
    "maxRunSeconds",
    "workers",
    "effort",
    "environment",
    "coordination",
    "templateId",
];
const SETTINGS: &[&str] = &[
    "maxTotalTokens",
    "autoExplain",
    "explanationLanguage",
    "researchMode",
    "skillLoading",
    "nativeTeamCapacity",
    "nativeTeamPreferredProfiles",
    "planApproval",
    "knowledgeDigest",
    "modulePlan",
];
const PROVENANCE: &[(&str, &[&str])] = &[
    (
        "continueFrom",
        &[
            "runId",
            "taskId",
            "commit",
            "label",
            "taskVersion",
            "sourceDigest",
            "environmentDigest",
            "file",
        ],
    ),
    ("formalization", &["id", "evidenceSha256"]),
    ("problemBudget", &["runId", "projectId"]),
    ("sharedProofOrigin", &["readingId", "title", "digest"]),
    ("classicOrigin", &["id", "title", "sourceSha256"]),
    (
        "libraryProposalOrigin",
        &["projectId", "feedbackId", "trialDigest"],
    ),
];
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch, js_name = structuredClone)]
    fn structured_clone(value: &JsValue) -> Result<JsValue, JsValue>;
}

const ID: &str = r"^[A-Za-z0-9_-]{1,128}$";
const SLUG: &str = r"^[A-Za-z0-9][A-Za-z0-9_-]{0,127}$";
const DIGEST: &str = r"^[a-f0-9]{64}$";
const RUN_ID: &str = r"^[a-f0-9-]{36}$";
type Validation<T> = Result<T, JsValue>;

fn invalid() -> JsValue {
    JsValue::UNDEFINED
}

fn error(key: &str) -> JsValue {
    js_sys::Error::new(key).into()
}

pub(crate) fn record(value: JsValue) -> Validation<Object> {
    if value.is_object() && !value.is_null() && !Array::is_array(&value) {
        Ok(value.unchecked_into())
    } else {
        Err(invalid())
    }
}

pub(crate) fn get(object: &Object, key: &str) -> Validation<Option<JsValue>> {
    let key = JsValue::from_str(key);
    Object::has_own(object, &key)
        .then(|| Reflect::get(object, &key))
        .transpose()
}

pub(crate) fn own(object: &Object, key: &str) -> Validation<JsValue> {
    get(object, key)?.ok_or_else(invalid)
}

pub(crate) fn put(object: &Object, key: &str, value: &JsValue) -> Validation<()> {
    Reflect::set(object, &key.into(), value)?;
    Ok(())
}

pub(crate) fn matches(value: &JsValue, pattern: &str) -> bool {
    value.is_string()
        && RegExp::new(pattern, "u").test(&String::from(value.unchecked_ref::<JsString>()))
}

fn string(value: JsValue) -> Validation<JsString> {
    if value.is_string() {
        Ok(value.unchecked_into())
    } else {
        Err(invalid())
    }
}

fn text(object: &Object, key: &str, max: u32) -> Validation<JsString> {
    let text = string(own(object, key)?)?;
    if text.length() > max || text.includes("\0", 0) {
        return Err(invalid());
    }
    Ok(text)
}

fn bytes(text: &JsString) -> usize {
    String::from(text).len()
}

fn choice(object: &Object, key: &str, choices: &[&str]) -> Validation<JsValue> {
    let value = own(object, key)?;
    if choices.iter().any(|&choice| value == choice) {
        Ok(value)
    } else {
        Err(invalid())
    }
}

fn pattern(object: &Object, key: &str, regex: &str) -> Validation<JsValue> {
    let value = own(object, key)?;
    if matches(&value, regex) {
        Ok(value)
    } else {
        Err(invalid())
    }
}

fn title(object: &Object, key: &str, length: u32) -> Validation<JsValue> {
    let value = text(object, key, length)?;
    if value.trim().length() == 0 || matches(value.as_ref(), r"\p{Cc}") {
        return Err(invalid());
    }
    Ok(value.into())
}

fn only(object: &Object, fields: &[&str]) -> Validation<()> {
    if Object::keys(object)
        .iter()
        .any(|key| !fields.iter().any(|&field| key == field))
    {
        Err(invalid())
    } else {
        Ok(())
    }
}

fn array(value: JsValue, max: u32) -> Validation<Array> {
    let value: Array = value.dyn_into()?;
    if value.length() > max {
        Err(invalid())
    } else {
        Ok(value)
    }
}

fn boolean(value: JsValue) -> Validation<bool> {
    value.as_bool().ok_or_else(invalid)
}

fn copy_fields(source: &Object, target: &Object, keys: &[&str]) -> Validation<()> {
    for &key in keys {
        if let Some(value) = get(source, key)? {
            put(target, key, &value)?;
        }
    }
    Ok(())
}

fn module_plan(value: JsValue) -> Validation<Object> {
    let plan = record(value)?;
    let fields = ["scheduler", "context", "custom"];
    only(&plan, &fields)?;
    let output = Object::new();
    put(
        &output,
        "scheduler",
        &choice(
            &plan,
            "scheduler",
            &["plan", "critical-path", "continuation"],
        )?,
    )?;
    put(
        &output,
        "context",
        &choice(&plan, "context", &["full", "essential"])?,
    )?;
    let mut ids = std::collections::HashSet::new();
    let mut total = 0;
    let modules = Array::new();
    for value in array(own(&plan, "custom")?, 8)?.iter() {
        let module = record(value)?;
        only(
            &module,
            &["id", "name", "slot", "mode", "enabled", "instructions"],
        )?;
        let id = pattern(&module, "id", r"^[A-Za-z0-9_-]{1,64}$")?;
        let id_string = id.as_string().ok_or_else(invalid)?;
        if matches!(
            id_string.as_str(),
            "__proto__" | "prototype" | "constructor"
        ) || !ids.insert(id_string)
        {
            return Err(invalid());
        }
        let instructions = text(&module, "instructions", 4_000)?;
        let length = bytes(&instructions);
        total += length;
        if length > 4_000 || total > 16_000 {
            return Err(invalid());
        }
        let output = Object::new();
        put(&output, "id", &id)?;
        put(&output, "name", text(&module, "name", 40)?.as_ref())?;
        put(
            &output,
            "slot",
            &choice(&module, "slot", &["M1", "M3", "M4", "M5"])?,
        )?;
        put(
            &output,
            "mode",
            &choice(&module, "mode", &["append", "replace"])?,
        )?;
        put(
            &output,
            "enabled",
            &boolean(own(&module, "enabled")?)?.into(),
        )?;
        put(&output, "instructions", instructions.as_ref())?;
        modules.push(output.as_ref());
    }
    put(&output, "custom", modules.as_ref())?;
    Ok(output)
}

fn provenance(key: &str, fields: &[&str], value: JsValue) -> Validation<Object> {
    let input = record(value)?;
    let output = Object::new();
    match key {
        "continueFrom" => {
            only(&input, fields)?;
            put(&output, "runId", &pattern(&input, "runId", RUN_ID)?)?;
            let task = text(&input, "taskId", 200)?;
            if task.length() == 0 {
                return Err(invalid());
            }
            put(&output, "taskId", task.as_ref())?;
            put(
                &output,
                "commit",
                &pattern(&input, "commit", r"^[A-Za-z0-9]{1,128}$")?,
            )?;
            put(&output, "label", &title(&input, "label", 200)?)?;
            for (field, regex) in [
                ("taskVersion", r"^[A-Za-z0-9_.:-]{1,200}$"),
                ("sourceDigest", DIGEST),
                ("environmentDigest", DIGEST),
            ] {
                if get(&input, field)?.is_some() {
                    put(&output, field, &pattern(&input, field, regex)?)?;
                }
            }
            if get(&input, "file")?.is_some() {
                let value = text(&input, "file", 500)?;
                if value.length() == 0 || matches(value.as_ref(), r"\p{Cc}") {
                    return Err(invalid());
                }
                put(&output, "file", value.as_ref())?;
            }
        }
        "formalization" => {
            put(&output, "id", &pattern(&input, "id", RUN_ID)?)?;
            put(
                &output,
                "evidenceSha256",
                &pattern(&input, "evidenceSha256", DIGEST)?,
            )?;
        }
        "problemBudget" => {
            put(
                &output,
                "runId",
                &pattern(&input, "runId", r"^[a-f0-9-]{1,36}$")?,
            )?;
            if get(&input, "projectId")?.is_some() {
                put(&output, "projectId", &pattern(&input, "projectId", ID)?)?;
            }
        }
        "sharedProofOrigin" | "classicOrigin" => {
            put(&output, fields[0], &pattern(&input, fields[0], SLUG)?)?;
            put(&output, "title", &title(&input, "title", 500)?)?;
            put(&output, fields[2], &pattern(&input, fields[2], DIGEST)?)?;
        }
        "libraryProposalOrigin" => {
            put(&output, "projectId", &pattern(&input, "projectId", ID)?)?;
            put(&output, "feedbackId", &pattern(&input, "feedbackId", ID)?)?;
            put(
                &output,
                "trialDigest",
                &pattern(&input, "trialDigest", DIGEST)?,
            )?;
        }
        _ => unreachable!(),
    }
    Ok(output)
}

fn budget(object: &Object, key: &str) -> Validation<JsString> {
    let value = text(object, key, 24)?;
    let editable = r"^[+-]?(?:(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d*)?|\.)?$";
    if !matches(value.as_ref(), editable) {
        return Err(invalid());
    }
    Ok(value)
}

fn validate(input: Object) -> Validation<Object> {
    let output = Object::new();
    for (key, max) in [
        ("providerId", 64),
        ("model", 128),
        ("source", SOURCE_BYTES),
        ("task", TASK_BYTES),
    ] {
        let value = text(&input, key, max)?;
        if matches!(key, "source" | "task") && bytes(&value) > max as usize {
            return Err(invalid());
        }
        put(&output, key, value.as_ref())?;
    }
    for key in ["maxTurns", "maxRunSeconds", "workers", "maxTotalTokens"] {
        if key != "maxTotalTokens" || get(&input, key)?.is_some() {
            put(&output, key, budget(&input, key)?.as_ref())?;
        }
    }
    for (key, choices) in [
        (
            "effort",
            &["none", "low", "medium", "high", "xhigh", "max"][..],
        ),
        ("environment", &["standard", "mathlib"][..]),
        ("coordination", &["cooperative", "independent"][..]),
        ("explanationLanguage", &["zh", "en"][..]),
        ("researchMode", &["legacy", "skill"][..]),
        ("skillLoading", &["native", "file"][..]),
    ] {
        if matches!(key, "effort" | "environment" | "coordination") || get(&input, key)?.is_some() {
            put(&output, key, &choice(&input, key, choices)?)?;
        }
    }
    if let Some(value) = get(&input, "autoExplain")? {
        put(&output, "autoExplain", &boolean(value)?.into())?;
    }
    if let Some(value) = get(&input, "nativeTeamCapacity")? {
        let capacity = value.as_f64().ok_or_else(invalid)?;
        if !(2.0..=8.0).contains(&capacity) || capacity.fract() != 0.0 {
            return Err(invalid());
        }
        put(&output, "nativeTeamCapacity", &value)?;
        if let Some(profiles) = get(&input, "nativeTeamPreferredProfiles")? {
            let output_profiles = Array::new();
            for profile in array(profiles, 256)?.iter() {
                let profile = string(profile)?.trim();
                if !(1..=100).contains(&profile.length()) {
                    return Err(invalid());
                }
                output_profiles.push(profile.as_ref());
            }
            put(
                &output,
                "nativeTeamPreferredProfiles",
                output_profiles.as_ref(),
            )?;
        }
    }
    if let Some(value) = get(&input, "planApproval")?
        && boolean(value)?
    {
        put(&output, "planApproval", &JsValue::TRUE)?;
    }
    put(
        &output,
        "templateId",
        text(&input, "templateId", 64)?.as_ref(),
    )?;
    if let Some(value) = get(&input, "knowledgeDigest")? {
        if value.is_null() {
            put(&output, "knowledgeDigest", &value)?;
        } else {
            put(
                &output,
                "knowledgeDigest",
                text(&input, "knowledgeDigest", 256)?.as_ref(),
            )?;
        }
    }
    if let Some(value) = get(&input, "modulePlan")? {
        put(&output, "modulePlan", module_plan(value)?.as_ref())?;
    }
    for &(key, fields) in PROVENANCE {
        if let Some(value) = get(&input, key)? {
            put(&output, key, provenance(key, fields, value)?.as_ref())?;
        }
    }
    Ok(output)
}

pub(crate) fn envelope(input: JsValue) -> Validation<Object> {
    let output = Object::new();
    put(&output, "schema", &SCHEMA.into())?;
    put(&output, "draft", validate(record(input)?)?.as_ref())?;
    Ok(output)
}

pub(crate) fn decode(value: JsValue) -> Validation<Object> {
    let object = record(value)?;
    let schema = own(&object, "schema")?;
    if schema == SCHEMA {
        return validate(record(own(&object, "draft")?)?);
    }
    if !ARCHIVES.iter().any(|&entry| schema == entry) {
        return Err(invalid());
    }
    let run = record(own(&object, "run")?)?;
    let draft = Object::new();
    for &key in REQUIRED.iter().chain(SETTINGS) {
        if key == "templateId" {
            continue;
        }
        let value = if REQUIRED.contains(&key) {
            Some(own(&run, key)?)
        } else {
            get(&run, key)?
        };
        if let Some(mut value) = value {
            if matches!(
                key,
                "maxTurns" | "maxRunSeconds" | "workers" | "maxTotalTokens"
            ) {
                let number = value
                    .as_f64()
                    .filter(|number| number.is_finite())
                    .ok_or_else(invalid)?;
                let divisor = if key == "maxTotalTokens" { 10_000. } else { 1. };
                value = Number::from(number / divisor)
                    .to_string_with_radix(10)?
                    .into();
            }
            put(&draft, key, &value)?;
        }
    }
    put(&draft, "templateId", &"".into())?;
    validate(draft)
}

/// Local recovery permits unfinished values which cannot be persisted.
pub(crate) fn snapshot(value: JsValue) -> Validation<Object> {
    let input = record(value)?;
    let output = Object::new();
    copy_fields(&input, &output, REQUIRED)?;
    for &key in SETTINGS {
        if let Some(value) = get(&input, key)? {
            if value.is_undefined() || (key == "planApproval" && value != true) {
                continue;
            }
            let copied = match key {
                "modulePlan" => structured_clone(&value)?,
                "nativeTeamPreferredProfiles" => {
                    if get(&input, "nativeTeamCapacity")?.is_none() {
                        continue;
                    }
                    Array::from(&value).into()
                }
                _ => value,
            };
            put(&output, key, &copied)?;
        }
    }
    for &(key, fields) in PROVENANCE {
        if let Some(value) = get(&input, key)?.filter(|value| value.is_truthy()) {
            let reference = Object::new();
            copy_fields(&record(value)?, &reference, fields)?;
            put(&output, key, reference.as_ref())?;
        }
    }
    Ok(output)
}

#[wasm_bindgen]
pub fn encode_task_draft(input: JsValue) -> Validation<JsString> {
    envelope(input)
        .and_then(|value| JSON::stringify(value.as_ref()))
        .map_err(|_| error(INVALID))
}

#[wasm_bindgen]
pub fn decode_task_draft(input: JsValue) -> Validation<Object> {
    decode(input).map_err(|_| error(INVALID))
}

#[wasm_bindgen]
pub fn editable_task_draft(
    draft: Object,
    unresolved: bool,
    environment: Option<String>,
) -> Validation<Object> {
    let environment = environment.as_deref().unwrap_or("mathlib");
    if unresolved || own(&draft, "environment")? == environment {
        return Ok(draft);
    }
    for &(key, _) in PROVENANCE {
        if get(&draft, key)?.is_some_and(|value| value.is_truthy()) {
            return Ok(draft);
        }
    }
    let output = snapshot(draft.into())?;
    put(&output, "environment", &environment.into())?;
    Ok(output)
}

#[wasm_bindgen]
pub async fn read_task_draft_file(file: JsValue) -> Validation<Object> {
    let metadata = |key: &str| Reflect::get(&file, &key.into()).map_err(|_| error(READ_ERROR));
    let name = metadata("name")?;
    let size = metadata("size")?;
    if !name
        .as_string()
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".json"))
    {
        return Err(error("请选择 .json 任务文件"));
    }
    if !size
        .as_f64()
        .is_some_and(|size| (0.0..=f64::from(FILE_BYTES)).contains(&size) && size.fract() == 0.0)
    {
        return Err(error("任务文件超过 16 MiB 上限或大小无效"));
    }
    let read: Function = metadata("arrayBuffer")?
        .dyn_into()
        .map_err(|_| error(READ_ERROR))?;
    let request = read.call0(&file).map_err(|_| error(READ_ERROR))?;
    let buffer: ArrayBuffer = JsFuture::from(Promise::resolve(&request))
        .await
        .and_then(|buffer| buffer.dyn_into())
        .map_err(|_| error(READ_ERROR))?;
    if buffer.byte_length() > FILE_BYTES {
        return Err(error("任务文件超过 16 MiB 上限"));
    }
    let options = web_sys::TextDecoderOptions::new();
    options.set_fatal(true);
    let decoder = web_sys::TextDecoder::new_with_label_and_options("utf-8", &options)
        .map_err(|_| error("任务文件需使用 UTF-8 编码"))?;
    let content = decoder
        .decode_with_buffer_source(buffer.as_ref())
        .map_err(|_| error("任务文件需使用 UTF-8 编码"))?;
    if content.contains('\0') {
        return Err(error("任务文件包含无效字符"));
    }
    let json = JSON::parse(&content).map_err(|_| error("任务文件不是有效 JSON"))?;
    decode_task_draft(json)
}
