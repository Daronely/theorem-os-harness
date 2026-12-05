//! Request shape and normalization shared by the hosted proof admission paths.
use super::{ReadError, provider_config::valid_key};
use serde_json::{Map, Value};
use theoremos_lean::declarations::whitespace;
use theoremos_library::module_plan::{ascii_id, valid_plan};

const BAD_INPUT: ReadError =
    ReadError::Http(400, "请检查题目、API Key、模型、模块方案及运行预算。");
const BAD_REQUEST_ID: ReadError = ReadError::Http(400, "提交请求标识无效或不一致。");

pub(super) struct Submission {
    pub(super) input: Value,
    pub(super) request_id: Option<String>,
    pub(super) save_key: bool,
    pub(super) legacy_environment_omitted: bool,
}

fn only_fields(fields: &Map<String, Value>, allowed: &[&str]) -> bool {
    fields.keys().all(|field| allowed.contains(&field.as_str()))
}

pub(super) fn uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn bounded(text: &str, max: usize) -> bool {
    !text.is_empty() && text.encode_utf16().count() <= max
}

fn optional_string(
    fields: &Map<String, Value>,
    field: &str,
    valid: impl FnOnce(&str) -> bool,
) -> bool {
    fields
        .get(field)
        .is_none_or(|value| value.as_str().is_some_and(valid))
}

fn trim(value: &mut Value) -> Result<&str, ReadError> {
    let original = value.as_str().ok_or(BAD_INPUT)?;
    let trimmed = original.trim_matches(whitespace);
    if trimmed.len() != original.len() {
        *value = trimmed.to_owned().into();
    }
    Ok(value.as_str().expect("trimmed string"))
}

fn integer(
    fields: &mut Map<String, Value>,
    field: &str,
    min: u64,
    max: u64,
    default: Option<u64>,
) -> Result<(), ReadError> {
    if let Some(value) = fields.get_mut(field) {
        let number = value.as_f64().ok_or(BAD_INPUT)?;
        let integer = number as u64;
        if number != integer as f64 || (!(min..=max).contains(&integer) && default != Some(integer))
        {
            return Err(BAD_INPUT);
        }
        *value = integer.into();
    } else if let Some(default) = default {
        fields.insert(field.into(), default.into());
    }
    Ok(())
}

fn pinned_asset(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    only_fields(fields, &["assetId", "version", "digest"])
        && value["assetId"].is_string()
        && value["version"].is_string()
        && optional_string(fields, "digest", |_| true)
}

fn research_selection(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    only_fields(fields, &["agent", "skills", "libraries"])
        && fields.get("agent").is_none_or(pinned_asset)
        && ["skills", "libraries"].iter().all(|field| {
            fields.get(*field).is_none_or(|value| {
                value
                    .as_array()
                    .is_some_and(|values| values.len() <= 32 && values.iter().all(pinned_asset))
            })
        })
}

fn experiment_origin(value: &Value, library: bool) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    fn string(value: &Value, key: &str, valid: impl FnOnce(&str) -> bool) -> bool {
        value[key].as_str().is_some_and(valid)
    }
    let project = string(value, "projectId", |id| ascii_id(id, 128, false));
    if library {
        project
            && only_fields(fields, &["projectId", "feedbackId", "trialDigest"])
            && string(value, "feedbackId", |id| ascii_id(id, 128, false))
            && string(value, "trialDigest", digest)
    } else {
        project && only_fields(fields, &["projectId", "runId"]) && string(value, "runId", uuid)
    }
}

fn continuation(value: &mut Value) -> Result<(), ReadError> {
    let fields = value.as_object_mut().ok_or(BAD_INPUT)?;
    let ordinary =
        |text: &str, max: usize| bounded(text, max) && !text.chars().any(char::is_control);
    if !only_fields(
        fields,
        &[
            "runId",
            "taskId",
            "commit",
            "taskVersion",
            "sourceDigest",
            "environmentDigest",
            "file",
            "label",
        ],
    ) || !fields
        .get("runId")
        .and_then(Value::as_str)
        .is_some_and(|id| {
            id.len() == 36
                && id
                    .bytes()
                    .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f' | b'-'))
        })
        || !fields
            .get("taskId")
            .and_then(Value::as_str)
            .is_some_and(|id| bounded(id, 200))
        || !fields
            .get("commit")
            .and_then(Value::as_str)
            .is_some_and(|c| {
                (1..=128).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric())
            })
        || !optional_string(fields, "taskVersion", |v| bounded(v, 200))
        || !optional_string(fields, "sourceDigest", digest)
        || !optional_string(fields, "environmentDigest", digest)
        || !optional_string(fields, "file", |v| ordinary(v, 1000))
        || !ordinary(trim(fields.get_mut("label").ok_or(BAD_INPUT)?)?, 200)
    {
        return Err(BAD_INPUT);
    }
    Ok(())
}

fn sort_plan(value: &mut Value) -> Result<(), ReadError> {
    if !valid_plan(value) {
        return Err(BAD_INPUT);
    }
    // The compatibility dispatcher compares the plan against the selected Agent's
    // Zod-normalized plan by serialized field order.
    fn reorder(value: &mut Value, fields: &[&str]) {
        let order = value.as_object_mut().expect("validated plan object");
        let mut source = std::mem::take(order);
        order.extend(fields.iter().map(|field| {
            (
                (*field).to_owned(),
                source.shift_remove(*field).expect("validated plan field"),
            )
        }));
    }
    reorder(value, &["scheduler", "context", "custom"]);
    for rule in value["custom"]
        .as_array_mut()
        .expect("validated plan rules")
    {
        reorder(
            rule,
            &["id", "name", "slot", "mode", "enabled", "instructions"],
        );
    }
    Ok(())
}

