use crate::{
    App, ErrBox, ReadError, Resp, api_json,
    community_account::writable,
    field,
    identity::{Reply, RequestScope},
    installed_library, read_json, research_asset_material, research_asset_provenance,
    research_asset_usage,
    research_assets::{mutations, reads, withdraw},
    research_projects::researcher_id,
    research_publication::{self, Queue},
};
use hyper::{Request, body::Incoming, header};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use url::Url;

const SIGN_IN: ReadError = ReadError::Http(401, "请先登录。");

pub(super) enum Route {
    List,
    Installed(installed_library::Route),
    Detail(String),
    Release(String, String),
    Source(String, String),
    Uses(String, String),
    Check(String, String, String),
    Preview(String),
    Publish(String),
    Publication(String),
    FromRun,
    Create,
    Update(String),
    Fork(String),
    Withdraw(String, Option<String>),
}

impl Route {
    fn read(&self) -> bool {
        matches!(
            self,
            Self::List
                | Self::Installed(_)
                | Self::Detail(_)
                | Self::Release(..)
                | Self::Source(..)
                | Self::Uses(..)
                | Self::Check(..)
                | Self::Preview(_)
                | Self::Publication(_)
                | Self::FromRun
        )
    }
}

pub(super) fn route(method: &str, path: &str) -> Option<Route> {
    if method == "GET"
        && let Some(id) = path.strip_prefix("/api/research/publications/")
        && !id.is_empty()
        && !id.contains('/')
    {
        return Some(Route::Publication(id.into()));
    }
    let tail = path.strip_prefix("/api/research/library")?;
    if !tail.is_empty() && !tail.starts_with('/') {
        return None;
    }
    let parts: Vec<_> = tail.split('/').filter(|part| !part.is_empty()).collect();
    if let ["installed", tail @ ..] = parts.as_slice() {
        return (method == "GET").then(|| Route::Installed(installed_library::Route::new(tail)));
    }
    Some(match (method, parts.as_slice()) {
        ("GET", []) => Route::List,
        ("POST", []) => Route::Create,
        ("GET", ["from-run"]) => Route::FromRun,
        ("GET", [id]) => Route::Detail((*id).into()),
        ("PATCH", [id]) => Route::Update((*id).into()),
        ("GET", [id, "preview"]) => Route::Preview((*id).into()),
        ("POST", [id, "publish"]) => Route::Publish((*id).into()),
        ("POST", [id, "fork"]) => Route::Fork((*id).into()),
        ("POST", [id, "withdraw"]) => Route::Withdraw((*id).into(), None),
        ("GET", [id, "releases", version]) => Route::Release((*id).into(), (*version).into()),
        ("GET", [id, "releases", version, "source"]) => {
            Route::Source((*id).into(), (*version).into())
        }
        ("GET", [id, "releases", version, "uses"]) => Route::Uses((*id).into(), (*version).into()),
        ("GET", [id, "releases", version, "checks", check]) => {
            Route::Check((*id).into(), (*version).into(), (*check).into())
        }
        ("POST", [id, "releases", version, "withdraw"]) => {
            Route::Withdraw((*id).into(), Some((*version).into()))
        }
        _ => return None,
    })
}

fn response(
    queue: &Queue,
    data: &Path,
    owner: &str,
    url: &Url,
    route: Route,
) -> Result<(Value, Option<String>), ReadError> {
    let item = match route {
        Route::List => return Ok((reads::list(data, owner, url)?, None)),
        Route::Installed(route) => return Ok((installed_library::read(url, route)?, None)),
        Route::Detail(id) => reads::view(data, &reads::stored(data, &id)?, owner)?,
        Route::Preview(id) => research_publication::preview(data, owner, &id)?,
        Route::Publication(id) => queue.status(owner, &id)?,
        Route::FromRun => {
            if owner == "public" {
                return Err(SIGN_IN);
            }
            let query = |name| {
                url.query_pairs()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value)
            };
            let run = query("run");
            let task = query("task");
            let version = query("taskVersion");
            let commit = query("commit");
            if task
                .iter()
                .chain(&version)
                .any(|value| value.is_empty() || value.encode_utf16().count() > 200)
                || commit.as_deref().is_some_and(|commit| {
                    !matches!(commit.len(), 40 | 64)
                        || !commit
                            .bytes()
                            .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
                })
            {
                return Err(ReadError::Http(400, "研究资料格式无效。"));
            }
            research_asset_material::from_run(
                data,
                owner,
                run.as_deref().unwrap_or_default(),
                task.as_deref(),
                version.as_deref(),
                commit.as_deref(),
            )?
        }
        Route::Release(id, version) => {
            let release = reads::detail_release(data, &id, &version, owner)?;
            if url.query_pairs().any(|(key, _)| key == "download") {
                return Ok((release, Some(format!("theoremos-{id}-{version}.json"))));
            }
            release
        }
        Route::Source(id, version) => {
            let release = reads::detail_release(data, &id, &version, owner)?;
            research_asset_provenance::source(data, owner, &release)?
        }
        Route::Uses(id, version) => {
            let release = reads::detail_release(data, &id, &version, owner)?;
            return Ok((
                json!({"items":research_asset_usage::uses(data, owner, &release)?}),
                None,
            ));
        }
        Route::Check(id, version, check) => {
            let release = reads::detail_release(data, &id, &version, owner)?;
            if !check.bytes().all(|c| c.is_ascii_hexdigit())
                || check.len() != 64
                || !release["mathematics"]["receiptRefs"]
                    .as_array()
                    .is_some_and(|refs| refs.iter().any(|recorded| recorded == &check))
            {
                return Err(ReadError::Http(404, "检查回执不属于此版本。"));
            }
            crate::record_file::read_record(
                &data.join("research/checks").join(format!("{check}.json")),
            )?
            .ok_or(ReadError::Http(404, "检查回执不存在。"))?
        }
        _ => unreachable!("asset read route"),
    };
    Ok((json!({"item":item}), None))
}

