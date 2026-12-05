//! Serve an owner's pinned knowledge catalog without loading the workbench backend.
use crate::{
    ErrBox, ReadError, Resp, api_json,
    identity::{record, run_list::Access},
    run_reads::number,
};
use serde_json::{Value, json};
use std::path::Path;
use theoremos_library::knowledge::{
    archive::Archive, pages, search_archived, search_archived_findings,
};
use url::Url;

type Result<T> = std::result::Result<T, ReadError>;
const CATALOG_MISSING: ReadError = ReadError::Http(404, "知识版本不存在或不属于当前会话。");

pub enum Route<'a> {
    Catalogs,
    Search,
    Entry(&'a str),
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn route(path: &str) -> Option<Route<'_>> {
    match path.strip_prefix("/api/knowledge/")? {
        "catalogs" => Some(Route::Catalogs),
        "search" => Some(Route::Search),
        id if digest(id) => Some(Route::Entry(id)),
        _ => None,
    }
}

fn option(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find_map(|(name, value)| (name == key).then(|| value.into_owned()))
}

fn archive(dir: &Path, entry: &Value) -> Result<Archive> {
    let digest = entry["digest"]
        .as_str()
        .filter(|d| self::digest(d))
        .ok_or_else(|| ReadError::Invalid("web_knowledge_catalog_invalid".into()))?;
    let file = dir.join("catalogs").join(digest).join("catalog.json");
    Archive::open(
        file.to_str()
            .ok_or_else(|| ReadError::Invalid("math_path_invalid".into()))?,
        entry["manifestDigest"].as_str(),
    )
    .map_err(ReadError::Invalid)
}

fn materialize(dir: &Path, entry: &Value) -> Result<Value> {
    let base = archive(dir, entry)?
        .materialize()
        .map_err(ReadError::Invalid)?;
    let canonical = theoremos_lean::configuration::canonical_json(&base) + "\n";
    if entry["digest"] != crate::identity::digest(&canonical) {
        return Err(ReadError::Invalid("math_knowledge_identity_changed".into()));
    }
    Ok(base)
}

pub(super) fn workspace_catalog(root: &Path, owner: &str) -> Result<Option<Value>> {
    let dir = root.join("owners").join(crate::identity::digest(owner));
    let catalogs = record(&dir.join("catalogs.json"))?.unwrap_or_else(|| json!([]));
    catalogs
        .as_array()
        .ok_or_else(|| ReadError::Invalid("web_knowledge_catalog_invalid".into()))?
        .last()
        .map(|latest| materialize(&dir, latest))
        .transpose()
}

pub(super) fn workspace_record(root: &Path, owner: &str, id: &str) -> Result<Value> {
    const MISSING: ReadError = ReadError::Http(404, "研究记录不存在或不属于当前会话。");
    if owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    if !digest(id) {
        return Err(MISSING);
    }
    let base = workspace_catalog(root, owner)?.ok_or(MISSING)?;
    let find = |field| {
        base[field]
            .as_array()?
            .iter()
            .find(|entry| entry["id"] == id)
    };
    if let Some(entry) = find("entries") {
        return Ok(json!({
            "id":entry["id"],"name":entry["name"],"type":entry["type"],
            "description":entry["description"],"declaration":entry["declaration"],
            "premises":entry["premises"],"environmentDigest":entry["environmentDigest"],
        }));
    }
    if let Some(finding) = find("routeFindings") {
        let scope = &finding["scope"];
        return Ok(json!({
            "id":finding["id"],"name":finding["summary"],"type":scope["source"]["statement"],
            "description":finding["finding"],"declaration":finding["notes"],
            "premises":scope["source"]["premises"],"environmentDigest":scope["environmentDigest"],
        }));
    }
    Err(MISSING)
}

