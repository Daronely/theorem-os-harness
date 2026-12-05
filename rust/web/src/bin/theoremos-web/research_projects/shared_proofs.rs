//! Recipient-owned references to revocable proof shares and copies of original problems.
use super::{ReadError, digest, json, record, view::Viewer, write};
use crate::{
    identity, record_file,
    research_assets::{reads::names, segment},
    run_share_lock,
};
use serde_json::Value;
use std::path::PathBuf;
use theoremos_lean::configuration::canonical_json;
use url::Url;

type Result<T> = std::result::Result<T, ReadError>;
const INVALID: ReadError = ReadError::Http(400, "分享接续请求格式无效。");
const MISSING: ReadError = ReadError::Http(404, "收藏的分享不可访问。");
const CHANGED: ReadError = ReadError::Http(409, "分享内容已变化，请重新打开分享后再操作。");
const CLASH: ReadError = ReadError::Http(409, "请求 ID 已用于另一项分享接续操作。");

pub(crate) enum Route {
    Registered,
    Register,
    Read(String),
    Prepare(String),
    Prepared(String),
    Unsupported,
}

impl Route {
    pub(super) fn writes(&self) -> bool {
        matches!(self, Self::Register | Self::Prepare(_))
    }
}

pub(super) fn route(method: &str, path: &str) -> Option<Route> {
    let tail = path.strip_prefix("/api/research/shared-proofs")?;
    if !tail.is_empty() && !tail.starts_with('/') {
        return None;
    }
    let parts = tail
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    Some(match (method, parts.as_slice()) {
        ("GET", []) => Route::Registered,
        ("POST", []) => Route::Register,
        ("GET", ["preparations", id]) => Route::Prepared((*id).into()),
        ("GET", [id]) => Route::Read((*id).into()),
        ("POST", [id, "prepare"]) => Route::Prepare((*id).into()),
        _ => Route::Unsupported,
    })
}

fn root(viewer: &Viewer) -> Result<PathBuf> {
    if viewer.owner.is_empty() || viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    Ok(viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("shared-proofs"))
}

fn key(value: &str) -> Result<&str> {
    segment(value, false).then_some(value).ok_or(INVALID)
}

fn hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn fingerprint(value: &Value) -> String {
    digest(&canonical_json(value))
}

fn arguments<'a>(input: &'a Value, allowed: &[&str]) -> Result<&'a str> {
    let fields = input.as_object().ok_or(INVALID)?;
    if fields.len() != allowed.len() || allowed.iter().any(|key| !fields.contains_key(*key)) {
        return Err(INVALID);
    }
    key(input["requestId"].as_str().ok_or(INVALID)?)
}

fn read_reference(viewer: &Viewer, id: &str, reference: &Value) -> Result<Value> {
    let token = reference["token"].as_str().ok_or(MISSING)?;
    let share = identity::share(viewer.root, token)?["share"].take();
    if reference["digest"] != fingerprint(&share) {
        return Err(CHANGED);
    }
    Ok(json!({"id":id,"digest":reference["digest"],"share":share}))
}

pub(super) fn read(viewer: &Viewer, id: &str) -> Result<Value> {
    key(id)?;
    let file = root(viewer)?.join("references").join(format!("{id}.json"));
    let reference = record(&file)?.ok_or(MISSING)?;
    read_reference(viewer, id, &reference)
}

fn registered(viewer: &Viewer, url: &Url) -> Result<Value> {
    let token_digest = super::view::query_param(url, "tokenDigest")
        .filter(|value| hash(value))
        .ok_or(INVALID)?;
    let references = root(viewer)?.join("references");
    for name in names(&references)? {
        let Some(id) = name.strip_suffix(".json").filter(|id| key(id).is_ok()) else {
            continue;
        };
        if let Some(reference) = record(&references.join(&name))?
            && reference["id"] == id
            && reference["token"]
                .as_str()
                .is_some_and(|token| digest(token) == token_digest)
        {
            let reading = read_reference(viewer, id, &reference)?;
            return Ok(json!({"item":{"id":reading["id"],"digest":reading["digest"]}}));
        }
    }
    Ok(json!({}))
}

