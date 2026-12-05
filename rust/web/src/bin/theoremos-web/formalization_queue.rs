//! Own admission, progress, audit and cancellation of hosted formalizations.
use super::{
    App, ReadError,
    formalization_binding::{INVALID, checked, value_digest},
    formalization_reads::{self, detailed, required},
    identity::{digest, record},
    language_worker::{self, Language},
    record_file::{self, write_record},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock, Weak},
};
use theoremos_library::{formalization, lean_task};
use tokio::sync::oneshot;

mod handoff;
mod worker;

type Result<T> = std::result::Result<T, ReadError>;
const QUEUE_LIMIT: usize = 8;
const PER_OWNER: usize = 2;
const RECORDS_PER_OWNER: usize = 20;
const MISSING: ReadError = ReadError::Http(404, "形式化任务不存在或不属于当前会话。");

#[derive(Clone, PartialEq, Eq, Hash)]
struct Task {
    owner: String,
    id: String,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    task: Task,
    audit: bool,
}

struct Work {
    key: Key,
    input: Value,
    queued: String,
    deadline: Option<i64>,
}

struct Active {
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Work>,
    running: HashMap<Key, Active>,
    handoffs: HashMap<Task, bool>,
    closing: bool,
}

pub(super) struct Queue {
    root: PathBuf,
    helper: PathBuf,
    image: String,
    service: OnceLock<Weak<App>>,
    state: Mutex<State>,
    changed: tokio::sync::Notify,
}

fn now() -> String {
    super::session_http::millis(chrono::Utc::now().timestamp_millis())
}

fn active(item: &Value) -> bool {
    matches!(item["status"].as_str(), Some("queued" | "running"))
}

fn finished(item: &mut Value, status: &str, reason: Option<&str>) {
    let at = now();
    item["status"] = status.into();
    item["updatedAt"] = at.clone().into();
    item["finishedAt"] = at.into();
    if let Some(reason) = reason {
        item["reason"] = reason.into();
    }
}

fn entries(path: &Path) -> Result<Vec<fs::DirEntry>> {
    match fs::read_dir(path) {
        Ok(entries) => entries.collect::<io::Result<_>>().map_err(Into::into),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.into()),
    }
}

impl Queue {
    pub(super) fn open(root: PathBuf, helper: PathBuf, image: String) -> Result<Arc<Self>> {
        let queue = Arc::new(Self {
            root,
            helper,
            image,
            service: OnceLock::new(),
            state: Mutex::new(State::default()),
            changed: tokio::sync::Notify::new(),
        });
        queue.recover()?;
        Ok(queue)
    }

    pub(super) fn attach(&self, app: &Arc<App>) {
        assert!(self.service.set(Arc::downgrade(app)).is_ok());
    }

    fn owners(&self, owner: &str) -> PathBuf {
        self.root.join("owners").join(owner)
    }

    fn dir(&self, task: &Task) -> PathBuf {
        self.owners(&task.owner)
            .join("formalizations")
            .join(&task.id)
    }

    fn save(&self, task: &Task, saved: &Value) -> Result<()> {
        write_record(&self.dir(task).join("record.json"), saved)
    }

    fn recover(&self) -> Result<()> {
        for owner in entries(&self.root.join("owners"))? {
            for task in entries(&owner.path().join("formalizations"))? {
                let Some(id) = task
                    .file_name()
                    .to_str()
                    .filter(|id| formalization_reads::id(id))
                    .map(str::to_owned)
                else {
                    continue;
                };
                let path = task.path().join("record.json");
                let Some(mut saved) = record(&path)? else {
                    continue;
                };
                if saved["formalization"]["id"] != id
                    || saved["owner"].as_str().map(digest).as_deref() != owner.file_name().to_str()
                {
                    continue;
                }
                let mut changed = false;
                let item = &mut saved["formalization"];
                if active(item) {
                    finished(item, "error", Some("formalization_interrupted"));
                    let (_, _, count) =
                        record_file::page(&task.path().join("activity"), u64::MAX, 0)?;
                    if count > item["activity"]["count"].as_u64().unwrap_or(0) {
                        item["activity"]["count"] = count.into();
                    }
                    changed = true;
                }
                if item["workflow"] == "solve"
                    && item["humanReview"] != true
                    && item["status"] == "confirmed"
                    && item["runId"].is_null()
                    && item["researchError"].is_null()
                {
                    item["researchError"] = "formalization_research_interrupted".into();
                    changed = true;
                }
                if active(&item["backgroundReview"]) {
                    let review = &mut item["backgroundReview"];
                    review["status"] = "interrupted".into();
                    review["reason"] = "formalization_audit_interrupted".into();
                    review["finishedAt"] = now().into();
                    changed = true;
                }
                if changed {
                    write_record(&path, &saved)?;
                }
            }
        }
        Ok(())
    }