fn mutate(
    queue: &Queue,
    data: &Path,
    owner: &str,
    route: Route,
    body: Value,
) -> Result<(u16, Value), ReadError> {
    let author = researcher_id(owner);
    Ok(match route {
        Route::Create => (201, mutations::create(data, owner, &author, body)?),
        Route::Update(id) => (200, mutations::update(data, owner, &id, body)?),
        Route::Fork(id) => (201, mutations::fork(data, owner, &author, &id, body)?),
        Route::Withdraw(id, version) => {
            let result = withdraw::withdraw(data, owner, &id, version.as_deref(), body)?;
            queue.cancel_withdrawn();
            (200, result)
        }
        Route::Publish(id) => (202, queue.publish(owner, &id, body)?),
        _ => unreachable!("asset write route"),
    })
}

pub(super) async fn handle(
    app: &Arc<App>,
    queue: &Arc<Queue>,
    mut req: Request<Incoming>,
    url: Url,
    route: Route,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let read = route.read();
    let scope = if read {
        RequestScope::ResearchRead
    } else {
        RequestScope::ResearchWrite
    };
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let state = app.clone();
    let cookie = cookies.clone();
    let admission = tokio::task::spawn_blocking(move || {
        let mut sessions = state.sessions.lock().unwrap();
        match sessions.begin_request(&state.data, &cookie, &csrf, state.secure, scope) {
            Ok((reply, session)) if reply.status == 200 => {
                let owner = sessions.proof_owner(&session).ok_or(SIGN_IN)?;
                Ok((reply, Some((session, owner))))
            }
            Ok((mut reply, _)) if read && reply.status == 401 => {
                reply.status = 200;
                Ok((reply, None))
            }
            Err(ReadError::Http(401, _)) if read => Ok((
                Reply {
                    status: 200,
                    body: Value::Null,
                    owner: None,
                    cookies: vec![],
                    worker_image: None,
                },
                None,
            )),
            Ok((reply, _)) => Ok((reply, None)),
            Err(error) => Err(error),
        }
    })
    .await?;
    let (mut reply, identity) = match admission {
        Ok(admission) => admission,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = if read {
        None
    } else {
        match read_json(&mut req).await {
            Ok(body) => Some(body),
            Err(error) => return api_json(Err(error), accept),
        }
    };
    let state = app.clone();
    let queue = queue.clone();
    let result = tokio::task::spawn_blocking(move || {
        let owner = identity.as_ref().map_or("public", |(_, owner)| owner);
        if let Some(body) = input {
            let (session, _) = identity.as_ref().ok_or(SIGN_IN)?;
            let mut sessions = state.sessions.lock().unwrap();
            if !sessions.admission_current(
                &state.data,
                &cookies,
                session,
                chrono::Utc::now().timestamp_millis(),
            )? {
                return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
            }
            if !writable(&state.data)? {
                return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
            }
            let (status, item) = mutate(&queue, &state.data, owner, route, body)?;
            return Ok((status, json!({"item":item}), None));
        }
        let (body, filename) = response(&queue, &state.data, owner, &url, route)?;
        Ok((200, body, filename))
    })
    .await?;
    let filename = match result {
        Ok((status, body, filename)) => {
            reply.status = status;
            reply.body = body;
            filename
        }
        Err(ReadError::Http(status, message)) => {
            reply.status = status as u16;
            reply.body = json!({"error":message});
            None
        }
        Err(error) => return api_json(Err(error), accept),
    };
    let mut response = app.finish_reply(reply, accept).await?;
    if let Some(filename) = filename {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            header::HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))?,
        );
    }
    Ok(response)
}
