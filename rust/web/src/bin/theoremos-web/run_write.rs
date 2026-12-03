//! Authorize job control at the public listener. The private dispatcher holds active worker
//! handles, frozen research assets and provider credentials.
use super::{App, ErrBox, ReadError, Resp, api_json, field, full, read_json};
use http_body_util::BodyExt;
use hyper::{Request, body::Incoming};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
use tokio::net::UnixStream;

pub fn cancellation(path: &str) -> Option<&str> {
    path.strip_prefix("/api/runs/")?
        .strip_suffix("/cancel")
        .filter(|id| id.len() == 36 && id.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'|b'-')))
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
    cancel: Option<String>,
    socket: &Path,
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
    let key = req
        .headers()
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let service = app.clone();
    let creating = cancel.is_none();
    let gate = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            if creating {
                super::identity::RequestScope::CreateJob
            } else {
                super::identity::RequestScope::ControlJob
            },
        )
    })
    .await?;
    let (mut reply, session) = match gate {
        Ok(g) => g,
        Err(e) => return api_json(Err(e), &accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, &accept).await;
    }
    let (route, request) = if let Some(id) = cancel {
        if id == crate::run_reads::SAMPLE && app.sessions.lock().unwrap().sample().is_some() {
            reply.status = 403;
            reply.body = json!({"error":"示例运行只读。新建研究后可以提交指导、编辑计划和归档。"});
            return app.finish_reply(reply, &accept).await;
        }
        ("/cancel", json!({"session":session,"id":id}))
    } else {
        let body = match read_json(&mut req).await {
            Ok(v) => v,
            Err(ReadError::Http(code, msg)) => {
                reply.status = code as u16;
                reply.body = json!({"error":msg});
                return app.finish_reply(reply, &accept).await;
            }
            Err(e) => return api_json(Err(e), &accept),
        };
        (
            "/create",
            json!({"session":session,"body":body,"requestId":key}),
        )
    };
    match tokio::time::timeout(
        Duration::from_secs(60),
        dispatch(&socket.with_file_name("jobs.sock"), route, request),
    )
    .await
    {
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
