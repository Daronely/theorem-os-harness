use super::{
    INVALID, ReadError, Result, Value, default_plan, digest, hash, is_digest, json, object,
    read_record,
    reads::{detail_release, rows, stored, view},
    references, segment, text, text_list, trim, valid_plan,
};
use crate::{record_file::write_record, session_http::millis};
use std::path::{Path, PathBuf};

const DRAFT_FIELDS: &[&str] = &["name", "description", "area", "visibility", "content"];
const VISIBILITY: &[&str] = &["public", "private"];
const TYPES: &[&str] = &["mathematics", "agent", "skill"];

pub(crate) fn request_id(input: &Value) -> Result<&str> {
    text(input).and_then(|input| segment(input, false).then_some(input).ok_or(INVALID))
}

pub(crate) fn expected_revision(input: &Value) -> Result<u64> {
    let n = input.as_f64().ok_or(INVALID)?;
    (n.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&n))
        .then_some(n as u64)
        .ok_or(INVALID)
}

pub(crate) fn now() -> String {
    millis(chrono::Utc::now().timestamp_millis())
}

pub(crate) fn revision(asset: &Value, expected: u64) -> Result<()> {
    if asset["revision"].as_u64() == Some(expected) {
        Ok(())
    } else {
        Err(ReadError::Http(409, "资产已更新，请刷新后重试。"))
    }
}

pub(crate) fn touch(asset: &mut Value) -> Result<()> {
    let revision = asset["revision"]
        .as_u64()
        .and_then(|rev| rev.checked_add(1))
        .ok_or_else(|| ReadError::Invalid("invalid research asset revision".into()))?;
    asset["revision"] = revision.into();
    asset["updatedAt"] = now().into();
    Ok(())
}

fn writer(owner: &str) -> Result<()> {
    if owner.is_empty() || owner == "public" {
        return Err(ReadError::Http(401, "请先登录后管理研究资产。"));
    }
    Ok(())
}

pub(crate) fn owned(data: &Path, owner: &str, id: &str) -> Result<Value> {
    writer(owner)?;
    let asset = stored(data, id)?;
    if asset["owner"] != owner {
        return Err(ReadError::Http(404, "研究资产不存在或不属于当前账号。"));
    }
    Ok(asset)
}

fn path(data: &Path, id: &str) -> PathBuf {
    data.join("research/assets").join(id).join("asset.json")
}

fn new_id(owner: &str, request: &str) -> String {
    format!("asset_{}", &hash(format!("{owner}\0{request}"))[..32])
}

pub(crate) fn operation(asset: &Value, request: &str, action: &Value) -> Result<Option<Value>> {
    let Some(prior) = asset["operations"].get(request) else {
        return Ok(None);
    };
    if prior["digest"] != digest(action) {
        return Err(ReadError::Http(409, "请求 ID 已用于另一份资产内容。"));
    }
    Ok(Some(prior["result"].clone()))
}

pub(crate) fn commit(
    data: &Path,
    asset: &mut Value,
    request: &str,
    action: &Value,
    result: Value,
) -> Result<Value> {
    let ops = asset["operations"]
        .as_object_mut()
        .ok_or_else(|| ReadError::Invalid("invalid research asset operations".into()))?;
    if ops.len() >= 1024 {
        return Err(ReadError::Http(
            409,
            "此资产的修改记录已达上限，请派生新资产。",
        ));
    }
    ops.insert(
        request.to_owned(),
        json!({"digest":digest(action), "result":result}),
    );
    write_record(&path(data, request_id(&asset["id"])?), asset)?;
    Ok(result)
}

fn bounded(input: &Value, min: usize, max: usize, trimmed: bool) -> Result<&str> {
    let value = text(input)?;
    let value = if trimmed { trim(value) } else { value };
    (min..=max)
        .contains(&value.encode_utf16().count())
        .then_some(value)
        .ok_or(INVALID)
}

fn choice<'a>(input: &'a Value, options: &[&str]) -> Result<&'a str> {
    let value = text(input)?;
    options.contains(&value).then_some(value).ok_or(INVALID)
}

pub(super) fn normalize_text(
    body: &mut Value,
    key: &str,
    min: usize,
    max: usize,
    trimmed: bool,
) -> Result<()> {
    let value = bounded(&body[key], min, max, trimmed)?;
    if trimmed {
        body[key] = value.into();
    }
    Ok(())
}

fn default(body: &mut Value, key: &str, value: Value) {
    if body.get(key).is_none() {
        body[key] = value;
    }
}

fn normalize_metadata(body: &mut Value) -> Result<()> {
    for (key, min, max, trimmed) in [
        ("name", 1, 120, true),
        ("description", 0, 4000, false),
        ("area", 0, 120, true),
    ] {
        if body.get(key).is_some() {
            normalize_text(body, key, min, max, trimmed)?;
        }
    }
    if let Some(visibility) = body.get("visibility") {
        choice(visibility, VISIBILITY)?;
    }
    Ok(())
}