pub(super) fn proof_catalog(
    dir: &Path,
    selected: Option<&Value>,
    from: Option<&str>,
) -> Result<(Option<Value>, Option<Value>)> {
    let records = record(&dir.join("catalogs.json"))?.unwrap_or_else(|| json!([]));
    let records = records
        .as_array()
        .ok_or_else(|| ReadError::Invalid("web_knowledge_catalog_invalid".into()))?;
    let selected = if let Some(selected) = selected {
        Some(selected.clone())
    } else if let Some(id) = from {
        record(&dir.join("runs").join(id).join("run.json"))?
            .and_then(|item| item["run"].get("knowledgeDigest").cloned())
    } else {
        records
            .iter()
            .rev()
            .find(|item| {
                item["entries"].as_u64().unwrap_or(0) > 0
                    || item["routeFindings"].as_u64().unwrap_or(0) > 0
            })
            .and_then(|item| item.get("digest").cloned())
    };
    let Some(selected_digest) = selected.as_ref().and_then(Value::as_str) else {
        return Ok((selected, None));
    };
    let entry = records
        .iter()
        .find(|item| item["digest"] == selected_digest)
        .ok_or(ReadError::Http(404, "所选知识目录不存在或不属于当前会话。"))?;
    let base = materialize(dir, entry)?;
    Ok((selected, Some(base)))
}

fn invalid_knowledge(error: String) -> ReadError {
    let invalid = error.strip_prefix("math_knowledge_").is_some_and(|code| {
        matches!(code, "invalid_query" | "invalid_dependency_options")
            || ["source_", "metadata_", "consumers_", "finding_"]
                .iter()
                .any(|prefix| {
                    code.strip_prefix(prefix).is_some_and(|kind| {
                        matches!(
                            kind,
                            "options_invalid" | "position_invalid" | "budget_too_small"
                        )
                    })
                })
    });
    if invalid {
        ReadError::Http(400, "知识查询或分页参数无效。")
    } else {
        ReadError::Invalid(error)
    }
}

fn search(root: &Path, url: &Url, pinned: Option<&Value>) -> Result<Value> {
    let mut options = json!({});
    if let Some(raw) = option(url, "limit") {
        options["limit"] = number(&raw)
            .filter(|n| (1..=32).contains(n))
            .ok_or(ReadError::Http(400, "知识查询数量须为 1 至 32。"))?
            .into();
    }
    if pinned.is_none() && option(url, "catalogDigest").is_some_and(|id| !id.is_empty()) {
        return Err(CATALOG_MISSING);
    }
    for key in ["problemId", "environmentDigest", "problemReceiptDigest"] {
        if let Some(raw) = option(url, key) {
            options[key] = raw.into();
        }
    }
    let opened = pinned.map(|entry| archive(root, entry)).transpose()?;
    let empty = json!({"entries":[],"contexts":{},"evidence":"recorded-not-replayed"});
    let base = opened.as_ref().map_or(&empty, |c| &c.base);
    let query = option(url, "q").unwrap_or_default();
    let goal = option(url, "goal").unwrap_or_default();
    let findings =
        search_archived_findings(base, &query, &goal, &options).map_err(invalid_knowledge)?;
    let results = search_archived(base, &[(query, goal)], &options).map_err(invalid_knowledge)?;
    let results: Value = serde_json::from_str(&results[0])?;
    Ok(json!({"catalogDigest":pinned.map(|v| &v["digest"]), "results":results,"findings":findings}))
}

