//! Run the serial proof queue and persist verdicts from isolated Lean checks.
use super::{
    community::{Community, ReadError, str_field},
    community_account::activity_file,
    community_admission as journal,
    community_lean::Checker,
    community_lock,
    record_file::write_record,
    session_http::millis,
};
use serde_json::Value;
use std::{
    future::Future,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct Worker(mpsc::UnboundedSender<String>);
impl Worker {
    pub fn start(root: PathBuf, checker: Checker, source_limit: usize) -> Result<Self, ReadError> {
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let worker = Self(sender);
        {
            let _lock = community_lock::lock(&root)?;
            let store = journal::store(&root, 0)?;
            journal::recover(&store)?;
            for id in journal::pending_submissions(&store)? {
                worker.wake(id);
            }
        }
        let retry = worker.clone();
        tokio::spawn(async move {
            while let Some(id) = receiver.recv().await {
                let result = process(&root, &id, &retry, |task, submission| {
                    let checker = checker.clone();
                    async move { checker.verdict(&task, &submission, source_limit).await }
                })
                .await;
                if let Err(err) = result {
                    eprintln!("Community checker will retry {id}: {err:?}");
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    retry.wake(id);
                }
            }
        });
        Ok(worker)
    }
    pub fn wake(&self, id: String) {
        let _ = self.0.send(id);
    }
}

async fn locked<T: Send + 'static>(
    root: &Path,
    worker: &Worker,
    action: impl FnOnce(&Community, i64) -> Result<T, ReadError> + Send + 'static,
) -> Result<T, ReadError> {
    let root = root.to_path_buf();
    let worker = worker.clone();
    tokio::task::spawn_blocking(move || {
        let _guard = community_lock::lock(&root)?;
        let now = chrono::Utc::now().timestamp_millis();
        let store = journal::store(&root, now)?;
        if let Some(id) = journal::recover(&store)? {
            worker.wake(id);
        }
        action(&store, now)
    })
    .await
    .map_err(|e| ReadError::Invalid(e.to_string()))?
}
async fn process<Fut: Future<Output = Result<(bool, Option<String>), ReadError>>>(
    root: &Path,
    id: &str,
    worker: &Worker,
    check: impl FnOnce(Value, Value) -> Fut,
) -> Result<(), ReadError> {
    let next = id.to_owned();
    let input = locked(root, worker, move |db, now| {
        let name = format!("{next}.json");
        let parts = ["submissions", &name];
        let Some(mut submission) = db.record(&parts)? else {
            return Ok(None);
        };
        if !matches!(submission["status"].as_str(), Some("queued" | "checking")) {
            return Ok(None);
        }
        let task_id = str_field(&submission, "taskId")?;
        let task = db
            .record(&["tasks", task_id, "task.json"])?
            .ok_or(ReadError::Http(404, "社区题目不存在。"))?;
        if task["status"] != "open" {
            journal::verdict(db, &next, false, None, &millis(now), activity_file(now)?)?;
            return Ok(None);
        }
        if submission["status"] != "checking" {
            submission["status"] = "checking".into();
            write_record(&db.path(&parts)?, &submission)?;
        }
        Ok(Some((task, submission)))
    })
    .await?;
    let Some((task, submission)) = input else {
        return Ok(());
    };
    let (passed, reason) = check(task, submission).await?;
    if !passed && reason.is_none() {
        return Err(ReadError::Invalid("missing rejection reason".into()));
    }
    let id = id.to_owned();
    locked(root, worker, move |db, now| {
        journal::verdict(db, &id, passed, reason, &millis(now), activity_file(now)?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[tokio::test]
    async fn interrupted_verdict_recovers_points_receipt_and_event_without_rechecking() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = journal::store(root, 0).unwrap();
        let id = "s0123456789";
        let task = ["tasks", "T1", "task.json"];
        let submission = ["submissions", "s0123456789.json"];
        write_record(
            &db.path(&task).unwrap(),
            &json!({"id":"T1","status":"open"}),
        )
        .unwrap();
        write_record(
            &db.path(&submission).unwrap(),
            &json!({"id":id,"taskId":"T1","owner":"fixture","status":"queued","points":11}),
        )
        .unwrap();
        // The award and receipt can be synced before a failure writing their public activity.
        fs::write(db.path(&["activity"]).unwrap(), b"fixture").unwrap();
        let (sender, _rx) = mpsc::unbounded_channel();
        let queue = Worker(sender);
        assert!(
            process(root, id, &queue, |task, submission| async move {
                assert_eq!(task["id"], "T1");
                assert_eq!(submission["id"], id);
                assert_eq!(submission["status"], "checking");
                Ok((true, None))
            })
            .await
            .is_err()
        );
        assert!(db.path(&["admission.json"]).unwrap().is_file());
        assert_eq!(
            db.record(&submission).unwrap().unwrap()["status"],
            "accepted"
        );
        fs::remove_file(db.path(&["activity"]).unwrap()).unwrap();
        journal::recover(&db).unwrap();
        assert_eq!(db.record(&task).unwrap().unwrap()["points"], 11);
        process(root, id, &queue, |_, _| async {
            panic!("terminal receipt was checked again")
        })
        .await
        .unwrap();
        let events = db.list(&["activity"]).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            db.record(&["activity", &events[0]]).unwrap().unwrap()["submissionId"],
            id
        );
        assert!(journal::pending_submissions(&db).unwrap().is_empty());
    }
}