fn skill(mut body: Value) -> Result<Value> {
    object(&body, super::SKILL_FIELDS)?;
    default(&mut body, "instructions", json!(""));
    default(&mut body, "slots", json!(["M1"]));
    default(&mut body, "roles", json!([]));
    default(&mut body, "mode", json!("append"));
    let instructions = bounded(&body["instructions"], 0, 16_000, false)?;
    if instructions.contains('\0') {
        return Err(INVALID);
    }
    for key in ["steps", "inputs", "outputs", "examples"] {
        text_list(&body, key)?;
        default(&mut body, key, json!([]));
    }
    for (key, minimum, choices) in [
        ("slots", 1, ["M1", "M3", "M4", "M5"]),
        ("roles", 0, ["lead", "researcher", "engineer", "reviewer"]),
    ] {
        let entries = body[key]
            .as_array()
            .filter(|rows| (minimum..=4).contains(&rows.len()))
            .ok_or(INVALID)?;
        for item in entries {
            choice(item, &choices)?;
        }
    }
    choice(&body["mode"], &["append", "replace"])?;
    references(&body, "dependencies")?;
    default(&mut body, "dependencies", json!([]));
    Ok(body)
}

fn agent(mut body: Value) -> Result<Value> {
    object(
        &body,
        &[
            "environment",
            "providerId",
            "model",
            "effort",
            "workers",
            "coordination",
            "modulePlan",
            "skills",
            "libraries",
        ],
    )?;
    for (key, choices) in [
        ("environment", &["standard", "mathlib"][..]),
        (
            "effort",
            &["none", "low", "medium", "high", "xhigh", "max"][..],
        ),
        ("coordination", &["cooperative", "independent"][..]),
    ] {
        if let Some(value) = body.get(key) {
            choice(value, choices)?;
        }
    }
    if let Some(provider) = body.get("providerId") {
        let provider = text(provider)?;
        if provider.len() > 40
            || !provider
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
            || !provider
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        {
            return Err(INVALID);
        }
    }
    if let Some(model) = body.get("model") {
        let model = text(model)?;
        if model.len() > 128
            || !model
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            || !model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b':' | b'/' | b'-'))
        {
            return Err(INVALID);
        }
    }
    if let Some(workers) = body.get("workers") {
        let workers = expected_revision(workers)?;
        if workers > 4 {
            return Err(INVALID);
        }
        body["workers"] = workers.into();
    }
    default(&mut body, "modulePlan", default_plan());
    if !valid_plan(&body["modulePlan"]) {
        return Err(INVALID);
    }
    for key in ["skills", "libraries"] {
        references(&body, key)?;
        default(&mut body, key, json!([]));
    }
    Ok(body)
}

fn mathematics(mut body: Value) -> Result<Value> {
    object(&body, &["source", "usage"])?;
    let source = &body["source"];
    match text(&source["kind"])? {
        "knowledge" => {
            object(source, &["kind", "catalogDigest", "entryIds"])?;
            if !is_digest(text(&source["catalogDigest"])?) {
                return Err(INVALID);
            }
            let ids = source["entryIds"]
                .as_array()
                .filter(|ids| (1..=64).contains(&ids.len()))
                .ok_or(INVALID)?;
            for id in ids {
                request_id(id)?;
            }
        }
        "run" => {
            object(
                source,
                &[
                    "kind",
                    "runId",
                    "taskId",
                    "taskVersion",
                    "commit",
                    "scope",
                    "proofDigest",
                ],
            )?;
            request_id(&source["runId"])?;
            for key in ["taskId", "taskVersion"] {
                if let Some(value) = source.get(key) {
                    bounded(value, 1, 200, false)?;
                }
            }
            if let Some(scope) = source.get("scope") {
                choice(scope, &["original-proof", "checked-task"])?;
            }
            if let Some(commit) = source.get("commit") {
                let commit = text(commit)?;
                if !(7..=64).contains(&commit.len())
                    || !commit
                        .bytes()
                        .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(INVALID);
                }
            }
            if let Some(proof_digest) = source.get("proofDigest")
                && !is_digest(text(proof_digest)?)
            {
                return Err(INVALID);
            }
        }
        _ => return Err(INVALID),
    }
    if let Some(usage) = body.get_mut("usage") {
        object(usage, &["conditions", "result", "examples"])?;
        for key in ["conditions", "result"] {
            default(usage, key, json!(""));
            normalize_text(usage, key, 0, 4000, false)?;
        }
        default(usage, "examples", json!([]));
        let examples = usage["examples"]
            .as_array_mut()
            .filter(|values| values.len() <= 6)
            .ok_or(INVALID)?;
        for example in examples {
            object(
                example,
                &[
                    "id",
                    "title",
                    "declaration",
                    "type",
                    "proof",
                    "argumentNotes",
                ],
            )?;
            request_id(&example["id"])?;
            for (key, max) in [
                ("title", 160),
                ("declaration", 1000),
                ("type", 4000),
                ("proof", 12000),
            ] {
                normalize_text(example, key, 1, max, true)?;
            }
            default(example, "argumentNotes", json!(""));
            normalize_text(example, "argumentNotes", 0, 4000, false)?;
        }
    }
    Ok(body)
}