fn register(viewer: &Viewer, input: Value) -> Result<Value> {
    let directory = root(viewer)?;
    let request = arguments(&input, &["requestId", "token"])?;
    let token = input["token"]
        .as_str()
        .filter(|token| {
            token.len() == 32
                && token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        .ok_or(INVALID)?;
    let _shares = run_share_lock::lock(viewer.root)?;
    let share = identity::share(viewer.root, token)?["share"].take();
    let share_digest = fingerprint(&share);
    let id = format!(
        "shared_{}",
        &digest(&format!("{}\0{token}", viewer.owner))[..32]
    );
    let request_file = directory.join("requests").join(format!("{request}.json"));
    let request_digest = fingerprint(&input);
    let previous = record(&request_file)?;
    if previous
        .as_ref()
        .is_some_and(|receipt| receipt["digest"] != request_digest)
    {
        return Err(CLASH);
    }
    if previous.is_none() {
        record_file::write_record(&request_file, &json!({"digest":request_digest,"id":id}))?;
    }
    record_file::write_record(
        &directory.join("references").join(format!("{id}.json")),
        &json!({"id":id,"token":token,"digest":share_digest}),
    )?;
    Ok(json!({"id":id,"digest":share_digest,"share":share}))
}

fn prepare(viewer: &Viewer, id: &str, input: Value) -> Result<Value> {
    key(id)?;
    let request = arguments(&input, &["requestId", "expectedDigest", "confirmed"])?;
    let expected = input["expectedDigest"]
        .as_str()
        .filter(|value| hash(value))
        .ok_or(INVALID)?;
    if input["confirmed"] != true {
        return Err(INVALID);
    }
    let draft = format!(
        "shared_draft_{}",
        &digest(&format!("{}\0{request}", viewer.owner))[..32]
    );
    let file = root(viewer)?
        .join("preparations")
        .join(format!("{draft}.json"));
    let request_digest = fingerprint(&json!({"id":id,"input":input}));
    if let Some(mut saved) = record(&file)? {
        if saved["requestDigest"] != request_digest {
            return Err(CLASH);
        }
        return Ok(saved["item"].take());
    }
    let _shares = run_share_lock::lock(viewer.root)?;
    let reading = read(viewer, id)?;
    if reading["digest"] != expected {
        return Err(CHANGED);
    }
    let share = &reading["share"];
    let text = |key| {
        share[key]
            .as_str()
            .ok_or_else(|| ReadError::Invalid("invalid stored proof share".into()))
    };
    let item = json!({
        "id":draft,"title":text("title")?,"source":text("source")?,"task":text("task")?,
        "environment":text("environment")?,"preparedAt":write::now(),
        "origin":{
            "kind":"shared-proof","readingId":id,"title":text("title")?,"sharedAt":text("sharedAt")?,
            "digest":expected,"sourceDigest":digest(text("source")?),"proofDigest":digest(text("proof")?),
            "href":format!("share.html?reading={id}"),
        },
    });
    record_file::write_record(&file, &json!({"requestDigest":request_digest,"item":item}))?;
    Ok(item)
}

fn prepared(viewer: &Viewer, id: &str) -> Result<Value> {
    key(id)?;
    let file = root(viewer)?
        .join("preparations")
        .join(format!("{id}.json"));
    let mut saved = record(&file)?.ok_or(ReadError::Http(404, "分享研究草稿不存在或不属于你。"))?;
    Ok(saved["item"].take())
}

pub(super) fn handle(
    viewer: &Viewer,
    url: &Url,
    route: Route,
    input: Value,
) -> Result<(u16, Value)> {
    let (status, item) = match route {
        Route::Registered => return Ok((200, registered(viewer, url)?)),
        Route::Register => (201, register(viewer, input)?),
        Route::Read(id) => (200, read(viewer, &id)?),
        Route::Prepare(id) => (201, prepare(viewer, &id, input)?),
        Route::Prepared(id) => (200, prepared(viewer, &id)?),
        Route::Unsupported => return Err(ReadError::Http(405, "此分享接续操作不支持该请求方式。")),
    };
    Ok((status, json!({"item":item})))
}
