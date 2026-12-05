//! Freeze published research assets once, before dispatching a proof or a Lean check.
use crate::{
    App, ErrBox, ReadError, Resp, api_json,
    community_account::writable,
    field,
    identity::{RequestScope, digest},
    installed_library, read_json, research_assets,
};
use hyper::{Request, body::Incoming};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::author::{LibraryPack, validate_pack};

const INVALID: ReadError = ReadError::Http(400, "研究请求格式无效。");
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");

pub(super) fn selects_experts(selection: &Value) -> bool {
    !selection["agent"].is_null()
        || selection["skills"]
            .as_array()
            .is_some_and(|skills| !skills.is_empty())
}

fn bundled(
    source: &str,
    task: &str,
    environment: &str,
    selected: &Value,
) -> Result<Option<Value>, ReadError> {
    if environment != "mathlib" {
        return Ok(None);
    }
    let catalog = installed_library::open().map_err(ReadError::Invalid)?;
    let expected = &catalog.manifest().environment_digest;
    let retained: std::collections::HashMap<_, _> = selected["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|module| Some((module["file"].as_str()?, module["source"].as_str()?)))
        .filter(|(file, _)| {
            !catalog
                .manifest()
                .modules
                .iter()
                .any(|module| module.file == *file)
        })
        .collect();
    let lock = catalog
        .select(json!({
            "source":source,"task":task,"environmentDigest":expected,"retainedSources":retained,
        }))
        .map_err(|error| {
            if error.starts_with("math_library_catalog_module_missing:") {
                ReadError::Http(400, "Lean 源码引用了未安装的数学库模块。")
            } else if error.starts_with("math_library_catalog_declaration_conflict:") {
                ReadError::Http(409, "选定的数学库包含冲突的公开声明。")
            } else {
                ReadError::Invalid(error)
            }
        })?;
    catalog.materialize(&lock).map_err(ReadError::Invalid)
}

fn combine(first: Value, second: &Value) -> Result<Value, ReadError> {
    let mut merged = json!({"schema":first["schema"],"modules":[]});
    for (key, identity, message) in [
        ("modules", "source", "数学库模块内容冲突。"),
        ("requires", "digest", "数学库模块依赖摘要冲突。"),
    ] {
        let mut rows: Vec<Value> = Vec::new();
        for pack in [&first, second] {
            for row in pack[key].as_array().into_iter().flatten() {
                if let Some(previous) = rows.iter().find(|previous| previous["file"] == row["file"])
                {
                    if previous[identity] != row[identity] {
                        return Err(ReadError::Http(409, message));
                    }
                } else {
                    rows.push(row.clone());
                }
            }
        }
        if !rows.is_empty() {
            merged[key] = json!(rows);
        }
    }
    let pack: LibraryPack = serde_json::from_value(merged.clone())?;
    validate_pack(&pack).map_err(|_| ReadError::Http(409, "合并后的数学库源码不符合限制。"))?;
    Ok(merged)
}

pub(super) fn for_source(
    data: &Path,
    owner: &str,
    selection: &Value,
    environment: &str,
    native_team: bool,
    source: &str,
    task: &str,
) -> Result<Value, ReadError> {
    let configuration = research_assets::freeze(data, owner, selection, environment, native_team)?;
    with_source(configuration, environment, source, task)
}

pub(super) fn with_source(
    mut configuration: Value,
    environment: &str,
    source: &str,
    task: &str,
) -> Result<Value, ReadError> {
    if let Some(pack) = bundled(source, task, environment, &configuration["libraryPack"])? {
        configuration["libraryPack"] = match configuration.get("libraryPack") {
            Some(selected) => combine(pack, selected)?,
            None => pack,
        };
    }
    configuration
        .as_object_mut()
        .unwrap()
        .shift_remove("digest");
    configuration["digest"] = digest(&canonical_json(&configuration)).into();
    Ok(configuration)
}

pub(super) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let service = app.clone();
    let cookie = cookies.clone();
    let admission = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &cookie,
            &csrf,
            service.secure,
            RequestScope::ResearchWrite,
        )
    })
    .await?;
    let (mut reply, session) = match admission {
        Ok(admission) => admission,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = match read_json(&mut req).await {
        Ok(input) => input,
        Err(error) => return api_json(Err(error), accept),
    };
    let service = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.admission_current(
            &service.data,
            &cookies,
            &session,
            chrono::Utc::now().timestamp_millis(),
        )? {
            return Err(EXPIRED);
        }
        if !writable(&service.data)? {
            return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
        }
        let owner = sessions.proof_owner(&session).ok_or(EXPIRED)?;
        drop(sessions);
        let fields = input.as_object().ok_or(INVALID)?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "environment" | "selection" | "nativeTeam"))
            || fields
                .get("nativeTeam")
                .is_some_and(|team| !team.is_boolean())
        {
            return Err(INVALID);
        }
        let environment = input["environment"]
            .as_str()
            .filter(|value| matches!(*value, "standard" | "mathlib"))
            .ok_or(INVALID)?;
        research_assets::freeze(
            &service.data,
            &owner,
            &input["selection"],
            environment,
            input["nativeTeam"] == true,
        )
    })
    .await?;
    match result {
        Ok(item) => reply.body = json!({"item":item}),
        Err(ReadError::Http(code, message)) => {
            reply.status = code as u16;
            reply.body = json!({"error":message});
        }
        Err(error) => return api_json(Err(error), accept),
    }
    app.finish_reply(reply, accept).await
}