pub(super) fn content(kind: &str, body: &Value) -> Result<Value> {
    match kind {
        "agent" => agent(body.clone()),
        "skill" => skill(body.clone()),
        "mathematics" => mathematics(body.clone()),
        _ => Err(INVALID),
    }
}

fn draft(owner: &str, author: &str, id: &str, kind: &Value) -> Value {
    let time = now();
    json!({"owner":owner, "authorId":author, "id":id, "type":kind, "revision":1,
        "versions":[], "withdrawn":[], "operations":{}, "createdAt":time, "updatedAt":time})
}

pub(crate) fn create(data: &Path, owner: &str, author: &str, mut input: Value) -> Result<Value> {
    writer(owner)?;
    object(&input, &[DRAFT_FIELDS, &["requestId", "type"]].concat())?;
    for (key, value) in [("description", ""), ("area", ""), ("visibility", "private")] {
        default(&mut input, key, value.into());
    }
    normalize_metadata(&mut input)?;
    text(&input["name"])?;
    let kind = choice(&input["type"], TYPES)?;
    let request = request_id(&input["requestId"])?;
    let id = new_id(owner, request);
    let action = json!({"action":"create", "value":input});
    if let Some(prior) = read_record(&path(data, &id))? {
        return operation(&prior, request, &action)?
            .ok_or(ReadError::Http(409, "资产创建请求冲突。"));
    }
    let mut asset = draft(owner, author, &id, &input["type"]);
    for key in ["name", "description", "area", "visibility"] {
        asset[key] = input[key].clone();
    }
    asset["draft"] = content(kind, &input["content"])?;
    let result = view(data, &asset, owner)?;
    commit(data, &mut asset, request, &action, result)
}

pub(crate) fn update(data: &Path, owner: &str, id: &str, mut input: Value) -> Result<Value> {
    object(
        &input,
        &[DRAFT_FIELDS, &["requestId", "expectedRevision"]].concat(),
    )?;
    normalize_metadata(&mut input)?;
    let expected = expected_revision(&input["expectedRevision"])?;
    input["expectedRevision"] = expected.into();
    let request = request_id(&input["requestId"])?;
    let action = json!({"action":"update", "value":input});
    let mut asset = owned(data, owner, id)?;
    if let Some(prior) = operation(&asset, request, &action)? {
        return Ok(prior);
    }
    revision(&asset, expected)?;
    for key in ["name", "description", "area", "visibility"] {
        if let Some(value) = input.get(key) {
            asset[key] = value.clone();
        }
    }
    if let Some(body) = input.get("content") {
        asset["draft"] = content(text(&asset["type"])?, body)?;
    }
    touch(&mut asset)?;
    let result = view(data, &asset, owner)?;
    commit(data, &mut asset, request, &action, result)
}

pub(crate) fn fork(
    data: &Path,
    owner: &str,
    author: &str,
    id: &str,
    mut input: Value,
) -> Result<Value> {
    writer(owner)?;
    object(&input, &["requestId", "version", "name"])?;
    normalize_metadata(&mut input)?;
    let request = request_id(&input["requestId"])?;
    let version = text(&input["version"])?;
    if !segment(version, true) {
        return Err(INVALID);
    }
    let new = new_id(owner, request);
    let action = json!({"action":"fork", "sourceId":id, "value":input});
    if let Some(prior) = read_record(&path(data, &new))? {
        return operation(&prior, request, &action)?.ok_or(ReadError::Http(409, "派生请求冲突。"));
    }
    let source = stored(data, id)?;
    if rows(&source["withdrawn"]).iter().any(|v| v == version) {
        return Err(ReadError::Http(409, "所选版本已经撤回，请选择其他版本。"));
    }
    let release = detail_release(data, id, version, owner)?;
    let mut asset = draft(owner, author, &new, &release["type"]);
    asset["name"] = input.get("name").unwrap_or(&release["name"]).clone();
    for key in ["description", "area"] {
        asset[key] = release[key].clone();
    }
    asset["visibility"] = "private".into();
    asset["draft"] = release["content"].clone();
    asset["derivedFrom"] = json!({"assetId":id, "version":version, "digest":release["digest"]});
    if let Some(math) = release.get("mathematics") {
        asset["forkMathematics"] = math.clone();
    }
    let result = view(data, &asset, owner)?;
    commit(data, &mut asset, request, &action, result)
}