    fn live(state: &State, owner: &str) -> HashMap<String, Value> {
        let running = state.running.keys().filter(|key| !key.audit).count();
        state
            .waiting
            .iter()
            .filter(|work| !work.key.audit)
            .enumerate()
            .filter(|(_, work)| work.key.task.owner == owner)
            .map(|(index, work)| {
                (
                    work.key.task.id.clone(),
                    json!({
                        "queue":{"position":index + 1,"ahead":index,"running":running,"slots":1}
                    }),
                )
            })
            .collect()
    }

    pub(super) fn views(&self, owner: &str) -> HashMap<String, Value> {
        Self::live(&self.state.lock().unwrap(), owner)
    }

    pub(super) fn counts(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut value = json!({"running":state.running.len(),"queued":state.waiting.len()});
        if let Some(at) = state.waiting.iter().map(|work| &work.queued).min() {
            value["oldestQueuedAt"] = at.clone().into();
        }
        value
    }

    fn load(&self, task: &Task) -> Result<Value> {
        required(&self.dir(task), &task.owner, &task.id)
    }

    fn tombstone(&self, owner: &str, creation: &Value) -> PathBuf {
        self.owners(owner)
            .join("deleted-formalization-requests")
            .join(format!(
                "{}.json",
                digest(creation["requestId"].as_str().unwrap_or_default())
            ))
    }

    pub(super) fn replay(&self, owner: &str, creation: &Value) -> Result<Option<Value>> {
        self.replayed(&self.state.lock().unwrap(), owner, creation)
    }

    fn replayed(&self, state: &State, owner: &str, creation: &Value) -> Result<Option<Value>> {
        if creation.is_null() {
            return Ok(None);
        }
        for entry in entries(&self.owners(owner).join("formalizations"))? {
            let Some(id) = entry
                .file_name()
                .to_str()
                .filter(|id| formalization_reads::id(id))
                .map(str::to_owned)
            else {
                continue;
            };
            let Some(saved) = record(&entry.path().join("record.json"))? else {
                continue;
            };
            if saved["owner"].as_str().map(digest).as_deref() == Some(owner)
                && saved["creation"]["requestId"] == creation["requestId"]
            {
                let live = Self::live(state, owner);
                return Self::same_request(creation, &saved["creation"])
                    .and_then(|()| detailed(&entry.path(), &saved, live.get(&id)))
                    .map(Some);
            }
        }
        if let Some(previous) = record(&self.tombstone(owner, creation))? {
            Self::same_request(creation, &previous)?;
            return Err(ReadError::Http(
                410,
                "这次提交对应的形式化已删除，请发起新研究。",
            ));
        }
        Ok(None)
    }

    fn same_request(wanted: &Value, saved: &Value) -> Result<()> {
        if wanted["digest"] != saved["digest"] {
            Err(ReadError::Http(
                409,
                "同一提交请求不能使用不同的题目或配置。",
            ))
        } else {
            Ok(())
        }
    }

