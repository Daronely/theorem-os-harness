//! Delete a terminal run while fencing late writes from its worker and related queues.
use crate::{
    App, ErrBox, ReadError, Resp, api_json, field,
    identity::{RequestScope, digest},
    proof_explanations, record_file, run_reads, run_share_lock, run_shares,
};
use hyper::{Request, body::Incoming};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use theoremos_lean::configuration::canonical_json;

const ACTIVE: ReadError =
    ReadError::Http(409, "排队中或运行中的任务不能删除，请先取消或等待结束。");
const BUSY_PAPER: ReadError = ReadError::Http(409, "这次运行的论文初稿正在生成，请等待结束。");
const BUSY_EXPLANATION: ReadError =
    ReadError::Http(409, "这次运行的证明讲解正在生成，请先取消或等待结束。");

pub fn route(path: &str) -> Option<&str> {
    let (id, operation) = run_reads::route(path)?;
    operation.is_empty().then_some(id)
}

fn terminal(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    )
}

fn cleanup(root: &Path, retired: &Path) -> Result<(), ReadError> {
    run_shares::retire_index(root, retired)?;
    fs::remove_dir_all(retired)?;
    File::open(retired.parent().unwrap())?.sync_all()?;
    Ok(())
}

pub(super) fn recover(root: &Path) -> Result<(), ReadError> {
    let _lock = run_share_lock::lock(root)?;
    for owner in directories(&root.join("owners"))? {
        for retired in directories(&owner.join("retired-runs"))? {
            cleanup(root, &retired)?;
        }
    }
    Ok(())
}

fn directories(path: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error),
    };
    let mut dirs = vec![];
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            dirs.push(entry.path());
        }
    }
    Ok(dirs)
}

fn retire(dir: &Path, id: &str, stored: &Value) -> Result<PathBuf, ReadError> {
    let owner_dir = dir.parent().unwrap().parent().unwrap();
    if let Some(creation) = stored.get("creation") {
        let request = creation["requestId"]
            .as_str()
            .ok_or_else(|| ReadError::Invalid("missing run creation request identity".into()))?;
        let tombstone = owner_dir
            .join("deleted-requests")
            .join(format!("{}.json", digest(request)));
        match record_file::read_record(&tombstone)? {
            Some(previous) if &previous != creation => {
                return Err(ReadError::Invalid("run creation tombstone changed".into()));
            }
            Some(_) => (),
            None => {
                let bytes = canonical_json(creation) + "\n";
                record_file::ensure_directory(tombstone.parent().unwrap())?;
                let mut temp = tempfile::NamedTempFile::new_in(tombstone.parent().unwrap())?;
                std::io::Write::write_all(&mut temp, bytes.as_bytes())?;
                temp.as_file().sync_all()?;
                temp.persist_noclobber(&tombstone)
                    .map_err(|error| error.error)?;
                File::open(tombstone.parent().unwrap())?.sync_all()?;
            }
        }
    }
    let retirement = owner_dir.join("retired-runs");
    record_file::ensure_directory(&retirement)?;
    let retired = retirement.join(id);
    fs::rename(dir, &retired)?;
    Ok(retired)
}

fn remove(
    app: &App,
    explanation_queue: &crate::explanation_queue::Queue,
    owner: &str,
    id: &str,
) -> Result<(), ReadError> {
    // Protect the two writers that persist into a run after the proof has ended.
    if !app.papers.begin_delete(owner, Some(id)) {
        return Err(BUSY_PAPER);
    }
    if !explanation_queue.begin_run_delete(owner, id) {
        app.papers.end_delete(owner);
        return Err(BUSY_EXPLANATION);
    }
    let removed = (|| -> Result<_, ReadError> {
        let _lock = run_share_lock::lock(&app.data)?;
        let stored = proof_explanations::owned_run(&app.data, owner, id)?;
        if !terminal(&stored["run"]) {
            return Err(ACTIVE);
        }
        let dir = app.data.join("owners").join(owner).join("runs").join(id);
        let retired = retire(&dir, id, &stored)?;
        // Once moved, the run must leave the live list even if final cleanup needs a retry.
        app.trajectories.forget(&dir);
        let cleanup_result = (|| {
            File::open(retired.parent().unwrap())?.sync_all()?;
            File::open(dir.parent().unwrap())?.sync_all()?;
            cleanup(&app.data, &retired)
        })();
        Ok((stored["owner"].as_str().unwrap().to_owned(), cleanup_result))
    })();
    explanation_queue.end_run_delete(owner, id);
    app.papers.end_delete(owner);
    let (saved_owner, cleanup_result) = removed?;
    app.sessions.lock().unwrap().retire_run(saved_owner, id);
    cleanup_result
}

pub async fn handle(
    app: &Arc<App>,
    req: Request<Incoming>,
    id: String,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|cookie| cookie.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let service = app.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let (mut reply, sample, explanations) = {
            let mut sessions = service.sessions.lock().unwrap();
            let (reply, _) = sessions.begin_request(
                &service.data,
                &cookies,
                &csrf,
                service.secure,
                RequestScope::ControlJob,
            )?;
            let sample = id == run_reads::SAMPLE && sessions.sample().is_some();
            (reply, sample, sessions.explanations.clone())
        };
        if reply.status != 200 {
            return Ok(reply);
        }
        let result = if sample {
            Err(ReadError::Http(
                403,
                "示例运行只读。新建研究后可以提交指导、编辑计划和归档。",
            ))
        } else if let Some(explanations) = explanations {
            remove(
                &service,
                &explanations,
                reply.owner.as_deref().unwrap(),
                &id,
            )
        } else {
            Err(ReadError::Http(503, "服务暂时不可用。"))
        };
        match result {
            Ok(()) => reply.body = json!({"deletedId":id}),
            Err(ReadError::Http(status, message)) => {
                reply.status = status as u16;
                reply.body = json!({"error":message});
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