fn detail(root: &Path, url: &Url, pinned: Option<&Value>, id: &str) -> Result<Value> {
    let view = option(url, "view");
    if view.as_deref().is_some_and(|v| {
        !v.is_empty()
            && !matches!(
                v,
                "metadata" | "source" | "dependencies" | "consumers" | "finding"
            )
    }) {
        return Err(ReadError::Http(400, "知识读取视图无效。"));
    }
    let mut options = json!({"metadata":true});
    for key in [
        "startOffset",
        "startLine",
        "lines",
        "maxBytes",
        "offset",
        "limit",
        "depth",
        "maxNodes",
        "maxReferences",
    ] {
        if let Some(raw) = option(url, key) {
            options[key] = number(&raw)
                .ok_or(ReadError::Http(400, "知识分页参数无效。"))?
                .into();
        }
    }
    if let Some(field) = option(url, "field") {
        if !field.is_empty()
            && !matches!(
                field.as_str(),
                "name"
                    | "file"
                    | "type"
                    | "premises"
                    | "environmentDigest"
                    | "description"
                    | "dependencies"
                    | "provenance"
                    | "relatedVersions"
                    | "files"
                    | "elaboration"
            )
        {
            return Err(ReadError::Http(400, "知识字段无效。"));
        }
        options["field"] = field.into();
    }
    if let Some(file) = option(url, "file").or_else(|| option(url, "sourceFile")) {
        options["file"] = file.into();
    }
    if let Some(name) = option(url, "name") {
        options["name"] = name.into();
    }
    let stored = pinned.ok_or(CATALOG_MISSING)?;
    let archive = archive(root, stored)?;
    let read = |command| pages::read(&archive, command, id, &options).map_err(invalid_knowledge);
    let is_finding = archive.base["routeFindings"]
        .as_array()
        .is_some_and(|findings| findings.iter().any(|v| v["id"] == id));
    let entry = if is_finding {
        if view
            .as_deref()
            .is_some_and(|v| !v.is_empty() && v != "finding")
        {
            return Err(ReadError::Http(400, "研究记录仅支持 finding 分页。"));
        }
        json!({"kind":"finding","finding":read("finding")?})
    } else {
        archive
            .entry(id)
            .map_err(|_| ReadError::Http(404, "知识条目不存在。"))?;
        match view.as_deref() {
            None => json!({"kind":"theorem","metadata":read("get")?, "source":read("source")?,
                "dependencies":read("dependencies")?, "consumers":read("consumers")?}),
            Some("metadata") => json!({"kind":"theorem","metadata":read("get")?}),
            Some(view @ ("source" | "dependencies" | "consumers")) => {
                json!({"kind":"theorem", view:read(view)?})
            }
            _ => return Err(ReadError::Http(400, "知识读取方式无效。")),
        }
    };
    Ok(json!({"catalogDigest":stored["digest"],"entry":entry}))
}

fn read(root: &Path, url: &Url) -> Result<Value> {
    let catalogs = match record(&root.join("catalogs.json"))? {
        None => Vec::new(),
        Some(Value::Array(records)) => records,
        Some(_) => return Err(ReadError::Invalid("web_knowledge_catalog_invalid".into())),
    };
    let latest = catalogs.last();
    let chosen = option(url, "catalogDigest").map_or(latest, |digest| {
        catalogs
            .iter()
            .find(|entry| self::digest(&digest) && entry["digest"] == digest)
    });
    match route(url.path()).expect("known knowledge route") {
        Route::Catalogs => {
            let latest = latest.map(|v| v["digest"].clone());
            let catalogs = catalogs
                .into_iter()
                .map(|mut entry| {
                    if let Some(fields) = entry.as_object_mut() {
                        fields.shift_remove("manifestDigest");
                    }
                    entry
                })
                .collect::<Vec<_>>();
            Ok(json!({"catalogs":catalogs,"latestDigest":latest}))
        }
        Route::Search => search(root, url, chosen),
        Route::Entry(id) => detail(root, url, chosen, id),
    }
}

pub fn response(
    data: &Path,
    access: Access,
    url: &Url,
    accept: &str,
) -> std::result::Result<Resp, ErrBox> {
    let root = data.join("owners").join(&access.owner);
    let mut response = api_json(read(&root, url), accept)?;
    response
        .headers_mut()
        .insert("x-theoremos-owner", access.owner.parse()?);
    if let Some(cookie) = access.cookie {
        response.headers_mut().insert("set-cookie", cookie.parse()?);
    }
    Ok(response)
}
