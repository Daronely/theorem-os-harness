use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{Mutex as AsyncMutex, OwnedMutexGuard},
};

type Pending = HashMap<(String, String), Weak<AsyncMutex<()>>>;

pub struct Commands {
    helper: PathBuf,
    pending: Mutex<Pending>,
}

impl Commands {
    pub fn new(helper: PathBuf) -> Self {
        Self {
            helper,
            pending: Mutex::default(),
        }
    }

    pub async fn reserve(&self, run: &str, command: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut pending = self.pending.lock().unwrap();
            pending.retain(|_, lock| lock.strong_count() != 0);
            let entry = pending
                .entry((run.to_owned(), command.to_owned()))
                .or_default();
            entry.upgrade().unwrap_or_else(|| {
                let lock = Arc::new(AsyncMutex::new(()));
                *entry = Arc::downgrade(&lock);
                lock
            })
        };
        lock.lock_owned().await
    }

    async fn send(&self, run: &str, command: &Value) -> Option<Value> {
        // Plan approval returns only a small receipt. Keep stdin open while the
        // supervisor is working because end-of-file cancels its command operation.
        tokio::time::timeout(Duration::from_secs(20), async {
            let mut child = Command::new(&self.helper)
                .arg("command")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .ok()?;
            let mut stdin = child.stdin.take()?;
            let mut input = serde_json::to_vec(&json!({"id":run,"command":command})).ok()?;
            input.push(b'\n');
            stdin.write_all(&input).await.ok()?;
            let mut bytes = Vec::new();
            child
                .stdout
                .take()?
                .take(8193)
                .read_to_end(&mut bytes)
                .await
                .ok()?;
            if bytes.len() > 8192 || !child.wait().await.ok()?.success() {
                return None;
            }
            let packet: Value = serde_json::from_slice(&bytes).ok()?;
            (packet["kind"] == "value").then(|| packet["value"].clone())
        })
        .await
        .ok()
        .flatten()
    }

    pub async fn approve(&self, run: &str, command: &Value) -> Value {
        let approval = &command["approval"];
        let id = &approval["id"];
        let version = &approval["planVersion"];
        if let Some(reply) = self.send(run, command).await
            && reply["id"] == *id
            && reply["planVersion"] == *version
        {
            let status = &reply["status"];
            if matches!(status.as_str(), Some("queued" | "already_queued")) {
                return json!({"id":id,"status":status,"planVersion":version});
            }
            if status == "rejected"
                && let Some(
                    reason @ ("math_plan_approval_invalid"
                    | "math_plan_approval_id_conflict"
                    | "math_plan_approval_not_required"
                    | "math_plan_approval_run_inactive"
                    | "math_plan_approval_already_approved"
                    | "math_plan_approval_plan_unavailable"
                    | "math_plan_approval_version_conflict"
                    | "math_plan_approval_limit"
                    | "math_runtime_lease_busy"),
                ) = reply["reason"].as_str()
            {
                return json!({"id":id,"status":status,"reason":reason,"planVersion":version});
            }
        }
        json!({"id":id,"status":"unknown","reason":"命令回执暂不可用。"})
    }
}