    pub(super) fn create(
        self: &Arc<Self>,
        owner: &str,
        saved: Value,
        input: Value,
    ) -> Result<(u16, Value)> {
        let task = Task {
            owner: owner.into(),
            id: saved["formalization"]["id"].as_str().ok_or(MISSING)?.into(),
        };
        let mut state = self.state.lock().unwrap();
        if let Some(replay) = self.replayed(&state, owner, &saved["creation"])? {
            return Ok((200, replay));
        }
        if state.closing {
            return Err(ReadError::Http(503, "服务正在停止，请稍后重试。"));
        }
        let queued = state
            .waiting
            .iter()
            .map(|work| &work.key)
            .chain(
                state
                    .running
                    .iter()
                    .filter(|(_, active)| active.cancel.is_some())
                    .map(|(key, _)| key),
            )
            .filter(|key| !key.audit)
            .collect::<Vec<_>>();
        if queued.len() >= QUEUE_LIMIT {
            return Err(ReadError::Http(429, "形式化队列已满，请稍后重试。"));
        }
        if queued.iter().filter(|key| key.task.owner == owner).count() >= PER_OWNER {
            return Err(ReadError::Http(
                429,
                "当前账号的形式化队列已满，请等待已有任务结束。",
            ));
        }
        let mut count = 0;
        for entry in entries(&self.owners(owner).join("formalizations"))? {
            if let Some(id) = entry
                .file_name()
                .to_str()
                .filter(|id| formalization_reads::id(id))
                && required(&entry.path(), owner, id).is_ok()
            {
                count += 1;
            }
        }
        if count >= RECORDS_PER_OWNER {
            return Err(ReadError::Http(
                429,
                "形式化记录已满，请先删除不需要的记录。",
            ));
        }
        self.save(&task, &saved)?;
        let mut result = saved["formalization"].clone();
        state.waiting.push_back(Work {
            key: Key {
                task: task.clone(),
                audit: false,
            },
            input,
            queued: result["createdAt"].as_str().unwrap_or_default().into(),
            deadline: None,
        });
        if let Some(view) = Self::live(&state, owner).remove(&task.id) {
            result["queue"] = view["queue"].clone();
        }
        drop(state);
        self.pump();
        Ok((201, result))
    }

    fn stop(state: &mut State, task: &Task, audit_only: bool) {
        let matches = |key: &Key| key.task == *task && (!audit_only || key.audit);
        state.waiting.retain(|work| !matches(&work.key));
        for (key, active) in &mut state.running {
            if matches(key)
                && let Some(cancel) = active.cancel.take()
            {
                let _ = cancel.send(());
            }
        }
    }

    pub(super) fn forget_owner(&self, owner: &str) {
        let mut state = self.state.lock().unwrap();
        state.waiting.retain(|work| work.key.task.owner != owner);
        for (task, live) in &mut state.handoffs {
            if task.owner == owner {
                *live = false;
            }
        }
        for (key, active) in &mut state.running {
            if key.task.owner == owner
                && let Some(cancel) = active.cancel.take()
            {
                let _ = cancel.send(());
            }
        }
    }

