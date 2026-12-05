//! Freeze and revoke public links for the owner of a completed proof.
mod snapshot;

use crate::{
    App, ErrBox, ReadError, Resp, api_json, field, formalization_reads,
    identity::{RequestScope, digest, record},
    proof_explanations, record_file, run_observations, run_reads, run_share_lock, session_http,
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use hyper::{Request, body::Incoming};
use rand::{RngCore, rngs::OsRng};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use url::Url;

pub fn route<'a>(method: &str, path: &'a str) -> Option<&'a str> {
    let (id, op) = run_reads::route(path)?;
    (op == "share" && matches!(method, "POST" | "DELETE")).then_some(id)
}

fn link(public: &Url, saved: &Value) -> Value {
    let mut url = public.clone();
    url.set_path("/share.html");
    url.set_fragment(saved["token"].as_str());
    json!({"share":{"token":saved["token"],"createdAt":saved["createdAt"],"url":url.as_str()}})
}

pub(super) fn project_snapshot(run: &Value) -> Result<Value, ReadError> {
    if !proof_explanations::accepted(run) || proof_explanations::proof(run).is_err() {
        return Ok(Value::Null);
    }
    let created = session_http::millis(chrono::Utc::now().timestamp_millis());
    snapshot::snapshot(run, None, None, &created)
}

fn index_file(root: &Path, token: &str) -> PathBuf {
    root.join("shares").join(format!("{}.json", digest(token)))
}

fn remove(path: &Path) -> Result<(), ReadError> {
    match fs::remove_file(path) {
        Ok(()) => File::open(path.parent().unwrap())?.sync_all()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub(super) fn retire_index(root: &Path, dir: &Path) -> Result<(), ReadError> {
    if let Some(saved) = record(&dir.join("share.json"))?
        && let Some(token) = saved["token"].as_str()
    {
        remove(&index_file(root, token))?;
    }
    Ok(())
}

fn change(
    root: &Path,
    owner: &str,
    id: &str,
    public: &Url,
    create: bool,
) -> Result<(u16, Value), ReadError> {
    let _lock = run_share_lock::lock(root)?;
    let stored = proof_explanations::owned_run(root, owner, id)?;
    let dir = root.join("owners").join(owner).join("runs").join(id);
    let filename = dir.join("share.json");
    let existing = record(&filename)?;
    if !create {
        if let Some(existing) = &existing {
            remove(&filename)?;
            if let Some(token) = existing["token"].as_str() {
                remove(&index_file(root, token))?;
            }
        }
        return Ok((200, json!({"share":null})));
    }
    let index = json!({"ownerDigest":owner,"runId":id});
    if let Some(existing) = &existing {
        let token = existing["token"]
            .as_str()
            .ok_or_else(|| ReadError::Invalid("invalid saved share token".into()))?;
        let path = index_file(root, token);
        match record(&path)? {
            Some(saved) if saved != index => {
                return Err(ReadError::Invalid("share index identity changed".into()));
            }
            None => record_file::write_record(&path, &index)?,
            _ => {}
        }
        return Ok((200, link(public, existing)));
    }
    let mut run = stored["run"].clone();
    if !proof_explanations::accepted(&run) || proof_explanations::proof(&run).is_err() {
        return Err(ReadError::Http(409, "只有通过独立验收的运行可以分享。"));
    }
    if let Some(sequence) = stored["observationSequence"].as_u64()
        && let Some(frame) = record(&dir.join("observations").join(format!("{sequence}.json")))?
    {
        run["observation"] = run_observations::hydrate(&dir, vec![frame])?.remove(0);
    }
    let review = run["formalization"]["id"]
        .as_str()
        .map(|id| formalization_reads::owned_record(root, owner, id, None, true))
        .transpose()?
        .flatten()
        .and_then(|item| item.get("report").cloned());
    let created = session_http::millis(chrono::Utc::now().timestamp_millis());
    let snapshot = snapshot::snapshot(&run, Some(&dir), review.as_ref(), &created)?;
    let mut bytes = [0; 24];
    OsRng.try_fill_bytes(&mut bytes).map_err(io::Error::other)?;
    let token = BASE64_URL_SAFE_NO_PAD.encode(bytes);
    let saved = json!({"token":token,"createdAt":created,"snapshot":snapshot});
    record_file::write_record(&filename, &saved)?;
    record_file::write_record(&index_file(root, &token), &index)?;
    Ok((201, link(public, &saved)))
}

pub async fn write(
    app: &Arc<App>,
    req: Request<Incoming>,
    id: String,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let create = req.method() == "POST";
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let svc = Arc::clone(app);
    let reply = tokio::task::spawn_blocking(move || {
        let (mut reply, sample) = {
            let mut sessions = svc.sessions.lock().unwrap();
            let (reply, _) = sessions.begin_request(
                &svc.data,
                &cookies,
                &csrf,
                svc.secure,
                RequestScope::ControlJob,
            )?;
            (
                reply,
                id == run_reads::SAMPLE && sessions.sample().is_some(),
            )
        };
        if reply.status != 200 {
            return Ok(reply);
        }
        let result = if sample {
            Err(ReadError::Http(
                403,
                "示例运行只读。新建研究后可以提交指导、编辑计划和归档。",
            ))
        } else {
            change(
                &svc.data,
                reply.owner.as_deref().unwrap(),
                &id,
                &svc.public,
                create,
            )
        };
        match result {
            Ok((status, body)) => {
                reply.status = status;
                reply.body = body;
            }
            Err(ReadError::Http(status, error)) => {
                reply.status = status as u16;
                reply.body = json!({"error":error});
            }
            Err(error) => return Err(error),
        }
        Ok(reply)
    })
    .await?;
    match reply {
        Ok(reply) => app.finish_reply(reply, accept).await,
        Err(error) => api_json(Err(error), accept),
    }
}
