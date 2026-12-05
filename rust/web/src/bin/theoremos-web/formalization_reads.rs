use crate::{
    ErrBox, ReadError, Resp, api_json,
    formalization_binding::{INVALID, bound, checked, value_digest},
    identity::{digest, record, run_list::Access},
    run_reads,
};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io, path::Path};
use theoremos_library::formalization::{self, report};
use url::Url;

const MISSING: ReadError = ReadError::Http(404, "形式化任务不存在或不属于当前会话。");

pub enum Route<'a> {
    List,
    Record(&'a str),
    Activity(&'a str),
}

pub(super) fn id(value: &str) -> bool {
    value.len() == 36
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

pub fn route(path: &str) -> Option<Route<'_>> {
    if path == "/api/formalizations" {
        return Some(Route::List);
    }
    let path = path.strip_prefix("/api/formalizations/")?;
    if let Some(task) = path.strip_suffix("/activity").filter(|task| id(task)) {
        return Some(Route::Activity(task));
    }
    id(path).then_some(Route::Record(path))
}

pub(super) fn provider(provider: &Value) -> Option<Url> {
    if !provider.get("harness").is_none_or(|value| value == "codex") {
        return None;
    }
    let base = Url::parse(provider["baseUrl"].as_str()?).ok()?;
    if crate::proof_explanations::gateway(provider)
        || (provider["id"] != "sub2api" && base.scheme() == "https")
    {
        Some(base)
    } else {
        None
    }
}

pub(super) fn choice(mut provider: Value, base: &Url, key: &str) -> Value {
    provider["defaultModel"] = if provider["id"] == "sub2api" {
        "deepseek-flash".into()
    } else {
        "gpt-6.1-sol".into()
    };
    provider["key"] = key.into();
    if provider["id"] == "openai" && base.origin().ascii_serialization() == "https://api.openai.com"
    {
        provider["keyUrl"] = "https://platform.openai.com/api-keys".into();
    }
    provider
}

pub(super) fn generation(config: &Value, readiness: &Value, providers: Vec<Value>) -> Value {
    let provider = providers.first();
    let available = provider.is_some() && config["enabled"] == true && readiness["ready"] == true;
    let mut result = json!({
        "available":available, "solveAvailable":available && readiness["nativeTeam"] == true,
        "model":provider.map_or(json!("deepseek-flash"), |value| value["defaultModel"].clone()),
        "key":provider.map_or(json!("required"), |value| value["key"].clone()),
        "limits":config["limits"],"defaults":config["defaults"],"providers":providers
    });
    if let Some(provider) = provider {
        result["providerId"] = provider["id"].clone();
        if !available {
            result["reason"] = "runtime".into();
        }
    } else {
        result["reason"] = "provider".into();
    }
    result
}

pub(super) fn required(dir: &Path, owner: &str, task: &str) -> Result<Value, ReadError> {
    let saved = record(&dir.join("record.json"))?.ok_or(MISSING)?;
    if saved["owner"].as_str().map(digest).as_deref() != Some(owner)
        || saved["formalization"]["id"] != task
    {
        return Err(MISSING);
    }
    Ok(saved)
}

pub(super) fn owned_record(
    root: &Path,
    owner: &str,
    task: &str,
    live: Option<&Value>,
    detailed_view: bool,
) -> Result<Option<Value>, ReadError> {
    if !id(task) {
        return Ok(None);
    }
    let dir = root
        .join("owners")
        .join(owner)
        .join("formalizations")
        .join(task);
    let saved = match required(&dir, owner, task) {
        Ok(saved) => saved,
        Err(ReadError::Http(404, _)) => return Ok(None),
        Err(error) => return Err(error),
    };
    if detailed_view {
        detailed(&dir, &saved, live).map(Some)
    } else {
        Ok(Some(saved["formalization"].clone()))
    }
}

fn view(value: &Value, current: Option<&Value>) -> Value {
    let mut value = value.clone();
    if matches!(value["status"].as_str(), Some("queued" | "running"))
        && let Some(current) = current
    {
        for field in ["updatedAt", "progress", "activity", "queue"] {
            if let Some(data) = current.get(field) {
                value[field] = data.clone();
            }
        }
    }
    value
}

fn check_compiled(dir: &Path, value: &Value) -> Result<(), ReadError> {
    let Some(meta) = value.get("compiled") else {
        return Ok(());
    };
    let hash = meta["digest"]
        .as_str()
        .filter(|hash| valid_hash(hash))
        .ok_or(INVALID)?;
    let raw = record(&dir.join("compiled").join(format!("{hash}.json")))?.ok_or(INVALID)?;
    let candidate = formalization::parse_compiled(&raw).map_err(|_| INVALID)?;
    let frozen = json!({
        "requestDigest":candidate["requestDigest"],"inputDigest":candidate["inputDigest"],
        "sourceSha256":candidate["sourceSha256"],"snapshotDigest":candidate["snapshotDigest"],
        "targets":candidate["targets"]
    });
    if !bound(&candidate, value)
        || value_digest(&frozen) != hash
        || meta["source"] != candidate["candidate"]["source"]
        || meta["sourceSha256"] != candidate["sourceSha256"]
    {
        return Err(INVALID);
    }
    Ok(())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn audit_matches(
    dir: &Path,
    evidence: &Value,
    value: &Value,
    evidence_sha: &Value,
) -> bool {
    let background = &value["backgroundReview"];
    let result = &background["result"];
    let request = &evidence["request"];
    let session = &result["session"];
    let date = |field: &str| {
        chrono::DateTime::parse_from_rfc3339(result[field].as_str().unwrap_or("")).ok()
    };
    let input = json!({
        "schema":"theorem-os.formalization-audit-input.v1","model":result["model"],
        "effort":result["effort"],"original":request["statement"],
        "source":evidence["candidate"]["source"],"snapshot":evidence["snapshot"],
    });
    let is_text = |value: &Value| {
        value
            .as_str()
            .is_some_and(|text| !text.trim().is_empty() && text.encode_utf16().count() <= 32_000)
    };
    let required_fields = [
        "schema",
        "evidenceSha256",
        "sourceSha256",
        "snapshotDigest",
        "originalSha256",
        "environmentDigest",
        "model",
        "effort",
        "review",
        "startedAt",
        "finishedAt",
        "session",
    ];
    evidence["schema"] == "theorem-os.formalization-evidence.v4"
        && result.as_object().is_some_and(|obj| {
            obj.len() == required_fields.len()
                && required_fields.iter().all(|field| obj.contains_key(*field))
        })
        && result["schema"] == "theorem-os.formalization-audit.v1"
        && result["evidenceSha256"] == *evidence_sha
        && result["sourceSha256"] == evidence["sourceSha256"]
        && result["snapshotDigest"] == value_digest(&evidence["snapshot"])
        && result["originalSha256"] == request["statementSha256"]
        && result["environmentDigest"] == request["environmentDigest"]
        && background["evidenceSha256"] == *evidence_sha
        && background["sourceSha256"] == evidence["sourceSha256"]
        && background["status"] == result["review"]["verdict"]
        && result["model"] == value["model"]
        && result["effort"] == value["effort"]
        && date("startedAt")
            .zip(date("finishedAt"))
            .is_some_and(|(start, end)| start <= end)
        && is_text(&session["threadId"])
        && is_text(&session["turnId"])
        && session["usage"].is_object()
        && session
            .as_object()
            .is_some_and(|obj| obj.len() == 6 + usize::from(obj.contains_key("completionReason")))
        && (session["status"] == "completed" && session.get("completionReason").is_none()
            || session["status"] == "submitted"
                && session["completionReason"] == "validated-output")
        && session["inputDigest"] == value_digest(&input)
        && session["outputDigest"] == value_digest(&result["review"])
        && evidence["sessions"].as_array().is_some_and(|sessions| {
            sessions
                .iter()
                .all(|item| item["threadId"] != session["threadId"])
        })
        && formalization::audit::check_review(
            request["statement"].as_str().unwrap_or_default(),
            evidence["candidate"]["source"].as_str().unwrap_or_default(),
            evidence["snapshot"]["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item["context"]["type"].as_str()),
            &result["review"],
        )
        .is_ok()
        && record(&dir.join("audit.json"))
            .ok()
            .flatten()
            .is_some_and(|saved| value_digest(&saved) == value_digest(result))
}

pub(super) fn detailed(
    dir: &Path,
    saved: &Value,
    current: Option<&Value>,
) -> Result<Value, ReadError> {
    let mut value = view(&saved["formalization"], current);
    check_compiled(dir, &value)?;
    if matches!(value["status"].as_str(), Some("review" | "confirmed")) {
        let raw = record(&dir.join("evidence.json"))
            .map_err(|_| INVALID)?
            .ok_or(INVALID)?;
        let evidence = checked(&raw, saved)?;
        let mut projected = report::data(&evidence).map_err(|_| INVALID)?;
        if value["backgroundReview"].get("result").is_some()
            && !audit_matches(dir, &evidence, &value, &saved["evidenceSha256"])
        {
            value["backgroundReview"]["status"] = "error".into();
            value["backgroundReview"]["reason"] = "formalization_audit_evidence_changed".into();
            value["backgroundReview"]
                .as_object_mut()
                .unwrap()
                .shift_remove("result");
        }
        if let Some(background) = value.get("backgroundReview") {
            projected["backgroundReview"] = background.clone();
        }
        value["report"] = projected;
    }
    Ok(value)
}

pub(super) fn list(
    dir: &Path,
    owner: &str,
    live: &HashMap<String, Value>,
) -> Result<Vec<Value>, ReadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut values = Vec::new();
    for entry in entries {
        let entry = entry?;
        if let Some(task) = entry.file_name().to_str().filter(|task| id(task)) {
            match required(&entry.path(), owner, task) {
                Ok(saved) => values.push(view(&saved["formalization"], live.get(task))),
                Err(ReadError::Http(404, _)) => (),
                Err(error) => return Err(error),
            }
        }
    }
    values.sort_by(|left, right| right["createdAt"].as_str().cmp(&left["createdAt"].as_str()));
    Ok(values)
}

fn body(
    route: Route<'_>,
    url: &Url,
    dir: &Path,
    owner: &str,
    live: &HashMap<String, Value>,
    generation: Option<Value>,
) -> Result<Value, ReadError> {
    match route {
        Route::List => {
            Ok(json!({"formalizations":list(dir, owner, live)?,"generation":generation}))
        }
        Route::Record(task) => {
            let dir = dir.join(task);
            let saved = required(&dir, owner, task)?;
            Ok(json!({"formalization":detailed(&dir, &saved, live.get(task))?}))
        }
        Route::Activity(task) => {
            let after = url
                .query_pairs()
                .find(|(key, _)| key == "after")
                .map_or(Some(0), |(_, value)| run_reads::number(&value))
                .ok_or(ReadError::Http(400, "动作游标无效。"))?;
            let dir = dir.join(task);
            let saved = required(&dir, owner, task)?;
            let view = view(&saved["formalization"], live.get(task));
            let (activity, _, _) = run_reads::page(&dir.join("activity"), after, 500)?;
            Ok(json!({
                "activity":activity, "count":view["activity"]["count"].as_u64().unwrap_or(0),
                "dropped":view["activity"]["dropped"].as_u64().unwrap_or(0),
            }))
        }
    }
}

pub fn response(
    access: Access,
    data: &Path,
    url: &Url,
    accept: &str,
    live: HashMap<String, Value>,
    generation: Option<Value>,
) -> Result<Resp, ErrBox> {
    let dir = data
        .join("owners")
        .join(&access.owner)
        .join("formalizations");
    let value = body(
        route(url.path()).unwrap(),
        url,
        &dir,
        &access.owner,
        &live,
        generation,
    );
    let mut response = api_json(value, accept)?;
    response
        .headers_mut()
        .insert("x-theoremos-owner", access.owner.parse()?);
    if let Some(cookie) = access.cookie {
        response.headers_mut().append("set-cookie", cookie.parse()?);
    }
    Ok(response)
}