    pub(super) fn suspend_owner(&self, owner: &str) -> Result<()> {
        let ids = {
            let mut state = self.state.lock().unwrap();
            for (task, live) in &mut state.handoffs {
                if task.owner == owner {
                    *live = false;
                }
            }
            state
                .waiting
                .iter()
                .map(|work| &work.key)
                .chain(state.running.keys())
                .filter(|key| key.task.owner == owner)
                .map(|key| key.task.id.clone())
                .collect::<HashSet<_>>()
        };
        for id in ids {
            match self.cancel(owner, &id) {
                Ok(_) | Err(ReadError::Http(404, _)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub(super) fn cancel(&self, owner: &str, id: &str) -> Result<Value> {
        let task = Task {
            owner: owner.into(),
            id: id.into(),
        };
        let mut state = self.state.lock().unwrap();
        let mut saved = self.load(&task)?;
        let item = &mut saved["formalization"];
        if active(item) {
            finished(item, "cancelled", None);
        }
        if active(&item["backgroundReview"]) {
            let review = &mut item["backgroundReview"];
            review["status"] = "cancelled".into();
            review["finishedAt"] = now().into();
            item["updatedAt"] = review["finishedAt"].clone();
        }
        let result = item.clone();
        self.save(&task, &saved)?;
        Self::stop(&mut state, &task, false);
        Ok(result)
    }

    pub(super) fn confirm(&self, owner: &str, id: &str, expected: &str) -> Result<Value> {
        let _state = self.state.lock().unwrap();
        let task = Task {
            owner: owner.into(),
            id: id.into(),
        };
        let saved = self.load(&task)?;
        let who = saved["owner"].as_str().ok_or(MISSING)?;
        super::formalization_confirmation::confirm(&self.root, who, id, expected)?;
        let current = self.load(&task)?;
        detailed(&self.dir(&task), &current, None)
    }

    pub(super) fn retry(
        self: &Arc<Self>,
        owner: &str,
        id: &str,
        cookies: &str,
        session: &str,
        key: &str,
    ) -> Result<tokio::task::JoinHandle<Result<(u16, Value)>>> {
        let task = Task {
            owner: owner.into(),
            id: id.into(),
        };
        let mut state = self.state.lock().unwrap();
        let saved = self.load(&task)?;
        let item = &saved["formalization"];
        if item["runId"].is_string() {
            let view = detailed(&self.dir(&task), &saved, None)?;
            return Ok(tokio::spawn(async move {
                Ok((200, json!({"formalization":view})))
            }));
        }
        if item["status"] != "confirmed" || item["workflow"] != "solve" {
            return Err(ReadError::Http(409, "请先完成原题形式化。"));
        }
        if state.closing {
            return Err(ReadError::Http(503, "服务正在停止，请稍后重试。"));
        }
        if state.handoffs.contains_key(&task)
            || state.running.contains_key(&Key {
                task: task.clone(),
                audit: false,
            })
        {
            return Err(ReadError::Http(409, "正在交接证明研究，请稍后重试。"));
        }
        state.handoffs.insert(task.clone(), true);
        let queue = self.clone();
        let credentials = handoff::RetrySession {
            cookies: cookies.to_owned(),
            id: session.to_owned(),
        };
        let key = key.to_owned();
        Ok(tokio::spawn(async move {
            let (status, body) = queue.handoff(task.clone(), Some(credentials), key).await;
            let mut state = queue.state.lock().unwrap();
            let current = state.handoffs.remove(&task) == Some(true);
            queue.changed.notify_one();
            if !current {
                return Err(MISSING);
            }
            let mut saved = queue.load(&task)?;
            let item = &mut saved["formalization"];
            if status == 200 {
                item["runId"] = body["runId"].clone();
                item.as_object_mut().unwrap().remove("researchError");
            } else if !matches!(status, 400 | 401 | 404 | 409 | 428) {
                item["researchError"] = "formalization_research_queue_failed".into();
            } else {
                return Ok((status, body));
            }
            item["updatedAt"] = now().into();
            queue.save(&task, &saved)?;
            if status == 200 {
                let view = detailed(&queue.dir(&task), &saved, None)?;
                Ok((200, json!({"formalization":view})))
            } else {
                Ok((status, body))
            }
        }))
    }

    pub(super) fn delete(&self, owner: &str, id: &str) -> Result<Value> {
        let task = Task {
            owner: owner.into(),
            id: id.into(),
        };
        let mut state = self.state.lock().unwrap();
        let saved = self.load(&task)?;
        if active(&saved["formalization"]) {
            return Err(ReadError::Http(409, "请先取消进行中的形式化任务。"));
        }
        if state.handoffs.contains_key(&task)
            || state.running.keys().any(|key| {
                key.task == task && !key.audit && saved["formalization"]["status"] == "confirmed"
            })
        {
            return Err(ReadError::Http(409, "正在完成形式化任务，请稍后重试。"));
        }
        for entry in entries(&self.owners(owner).join("runs"))? {
            if record(&entry.path().join("run.json"))?.is_some_and(|run| {
                run["owner"] == saved["owner"] && run["run"]["formalizationId"] == id
            }) {
                return Err(ReadError::Http(
                    409,
                    "已有研究使用这份原题，请先删除相关研究记录。",
                ));
            }
        }
        if !saved["creation"].is_null() {
            write_record(
                &self.tombstone(owner, &saved["creation"]),
                &saved["creation"],
            )?;
        }
        Self::stop(&mut state, &task, true);
        fs::remove_dir_all(self.dir(&task))?;
        fs::File::open(self.dir(&task).parent().unwrap())?.sync_all()?;
        Ok(json!({"deletedId":id}))
    }

    pub(super) async fn close(&self) {
        {
            let mut state = self.state.lock().unwrap();
            state.closing = true;
            let keys: Vec<_> = state
                .waiting
                .iter()
                .map(|work| work.key.clone())
                .chain(state.running.keys().cloned())
                .collect();
            for key in keys {
                if let Ok(mut saved) = self.load(&key.task) {
                    let item = &mut saved["formalization"];
                    if key.audit && active(&item["backgroundReview"]) {
                        let review = &mut item["backgroundReview"];
                        review["status"] = "interrupted".into();
                        review["reason"] = "formalization_audit_interrupted".into();
                        review["finishedAt"] = now().into();
                    } else if !key.audit && active(item) {
                        finished(item, "error", Some("formalization_interrupted"));
                    }
                    let _ = self.save(&key.task, &saved);
                }
                Self::stop(&mut state, &key.task, key.audit);
            }
        }
        loop {
            let changed = self.changed.notified();
            let idle = {
                let state = self.state.lock().unwrap();
                state.running.is_empty() && state.handoffs.is_empty()
            };
            if idle {
                break;
            }
            changed.await;
        }
    }
}
