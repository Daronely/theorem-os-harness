//! Authorize job control and normalize proof submissions at the public listener.
use super::{App, ErrBox, ReadError, Resp, api_json, field, full, read_json};
use http_body_util::BodyExt;
use hyper::{Request, body::Incoming};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use theoremos_lean::configuration::canonical_json;
use tokio::net::UnixStream;

pub enum Operation<'a> {
    Create,
    Cancel(&'a str),
    Archive(&'a str),
    ApprovePlan(&'a str),
}

impl<'a> Operation<'a> {
    fn run_id(&self) -> Option<&'a str> {
        match self {
            Self::Create => None,
            Self::Cancel(id) | Self::Archive(id) | Self::ApprovePlan(id) => Some(id),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PlanApproval {
    pub(super) id: String,
    pub(super) plan_version: String,
}

const COMMAND_CONFLICT: &str = "命令 ID 已用于另一份内容，请使用新的 ID。";

impl PlanApproval {
    pub(super) fn parse(body: Value) -> Option<Self> {
        let approval: Self = serde_json::from_value(body).ok()?;
        let valid = (1..=64).contains(&approval.id.len())
            && approval
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            && (1..=128).contains(&approval.plan_version.encode_utf16().count());
        valid.then_some(approval)
    }
}

fn check_plan_support(run: &Value, reply: &mut super::identity::Reply) {
    let native_team = run["nativeTeamCapacity"]
        .as_u64()
        .is_some_and(|size| size > 0);
    if !native_team && run["planApproval"] == true {
        reply.status = 409;
        reply.body = json!({
            "code":"math_legacy_collaboration_retired",
            "error":"旧协作任务请使用对应的历史版本继续。新建多人研究使用 Codex 原生团队。"
        });
    } else if !native_team || run["planApproval"] != true {
        reply.status = 409;
        reply.body = json!({"error":"此研究安排不支持计划审批。"});
    }
}

fn replay_approval(
    root: &Path,
    owner: &str,
    run_id: &str,
    approval: &PlanApproval,
) -> Result<Option<(u16, Value)>, ReadError> {
    use super::identity::{digest, record};

    let run_directory = root.join("owners").join(owner).join("runs").join(run_id);
    let Some(saved) = record(&command_path(&run_directory, &approval.id))? else {
        return Ok(None);
    };
    let stored = super::proof_explanations::owned_run(root, owner, run_id)?;
    let expected = digest(&canonical_json(
        &json!({"type":"plan-approval","approval":approval}),
    ));
    if saved["commandDigest"] != expected {
        return Ok(Some((409, json!({"error":COMMAND_CONFLICT}))));
    }
    let run = hydrate_run(&run_directory, &stored)?;
    let receipt = super::run_reads::receipt(&run, saved, &approval.id);
    Ok(Some((200, json!({"receipt":receipt}))))
}

pub(super) fn command_path(run_directory: &Path, id: &str) -> std::path::PathBuf {
    run_directory
        .join("commands")
        .join(format!("{}.json", super::identity::digest(id)))
}

pub(super) async fn submit_approval(
    app: Arc<App>,
    cookies: String,
    session: String,
    owner: String,
    run_id: String,
    approval: PlanApproval,
    authorize: impl FnOnce(&App) -> Result<(), ReadError> + Send + 'static,
) -> Result<(u16, Value), ReadError> {
    let _pending = app.proof_commands.reserve(&run_id, &approval.id).await;
    let directory = app
        .data
        .join("owners")
        .join(&owner)
        .join("runs")
        .join(&run_id);
    let path = command_path(&directory, &approval.id);
    let command = json!({"type":"plan-approval","approval":approval});
    let digest = super::identity::digest(&canonical_json(&command));
    let service = app.clone();
    let owner_key = owner.clone();
    let id = run_id.clone();
    let saved_path = path.clone();
    let initial = json!({
        "id":approval.id, "status":"unknown",
        "reason":"命令回执暂不可用。", "commandDigest":digest
    });
    let replay = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.admission_current(
            &service.data,
            &cookies,
            &session,
            chrono::Utc::now().timestamp_millis(),
        )? {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        authorize(&service)?;
        drop(sessions);
        let _lock = super::run_share_lock::lock(&service.data)?;
        if let Some(replay) = replay_approval(&service.data, &owner_key, &id, &approval)? {
            return Ok(Some(replay));
        }
        let stored = super::proof_explanations::owned_run(&service.data, &owner_key, &id)?;
        if stored["run"]["status"] != "running" {
            return Err(ReadError::Http(409, "仅可干预正在执行且已建立计划的运行。"));
        }
        // Keep the request identity if the host stops after the worker receives it.
        super::record_file::write_record(&saved_path, &initial)?;
        Ok(None)
    })
    .await
    .map_err(std::io::Error::other)??;
    if let Some(replay) = replay {
        return Ok(replay);
    }
    let mut receipt = app.proof_commands.approve(&run_id, &command).await;
    receipt["commandDigest"] = digest.into();
    tokio::task::spawn_blocking(move || {
        let _lock = super::run_share_lock::lock(&app.data)?;
        let stored = super::proof_explanations::owned_run(&app.data, &owner, &run_id)?;
        super::record_file::write_record(&path, &receipt)?;
        let run = hydrate_run(&directory, &stored)?;
        let receipt =
            super::run_reads::receipt(&run, receipt, command["approval"]["id"].as_str().unwrap());
        Ok((200, json!({"receipt":receipt})))
    })
    .await
    .map_err(std::io::Error::other)?
}

fn terminal(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    )
}

pub(super) fn hydrate_run(dir: &Path, stored: &Value) -> Result<Value, ReadError> {
    let mut run = stored["run"].clone();
    if let Some(sequence) = stored["observationSequence"].as_u64()
        && let Some(frame) =
            super::identity::record(&dir.join("observations").join(format!("{sequence}.json")))?
    {
        run["observation"] = super::run_observations::hydrate(dir, vec![frame])?.remove(0);
    }
    Ok(run)
}

fn cancel_settled(app: &App, owner: &str, id: &str) -> Result<Option<Value>, ReadError> {
    let stored = super::proof_explanations::owned_run(&app.data, owner, id)?;
    let run = &stored["run"];
    if terminal(run) || run["result"]["status"] == "evaluated_passed" {
        let dir = app.data.join("owners").join(owner).join("runs").join(id);
        return Ok(Some(json!({"run":hydrate_run(&dir, &stored)?})));
    }
    Ok(None)
}

fn archive_run(
    app: &App,
    owner: &str,
    id: &str,
    terminal_only: bool,
) -> Result<Option<Value>, ReadError> {
    use super::run_archive;

    let dir = app.data.join("owners").join(owner).join("runs").join(id);
    let summary = {
        let _lock = super::run_share_lock::lock(&app.data)?;
        let mut stored = super::proof_explanations::owned_run(&app.data, owner, id)?;
        if terminal_only && !terminal(&stored["run"]) {
            return Ok(None);
        }
        let run = hydrate_run(&dir, &stored)?;
        let summary = run_archive::store(&run, &dir, run["knowledgeCatalogDigest"].as_str())?;
        run_archive::merge_summaries(&mut stored["run"], std::slice::from_ref(&summary));
        super::record_file::write_record(&dir.join("run.json"), &stored)?;
        (stored["owner"].as_str().unwrap().to_owned(), summary)
    };
    let (owner, summary) = summary;
    app.sessions
        .lock()
        .unwrap()
        .archive_run(owner, id, &summary);
    Ok(Some(json!({"archive":summary})))
}

pub fn route(path: &str) -> Option<Operation<'_>> {
    if path == "/api/runs" {
        return Some(Operation::Create);
    }
    let (id, operation) = path.strip_prefix("/api/runs/")?.split_once('/')?;
    if id.len() != 36 || !id.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'|b'-')) {
        return None;
    }
    match operation {
        "cancel" => Some(Operation::Cancel(id)),
        "archive" => Some(Operation::Archive(id)),
        "plan-approval" => Some(Operation::ApprovePlan(id)),
        _ => None,
    }
}
pub(super) async fn dispatch(
    socket: &Path,
    path: &str,
    body: Value,
) -> Result<(u16, Value), ErrBox> {
    let stream = UnixStream::connect(socket).await?;
    let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::post(path)
        .header("host", "localhost")
        .header("content-type", "application/json")
        .body(full(serde_json::to_vec(&body)?))?;
    let reply = tx.send_request(req).await?;
    Ok((
        reply.status().as_u16(),
        serde_json::from_slice(&reply.collect().await?.to_bytes())?,
    ))
}
pub async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    operation: Operation<'_>,
    socket: Option<&Path>,
) -> Result<Resp, ErrBox> {
    let accept = field(req.headers(), "accept-encoding").to_owned();
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let mut keys = req.headers().get_all("idempotency-key").iter();
    let key = keys.next().map(|value| {
        if keys.next().is_some() {
            String::new()
        } else {
            value.to_str().unwrap_or_default().to_owned()
        }
    });
    let service = app.clone();
    let gate_cookies = cookies.clone();
    let creating = matches!(operation, Operation::Create);
    let run_id = operation.run_id().map(str::to_owned);
    let approving = matches!(operation, Operation::ApprovePlan(_));
    let gate = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (mut reply, session) = sessions.begin_request(
            &service.data,
            &gate_cookies,
            &csrf,
            service.secure,
            if creating {
                super::identity::RequestScope::CreateJob
            } else {
                super::identity::RequestScope::ControlJob
            },
        )?;
        let sample =
            run_id.as_deref() == Some(super::run_reads::SAMPLE) && sessions.sample().is_some();
        drop(sessions);
        if reply.status == 200 && sample {
            reply.status = 403;
            reply.body = json!({"error":"示例运行只读。新建研究后可以提交指导、编辑计划和归档。"});
        } else if reply.status == 200 && approving {
            match super::proof_explanations::owned_run(
                &service.data,
                reply.owner.as_deref().unwrap(),
                run_id.as_deref().unwrap(),
            ) {
                Ok(stored) => check_plan_support(&stored["run"], &mut reply),
                Err(ReadError::Http(code, message)) => {
                    reply.status = code as u16;
                    reply.body = json!({"error":message});
                }
                Err(error) => return Err(error),
            }
        }
        Ok((reply, session))
    })
    .await?;
    let (mut reply, session) = match gate {
        Ok(g) => g,
        Err(e) => return api_json(Err(e), &accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, &accept).await;
    }
    let _submission;
    let (route, request) = match operation {
        Operation::Cancel(id) | Operation::Archive(id) => {
            let service = app.clone();
            let owner = reply.owner.clone().unwrap();
            let run_id = id.to_owned();
            let archiving = matches!(operation, Operation::Archive(_));
            let result = tokio::task::spawn_blocking(move || {
                if !service.sessions.lock().unwrap().admission_current(
                    &service.data,
                    &cookies,
                    &session,
                    chrono::Utc::now().timestamp_millis(),
                )? {
                    return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                }
                let response = if archiving {
                    archive_run(&service, &owner, &run_id, true)
                } else {
                    cancel_settled(&service, &owner, &run_id)
                }?;
                let native = if response.is_none() {
                    super::proof_explanations::owned_run(&service.data, &owner, &run_id)?["nativeDispatch"] == true
                } else {
                    false
                };
                let response = if native && !archiving {
                    Some(json!({"run":super::proof_scheduler::Scheduler::cancel(&service, &owner, &run_id)?}))
                } else {
                    response
                };
                Ok((response, session, native))
            })
            .await?;
            match result {
                Ok((None, _, true)) => {
                    let owner = reply.owner.clone().unwrap();
                    let capture = if let Some(key) = app.proof_scheduler.key(&owner, id) {
                        super::proof_execution::capture(
                            app.clone(),
                            owner.clone(),
                            id.into(),
                            app.proof_helper.clone(),
                            key,
                        )
                        .await
                    } else {
                        Ok(())
                    };
                    let service = app.clone();
                    let id = id.to_owned();
                    let result = match capture {
                        Ok(()) => {
                            tokio::task::spawn_blocking(move || {
                                archive_run(&service, &owner, &id, false)
                            })
                            .await?
                        }
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(Some(body)) => reply.body = body,
                        Ok(None) => unreachable!("native archive always returns a summary"),
                        Err(ReadError::Http(code, message)) => {
                            reply.status = code as u16;
                            reply.body = json!({"error":message});
                        }
                        Err(error) => return api_json(Err(error), &accept),
                    }
                    return app.finish_reply(reply, &accept).await;
                }
                Ok((None, session, false)) => (
                    if archiving {
                        "/capture-archive"
                    } else {
                        "/cancel"
                    },
                    json!({"session":session,"id":id}),
                ),
                Ok((Some(body), _, _)) => {
                    reply.body = body;
                    return app.finish_reply(reply, &accept).await;
                }
                Err(ReadError::Http(code, message)) => {
                    reply.status = code as u16;
                    reply.body = json!({"error":message});
                    return app.finish_reply(reply, &accept).await;
                }
                Err(error) => return api_json(Err(error), &accept),
            }
        }
        Operation::Create | Operation::ApprovePlan(_) => {
            let body = match read_json(&mut req).await {
                Ok(v) => v,
                Err(ReadError::Http(code, msg)) => {
                    reply.status = code as u16;
                    reply.body = json!({"error":msg});
                    return app.finish_reply(reply, &accept).await;
                }
                Err(e) => return api_json(Err(e), &accept),
            };
            if let Operation::ApprovePlan(id) = operation {
                let Some(approval) = PlanApproval::parse(body) else {
                    reply.status = 400;
                    reply.body = json!({"error":"请重新读取当前计划后再批准。"});
                    return app.finish_reply(reply, &accept).await;
                };
                // Once accepted, save the outcome even if the requesting tab closes.
                let result = tokio::spawn(submit_approval(
                    app.clone(),
                    cookies,
                    session,
                    reply.owner.clone().unwrap(),
                    id.to_owned(),
                    approval,
                    |_| Ok(()),
                ))
                .await?;
                match result {
                    Ok((status, body)) => {
                        reply.status = status;
                        reply.body = body;
                    }
                    Err(ReadError::Http(code, message)) => {
                        reply.status = code as u16;
                        reply.body = json!({"error":message});
                    }
                    Err(error) => return api_json(Err(error), &accept),
                }
                return app.finish_reply(reply, &accept).await;
            } else {
                // Serialize creation across the identity lookup and queue admission.
                _submission = app.proof_submissions.lock().await;
                let service = app.clone();
                let owner = reply.owner.clone().unwrap();
                let gate_cookies = cookies.clone();
                let gate_session = session.clone();
                let prepared = tokio::task::spawn_blocking(move || {
                    super::proof_input::parse(body, key.as_deref()).and_then(|mut parsed| {
                        let provider_id = parsed.input["providerId"].as_str().unwrap_or_default();
                        let mut resolved = {
                            let mut sessions = service.sessions.lock().unwrap();
                            if !sessions.admission_current(
                                &service.data,
                                &gate_cookies,
                                &gate_session,
                                chrono::Utc::now().timestamp_millis(),
                            )? {
                                return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                            }
                            sessions.proof_provider(&gate_session, provider_id, None)?
                        };
                        let provider = resolved["provider"].take();
                        let policy = super::proof_policy::creation(&mut parsed.input, &provider);
                        if let Some(replayed) = super::proof_replay::read(
                            &service,
                            &owner,
                            &gate_cookies,
                            &gate_session,
                            &parsed,
                            &provider,
                        )? {
                            return Ok(Err(replayed));
                        }
                        Ok(Ok((parsed, provider, policy)))
                    })
                })
                .await?;
                let (parsed, provider, policy) = match prepared {
                    Ok(Err(replayed)) => {
                        reply.body = replayed;
                        return app.finish_reply(reply, &accept).await;
                    }
                    Ok(Ok(prepared)) => prepared,
                    Err(ReadError::Http(code, message)) => {
                        reply.status = code as u16;
                        reply.body = json!({"error":message});
                        return app.finish_reply(reply, &accept).await;
                    }
                    Err(error) => return api_json(Err(error), &accept),
                };
                let service = app.clone();
                let owner = reply.owner.clone().unwrap();
                let readiness =
                    if super::proof_submit::supported(&provider) && policy.error.is_none() {
                        app.readiness.probe(&app.worker_image).await
                    } else {
                        Value::Null
                    };
                let native_session = session.clone();
                let handled = tokio::task::spawn_blocking(move || {
                    let result = super::proof_submit::native(super::proof_submit::Admission {
                        app: &service,
                        owner: &owner,
                        cookies: &cookies,
                        session: &native_session,
                        submission: &parsed,
                        provider: &provider,
                        policy: &policy,
                        readiness: &readiness,
                    });
                    (result, parsed, policy)
                })
                .await?;
                let (parsed, policy) = match handled {
                    (Ok(None), parsed, policy) => (parsed, policy),
                    (Ok(Some((status, body))), _, _) => {
                        reply.status = status;
                        reply.body = body;
                        return app.finish_reply(reply, &accept).await;
                    }
                    (Err(ReadError::Http(code, message)), _, _) => {
                        reply.status = code as u16;
                        reply.body = json!({"error":message});
                        return app.finish_reply(reply, &accept).await;
                    }
                    (Err(error), _, _) => return api_json(Err(error), &accept),
                };
                (
                    "/create",
                    json!({
                        "session":session,
                        "submission":{
                            "input": parsed.input,
                            "policy": policy,
                            "requestId": parsed.request_id,
                            "saveKey": parsed.save_key,
                            "legacyEnvironmentOmitted": parsed.legacy_environment_omitted,
                        },
                    }),
                )
            }
        }
    };
    let Some(socket) = socket else {
        reply.status = 409;
        reply.body = json!({"error":"当前运行或配置需要兼容工作台。"});
        return app.finish_reply(reply, &accept).await;
    };
    match tokio::time::timeout(
        Duration::from_secs(60),
        dispatch(&socket.with_file_name("jobs.sock"), route, request),
    )
    .await
    {
        Ok(Ok((200, body))) if route == "/capture-archive" && body["captured"] == true => {
            let service = app.clone();
            let owner = reply.owner.clone().unwrap();
            let id = operation.run_id().unwrap().to_owned();
            match tokio::task::spawn_blocking(move || archive_run(&service, &owner, &id, false))
                .await?
            {
                Ok(Some(body)) => reply.body = body,
                Err(ReadError::Http(code, message)) => {
                    reply.status = code as u16;
                    reply.body = json!({"error":message});
                }
                Ok(None) => unreachable!("archiving after capture does not require a terminal run"),
                Err(error) => return api_json(Err(error), &accept),
            }
        }
        Ok(Ok((status, body))) => {
            reply.status = status;
            reply.body = body;
        }
        _ => {
            reply.status = 503;
            reply.body = json!({"error":"服务暂时不可用。"});
        }
    }
    app.finish_reply(reply, &accept).await
}