pub(super) fn parse(mut body: Value, header_id: Option<&str>) -> Result<Submission, ReadError> {
    let fields = body.as_object_mut().ok_or(BAD_INPUT)?;
    if !only_fields(
        fields,
        &[
            "requestId",
            "providerId",
            "apiKey",
            "saveKey",
            "model",
            "effort",
            "environment",
            "source",
            "task",
            "maxTurns",
            "maxRunSeconds",
            "maxTotalTokens",
            "workers",
            "coordination",
            "autoExplain",
            "explanationLanguage",
            "researchMode",
            "skillLoading",
            "portfolioExploration",
            "portfolioSeconds",
            "nativeTeamCapacity",
            "nativeTeamPreferredProfiles",
            "planApproval",
            "modulePlan",
            "researchSelection",
            "libraryProposalOrigin",
            "budgetOrigin",
            "knowledgeDigest",
            "formalizationId",
            "continueFrom",
        ],
    ) || !fields
        .get("providerId")
        .and_then(Value::as_str)
        .is_some_and(|v| bounded(v, 40))
        || !fields
            .get("apiKey")
            .and_then(Value::as_str)
            .is_some_and(|v| v.is_empty() || valid_key(v))
        || !fields
            .get("effort")
            .and_then(Value::as_str)
            .is_some_and(|v| matches!(v, "none" | "low" | "medium" | "high" | "xhigh" | "max"))
        || !optional_string(fields, "requestId", |v| ascii_id(v, 128, false))
    {
        return Err(BAD_INPUT);
    }
    for flag in [
        "saveKey",
        "autoExplain",
        "portfolioExploration",
        "planApproval",
    ] {
        if fields.get(flag).is_some_and(|value| !value.is_boolean()) {
            return Err(BAD_INPUT);
        }
    }
    for (field, options) in [
        ("environment", &["standard", "mathlib"][..]),
        ("coordination", &["cooperative", "independent"][..]),
        ("explanationLanguage", &["zh", "en"][..]),
        ("researchMode", &["legacy", "skill"][..]),
        ("skillLoading", &["native", "file"][..]),
    ] {
        if !optional_string(fields, field, |value| options.contains(&value)) {
            return Err(BAD_INPUT);
        }
    }
    let model = trim(fields.get_mut("model").ok_or(BAD_INPUT)?)?.as_bytes();
    if !(1..=128).contains(&model.len())
        || !model[0].is_ascii_alphanumeric()
        || !model
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(b))
    {
        return Err(BAD_INPUT);
    }
    let task = trim(fields.get_mut("task").ok_or(BAD_INPUT)?)?;
    if task.is_empty() || task.len() > 8_000 {
        return Err(BAD_INPUT);
    }
    let has_formalization = fields.contains_key("formalizationId");
    let source = fields
        .get_mut("source")
        .filter(|source| source.as_str().is_some_and(|s| s.len() <= 128 * 1024))
        .ok_or(BAD_INPUT)?;
    if has_formalization {
        if source.as_str().unwrap().trim_matches(whitespace).is_empty() {
            return Err(BAD_INPUT);
        }
    } else if trim(source)?.is_empty() {
        return Err(BAD_INPUT);
    }
    for (field, min, max, default) in [
        ("maxTurns", 1, 20, Some(0)),
        ("maxRunSeconds", 30, 900, Some(0)),
        ("maxTotalTokens", 10_000, 100_000_000, Some(0)),
        ("workers", 1, 4, Some(1)),
        ("portfolioSeconds", 1, 86_400, None),
        ("nativeTeamCapacity", 2, 8, None),
    ] {
        integer(fields, field, min, max, default)?;
    }
    if let Some(value) = fields.get_mut("nativeTeamPreferredProfiles") {
        let profiles = value
            .as_array_mut()
            .filter(|a| a.len() <= 256)
            .ok_or(BAD_INPUT)?;
        for profile in profiles {
            if !bounded(trim(profile)?, 100) {
                return Err(BAD_INPUT);
            }
        }
    }
    if let Some(value) = fields.get_mut("modulePlan") {
        sort_plan(value)?;
    }
    if let Some(value) = fields.get_mut("continueFrom") {
        continuation(value)?;
    }
    if !optional_string(fields, "formalizationId", uuid)
        || fields
            .get("researchSelection")
            .is_some_and(|value| !research_selection(value))
        || fields
            .get("libraryProposalOrigin")
            .is_some_and(|value| !experiment_origin(value, true))
        || fields
            .get("budgetOrigin")
            .is_some_and(|value| !experiment_origin(value, false))
        || fields
            .get("knowledgeDigest")
            .is_some_and(|value| !value.is_null() && !value.as_str().is_some_and(digest))
    {
        return Err(BAD_INPUT);
    }

    let body_id = fields
        .shift_remove("requestId")
        .and_then(|value| value.as_str().map(str::to_owned));
    if header_id.is_some_and(|id| {
        !ascii_id(id, 128, false) || body_id.as_ref().is_some_and(|body_id| body_id != id)
    }) {
        return Err(BAD_REQUEST_ID);
    }
    let request_id = body_id.or_else(|| header_id.map(str::to_owned));
    let save_key = fields
        .shift_remove("saveKey")
        .is_some_and(|value| value == true);
    let legacy_environment_omitted = !fields.contains_key("environment");
    fields
        .entry("environment")
        .or_insert_with(|| "mathlib".into());
    fields
        .entry("coordination")
        .or_insert_with(|| "independent".into());
    if fields.get("planApproval") == Some(&Value::Bool(false)) {
        fields.shift_remove("planApproval");
    }
    Ok(Submission {
        input: body,
        request_id,
        save_key,
        legacy_environment_omitted,
    })
}
