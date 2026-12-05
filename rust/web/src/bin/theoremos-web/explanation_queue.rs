//! Schedule the proof explanation containers and publish independently checked evidence.
mod worker;

use super::{
    ReadError,
    identity::{Sessions, digest, record},
    proof_explanations,
    record_file::write_record,
};
use chrono::{SecondsFormat, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::informalization::report;
use tokio::{
    runtime::Handle,
    sync::{Notify, oneshot},
};

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    max_run_seconds: u64,
    max_total_tokens: u64,
    max_rounds_per_batch: u64,
    auditors: u64,
    concurrency: usize,
    queue_limit: usize,
    per_owner: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Input {
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub targets: Vec<String>,
    pub language: String,
    pub api_key: String,
    pub provider: Value,
    pub model: String,
    pub effort: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Request {
    action: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    run_id: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    language: String,
    request: Option<Input>,
}

struct Error(u16, String);
type Result<T> = std::result::Result<T, Error>;

impl From<ReadError> for Error {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::Http(status, message) => Self(status as u16, message.into()),
            _ => Self(500, "讲解记录暂时不可用。".into()),
        }
    }
}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        ReadError::from(error).into()
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn key(language: &str, target: &str) -> String {
    digest(&format!("{language}\n{target}"))
}

pub(super) fn run_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, c)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
            }
        })
}

#[derive(Eq, PartialEq)]
struct Id {
    owner: String,
    run: String,
    key: String,
}

impl Id {
    fn dir(&self, root: &Path) -> PathBuf {
        root.join("owners")
            .join(&self.owner)
            .join("runs")
            .join(&self.run)
            .join("explanations")
            .join(&self.key)
    }
}

struct Job {
    id: Id,
    owner: String,
    record: Value,
    input: Value,
    automatic: bool,
    waiting_review: bool,
    cancel: Option<oneshot::Sender<()>>,
    saved: Instant,
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    deleting: HashSet<(String, String)>,
    running: usize,
    closing: bool,
}

pub(super) struct Queue {
    data: PathBuf,
    helper: PathBuf,
    image: String,
    sessions: Weak<Mutex<Sessions>>,
    runtime: Handle,
    state: Mutex<State>,
    changed: Notify,
}

fn subdirs(root: &Path) -> io::Result<Vec<PathBuf>> {
    match fs::read_dir(root) {
        Ok(entries) => {
            let mut paths = Vec::new();
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    paths.push(entry.path());
                }
            }
            Ok(paths)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn finish(record: &mut Value, status: &str, reason: Option<&str>) {
    let timestamp = now();
    record["status"] = status.into();
    record["updatedAt"] = timestamp.clone().into();
    record["finishedAt"] = timestamp.into();
    let record = record.as_object_mut().unwrap();
    record.shift_remove("queue");
    if status == "approved" {
        record.shift_remove("progress");
    }
    if let Some(reason) = reason {
        record.insert("reason".into(), reason.into());
    }
}

fn binding(input: &Value) -> String {
    let mut request = input.clone();
    let fields = request.as_object_mut().unwrap();
    for field in ["id", "apiKey", "checkpoint"] {
        fields.shift_remove(field);
    }
    let proof = fields.shift_remove("proof").unwrap();
    fields.insert("proofDigest".into(), digest(proof.as_str().unwrap()).into());
    let provider = fields["provider"].as_object_mut().unwrap();
    provider
        .retain(|field, _| matches!(field.as_str(), "id" | "baseUrl" | "harness" | "execution"));
    digest(&canonical_json(&request))
}

fn status(job: &Job, value: &str) -> bool {
    job.record["status"] == value
}

impl Queue {
    pub fn start(
        data: PathBuf,
        helper: PathBuf,
        image: String,
        sessions: Weak<Mutex<Sessions>>,
    ) -> std::result::Result<Arc<Self>, ReadError> {
        for owner in subdirs(&data.join("owners"))? {
            for run in subdirs(&owner.join("runs"))? {
                for explanation in subdirs(&run.join("explanations"))? {
                    let path = explanation.join("record.json");
                    if let Some(mut record) = record(&path)?
                        && matches!(record["status"].as_str(), Some("queued" | "running"))
                    {
                        finish(&mut record, "error", Some("explanation_interrupted"));
                        write_record(&path, &record)?;
                    }
                }
            }
        }
        Ok(Arc::new(Self {
            data,
            helper,
            image,
            sessions,
            runtime: Handle::current(),
            state: Mutex::default(),
            changed: Notify::new(),
        }))
    }

    pub fn counts(&self) -> Value {
        let state = self.state.lock().unwrap();
        let waiting: Vec<_> = state
            .jobs
            .iter()
            .filter(|job| status(job, "queued"))
            .collect();
        let mut report = json!({"running":state.running,"queued":waiting.len()});
        if let Some(at) = waiting
            .iter()
            .filter_map(|job| job.record["createdAt"].as_str())
            .min()
        {
            report["oldestQueuedAt"] = at.into();
        }
        report
    }

    fn view(state: &State, job: &Job) -> Value {
        let mut item = job.record.clone();
        if status(job, "queued") && !job.waiting_review {
            let ahead = state
                .jobs
                .iter()
                .filter(|other| status(other, "queued") && !other.waiting_review)
                .take_while(|other| other.id != job.id)
                .count();
            item["queue"] = json!({"position":ahead+1,"ahead":state.running+ahead});
        }
        item
    }

    pub fn views(&self, owner: &str, run: &str) -> HashMap<String, Value> {
        let state = self.state.lock().unwrap();
        Self::run_views(&state, owner, run)
    }

    fn run_views(state: &State, owner: &str, run: &str) -> HashMap<String, Value> {
        state
            .jobs
            .iter()
            .filter(|job| job.id.owner == owner && job.id.run == run)
            .map(|job| (job.id.key.clone(), Self::view(state, job)))
            .collect()
    }

    pub fn dispatch(self: &Arc<Self>, request: Request, config: &Value) -> Value {
        match self.handle(request, config) {
            Ok(value) => json!({"value":value}),
            Err(Error(status, message)) => json!({"status":status,"error":message}),
        }
    }

    pub(super) fn begin_run_delete(&self, owner: &str, run: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.deleting.contains(&(owner.to_owned(), String::new()))
            || state
                .jobs
                .iter()
                .any(|job| job.id.owner == owner && job.id.run == run)
        {
            return false;
        }
        state.deleting.insert((owner.into(), run.into()))
    }

    pub(super) fn end_run_delete(&self, owner: &str, run: &str) {
        self.state
            .lock()
            .unwrap()
            .deleting
            .remove(&(owner.into(), run.into()));
    }

    pub(crate) fn begin_owner_delete(&self, owner: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.deleting.insert((owner.into(), String::new())) {
            return false;
        }
        state.jobs.retain(|job| job.id.owner != owner);
        true
    }

    pub(super) fn stop_owner(&self, owner: &str) -> std::result::Result<(), ReadError> {
        let mut state = self.state.lock().unwrap();
        while let Some(index) = state.jobs.iter().position(|job| job.id.owner == owner) {
            self.cancel_job(&mut state, index)?;
        }
        Ok(())
    }

    fn cancel_job(&self, state: &mut State, index: usize) -> std::result::Result<Value, ReadError> {
        let job = &state.jobs[index];
        let mut record = job.record.clone();
        finish(&mut record, "cancelled", None);
        write_record(&job.id.dir(&self.data).join("record.json"), &record)?;
        state.jobs.remove(index);
        Ok(record)
    }

    pub(super) fn create(
        self: &Arc<Self>,
        owner: String,
        run_id: String,
        input: Input,
        config: &Value,
    ) -> (u16, Value) {
        let request = Request {
            action: "create".into(),
            owner,
            run_id,
            target: String::new(),
            language: String::new(),
            request: Some(input),
        };
        match self.handle(request, config) {
            Ok(explanation) => (201, json!({"explanation":explanation})),
            Err(Error(status, message)) => (status, json!({"error":message})),
        }
    }

    pub(super) fn control(
        self: &Arc<Self>,
        delete: bool,
        owner: String,
        run_id: String,
        target: String,
        language: String,
    ) -> (u16, Value) {
        let request = Request {
            action: if delete { "remove" } else { "cancel" }.into(),
            owner,
            run_id,
            target,
            language,
            request: None,
        };
        match self.handle(request, &Value::Null) {
            Err(Error(status, message)) => (status, json!({"error":message})),
            Ok(value) => match (delete, value.as_str()) {
                (true, Some("active")) => (409, json!({"error":"讲解正在生成，请先取消。"})),
                (true, Some("deleted")) => (200, json!({"deleted":true})),
                (false, _) if !value.is_null() => (200, json!({"explanation":value})),
                _ => (404, json!({"error":"这份讲解还没有生成。"})),
            },
        }
    }

    fn handle(self: &Arc<Self>, request: Request, config: &Value) -> Result<Value> {
        if request.action == "counts" {
            return Ok(self.counts());
        }
        let owner = digest(&request.owner);
        let mut state = self.state.lock().unwrap();
        if matches!(request.action.as_str(), "beginDelete" | "endDelete") {
            if !request.run_id.is_empty() && !run_id(&request.run_id) {
                return Err(Error(400, "运行标识无效。".into()));
            }
            let deletion = (owner, request.run_id);
            if request.action == "endDelete" {
                state.deleting.remove(&deletion);
                return Ok(Value::Null);
            }
            if deletion.1.is_empty() {
                state.jobs.retain(|job| job.id.owner != deletion.0);
            } else if state
                .jobs
                .iter()
                .any(|job| job.id.owner == deletion.0 && job.id.run == deletion.1)
            {
                return Ok(false.into());
            }
            return Ok(state.deleting.insert(deletion).into());
        }
        if request.action == "forget" {
            state.jobs.retain(|job| job.id.owner != owner);
            return Ok(Value::Null);
        }
        if !run_id(&request.run_id) || request.owner.is_empty() {
            return Err(Error(400, "运行标识无效。".into()));
        }
        let run_dir = self
            .data
            .join("owners")
            .join(&owner)
            .join("runs")
            .join(&request.run_id);
        let id = Id {
            owner,
            run: request.run_id,
            key: key(&request.language, &request.target),
        };
        let dir = id.dir(&self.data);
        let path = dir.join("record.json");
        let position = state.jobs.iter().position(|job| job.id == id);
        match request.action.as_str() {
            "active" => {
                Ok(json!(state.jobs.iter().any(
                    |job| job.id.owner == id.owner && job.id.run == id.run
                )))
            }
            "list" => Ok(json!(proof_explanations::list(
                &run_dir.join("explanations"),
                Self::run_views(&state, &id.owner, &id.run)
            )?)),
            "get" => {
                if let Some(index) = position {
                    return Ok(Self::view(&state, &state.jobs[index]));
                }
                Ok(record(&path)?
                    .map(proof_explanations::summary)
                    .unwrap_or_default())
            }
            "cancel" => {
                let Some(index) = position else {
                    return Ok(record(&path)?.unwrap_or_default());
                };
                Ok(self.cancel_job(&mut state, index)?)
            }
            "remove" => {
                if position.is_some() {
                    return Ok(json!("active"));
                }
                if record(&path)?.is_none() {
                    return Ok(json!("missing"));
                }
                fs::remove_dir_all(&dir)?;
                fs::File::open(dir.parent().unwrap())?.sync_all()?;
                Ok(json!("deleted"))
            }
            "create" | "automatic" | "review" => {
                if state.deleting.contains(&(id.owner.clone(), id.run.clone()))
                    || state.deleting.contains(&(id.owner.clone(), String::new()))
                {
                    return Err(Error(404, "运行不存在或不属于当前会话。".into()));
                }
                let limits: Limits = serde_json::from_value(config.clone())
                    .map_err(|_| Error(503, "服务暂时不可用。".into()))?;
                let saved = record(&run_dir.join("run.json"))?
                    .filter(|saved| saved["owner"] == request.owner)
                    .ok_or_else(|| Error(404, "运行不存在或不属于当前会话。".into()))?;
                let run = &saved["run"];
                let reviewed = proof_explanations::reviewed(run);
                let pending = run["formalization"]["confirmation"] == "pending";
                if request.action == "review" {
                    self.review(&mut state, &id, reviewed, pending)?;
                    self.pump(&mut state, &limits);
                    return Ok(Value::Null);
                }
                let automatic = request.action == "automatic";
                let reply = self.enqueue(
                    &mut state,
                    Admission {
                        id,
                        owner: &request.owner,
                        run,
                        input: request
                            .request
                            .ok_or_else(|| Error(400, "讲解请求无效。".into()))?,
                        automatic,
                        reviewed,
                        pending,
                        limits: &limits,
                    },
                );
                self.pump(&mut state, &limits);
                reply
            }
            _ => Err(Error(400, "讲解操作无效。".into())),
        }
    }

    fn enqueue(self: &Arc<Self>, state: &mut State, admission: Admission<'_>) -> Result<Value> {
        let Admission {
            id,
            owner,
            run,
            input,
            automatic,
            reviewed,
            pending,
            limits,
        } = admission;
        if input.model != "deepseek-flash"
            || !matches!(input.language.as_str(), "zh" | "en")
            || !matches!(input.effort.as_str(), "low" | "high" | "max")
            || !proof_explanations::gateway(&input.provider)
        {
            return Err(Error(400, "讲解请求无效。".into()));
        }
        if run["status"] != "completed"
            || run["result"]["status"] != "evaluated_passed"
            || (!automatic && !reviewed)
        {
            return Err(Error(409, "只有通过独立验收的运行可以生成讲解。".into()));
        }
        let proof = run["result"]["proof"]
            .as_str()
            .filter(|proof| !proof.is_empty())
            .ok_or_else(|| Error(409, "这次运行没有可讲解的候选证明。".into()))?;
        let (allowed, _) =
            proof_explanations::targets(run["source"].as_str().unwrap_or_default(), proof);
        let targets = if automatic {
            input.targets
        } else {
            vec![input.target]
        };
        let mut seen = HashSet::new();
        let capacity = |state: &State| {
            if state.closing {
                return Err(Error(503, "服务正在停止，请稍后重试。".into()));
            }
            let groups = |filter_owner: bool| {
                state
                    .jobs
                    .iter()
                    .filter(|job| !filter_owner || job.id.owner == id.owner)
                    .map(|job| {
                        (
                            &job.id.owner,
                            &job.id.run,
                            if job.automatic {
                                None
                            } else {
                                Some(&job.id.key)
                            },
                        )
                    })
                    .collect::<HashSet<_>>()
                    .len()
            };
            let total = groups(false);
            if total >= limits.queue_limit {
                return Err(Error(
                    429,
                    format!("讲解队列已满：{total} 项正在生成或排队，请稍后再试。"),
                ));
            }
            if groups(true) >= limits.per_owner {
                return Err(Error(
                    429,
                    format!(
                        "每个账号最多同时生成 {} 项讲解，请等其中一项结束。",
                        limits.per_owner
                    ),
                ));
            }
            Ok(())
        };
        let automatic_failure = if !automatic {
            None
        } else if !reviewed && !pending {
            Some("explanation_statement_unreviewed")
        } else if input.api_key.is_empty() {
            Some("explanation_key_required")
        } else if capacity(state).is_err() {
            Some("explanation_queue_full")
        } else {
            None
        };

        for target in targets {
            if !allowed.contains(&target) || !seen.insert(target.clone()) {
                if automatic {
                    continue;
                }
                return Err(Error(400, "目标定理不在原题中。".into()));
            }
            let id = Id {
                owner: id.owner.clone(),
                run: id.run.clone(),
                key: key(&input.language, &target),
            };
            let dir = id.dir(&self.data);
            let existing = record(&dir.join("record.json"))?;
            let is_active = state.jobs.iter().any(|job| job.id == id);
            if automatic && (is_active || existing.is_some()) {
                continue;
            }
            if is_active {
                return Err(Error(409, "这份讲解正在生成。".into()));
            }
            if existing
                .as_ref()
                .is_some_and(|saved| saved["status"] == "approved")
            {
                return Err(Error(
                    409,
                    "这份讲解已经生成；如需重新生成，请先删除它。".into(),
                ));
            }
            if !automatic {
                capacity(state)?;
            }
            if existing.is_some() {
                remove_file(&dir.join("evidence.json"))?;
            }
            let guid = fs::read_to_string("/proc/sys/kernel/random/uuid")?;
            let timestamp = now();
            let waiting_review = automatic && !reviewed;
            let phase = if waiting_review {
                "waiting_review"
            } else {
                "queued"
            };
            let mut explanation = json!({
                "id": guid.trim(), "runId":id.run, "target":target, "language":input.language,
                "status":"queued", "createdAt":timestamp, "updatedAt":timestamp, "model":input.model,
                "effort":input.effort, "maxRunSeconds":limits.max_run_seconds, "maxTotalTokens":limits.max_total_tokens,
                "progress":{"phase":phase,"updatedAt":timestamp}
            });
            if automatic {
                explanation["automatic"] = true.into();
            }
            if let Some(reason) = automatic_failure {
                finish(&mut explanation, "error", Some(reason));
                explanation
                    .as_object_mut()
                    .unwrap()
                    .shift_remove("progress");
            }
            write_record(&dir.join("record.json"), &explanation)?;
            if automatic_failure.is_none() {
                let packet = json!({
                    "id":explanation["id"], "proof":proof, "target":target, "language":input.language,
                    "environment":run["environment"], "model":input.model, "effort":input.effort,
                    "apiKey":input.api_key, "provider":input.provider, "maxRunSeconds":limits.max_run_seconds,
                    "maxTotalTokens":limits.max_total_tokens, "maxRoundsPerBatch":limits.max_rounds_per_batch,
                    "auditors":limits.auditors
                });
                state.jobs.push(Job {
                    id,
                    owner: owner.to_owned(),
                    record: explanation,
                    input: packet,
                    automatic,
                    waiting_review,
                    cancel: None,
                    saved: Instant::now(),
                });
                if !automatic {
                    return Ok(Self::view(state, state.jobs.last().unwrap()));
                }
            }
        }
        let views = Self::run_views(state, &id.owner, &id.run);
        let directory = id.dir(&self.data);
        Ok(json!(proof_explanations::list(
            directory.parent().unwrap(),
            views
        )?))
    }

    fn review(&self, state: &mut State, id: &Id, reviewed: bool, pending: bool) -> Result<()> {
        let mut index = 0;
        while index < state.jobs.len() {
            let job = &mut state.jobs[index];
            if job.id.owner == id.owner && job.id.run == id.run && job.automatic {
                let path = job.id.dir(&self.data).join("record.json");
                if reviewed && job.waiting_review {
                    job.waiting_review = false;
                    let at = now();
                    job.record["progress"] = json!({"phase":"queued","updatedAt":at});
                    job.record["updatedAt"] = at.into();
                    write_record(&path, &job.record)?;
                } else if !reviewed && !pending {
                    let mut job = state.jobs.remove(index);
                    finish(
                        &mut job.record,
                        "cancelled",
                        Some("explanation_statement_unreviewed"),
                    );
                    write_record(&path, &job.record)?;
                    continue;
                }
            }
            index += 1;
        }
        Ok(())
    }

    fn pump(self: &Arc<Self>, state: &mut State, limits: &Limits) {
        while !state.closing && state.running < limits.concurrency {
            let next = state.jobs.iter().position(|job| {
                status(job, "queued")
                    && !job.waiting_review
                    && !(job.automatic
                        && state.jobs.iter().any(|other| {
                            other.automatic
                                && status(other, "running")
                                && job.id.owner == other.id.owner
                                && job.id.run == other.id.run
                        }))
            });
            let Some(index) = next else { break };
            let job = &mut state.jobs[index];
            let guid = job.record["id"].as_str().unwrap().to_owned();
            let mut input = std::mem::take(&mut job.input);
            let at = now();
            job.record["status"] = "running".into();
            job.record["updatedAt"] = at.clone().into();
            job.record["progress"] = json!({"phase":"preparing","updatedAt":at});
            let dir = job.id.dir(&self.data);
            if write_record(&dir.join("record.json"), &job.record).is_err() {
                state.jobs.remove(index);
                eprintln!("Cannot save explanation attempt");
                continue;
            }
            let checkpoint_binding = binding(&input);
            let checkpoint_file = dir.join("checkpoint.json");
            if let Ok(Some(saved)) = record(&checkpoint_file) {
                if saved["binding"] == checkpoint_binding {
                    input["checkpoint"] = saved["checkpoint"].clone();
                } else {
                    let _ = remove_file(&checkpoint_file);
                }
            }
            let (cancel, receiver) = oneshot::channel();
            job.cancel = Some(cancel);
            let charge = job.automatic.then(|| job.owner.clone());
            state.running += 1;
            let queue = self.clone();
            let limits = limits.clone();
            self.runtime.spawn(async move {
                let completed = queue.execute(&guid, &input, charge, receiver).await;
                queue.completed(&guid, completed, &input, &checkpoint_binding, &limits);
            });
        }
    }

    async fn execute(
        &self,
        guid: &str,
        input: &Value,
        charge: Option<String>,
        mut cancel: oneshot::Receiver<()>,
    ) -> std::result::Result<Value, &'static str> {
        if let Some(owner) = charge {
            let sessions = self.sessions.upgrade().ok_or("explanation_failed")?;
            let root = self.data.clone();
            cancel = tokio::task::spawn_blocking(move || {
                let registry = sessions.lock().unwrap();
                if !matches!(cancel.try_recv(), Err(oneshot::error::TryRecvError::Empty)) {
                    return Err("explanation_cancelled");
                }
                registry.charge_automatic_explanation(&root, &owner)?;
                Ok(cancel)
            })
            .await
            .map_err(|_| "explanation_failed")??;
        }
        let mut result = None;
        worker::run(&self.helper, &self.image, input, cancel, |message| {
            if message["type"] == "result" {
                result = Some(message);
            } else {
                self.progress(guid, &message["progress"]);
            }
        })
        .await?;
        result.ok_or("explanation_worker_no_result")
    }

    fn progress(&self, guid: &str, update: &Value) {
        let mut state = self.state.lock().unwrap();
        let Some(job) = state.jobs.iter_mut().find(|job| job.record["id"] == guid) else {
            return;
        };
        let progress = job.record["progress"].as_object_mut().unwrap();
        let force = ["phase", "approvedBatches", "modelRequestFailures"]
            .iter()
            .any(|key| update.get(key) != progress.get(*key) && update.get(key).is_some());
        progress.extend(update.as_object().unwrap().clone());
        let timestamp = now();
        progress.insert("updatedAt".into(), timestamp.clone().into());
        job.record["updatedAt"] = timestamp.into();
        if force || job.saved.elapsed() >= Duration::from_secs(5) {
            if write_record(&job.id.dir(&self.data).join("record.json"), &job.record).is_err() {
                if let Some(cancel) = job.cancel.take() {
                    let _ = cancel.send(());
                }
            } else {
                job.saved = Instant::now();
            }
        }
    }

    fn completed(
        self: &Arc<Self>,
        guid: &str,
        result: std::result::Result<Value, &'static str>,
        input: &Value,
        binding: &str,
        limits: &Limits,
    ) {
        let mut state = self.state.lock().unwrap();
        state.running -= 1;
        if let Some(index) = state.jobs.iter().position(|job| job.record["id"] == guid) {
            let mut job = state.jobs.remove(index);
            let dir = job.id.dir(&self.data);
            let (status, reason) = match result {
                Ok(result) if result["status"] == "approved" => {
                    match Self::publish(&dir, &result["evidence"], input) {
                        Ok(()) => ("approved".into(), None),
                        Err(reason) => ("error".into(), Some(reason.into())),
                    }
                }
                Ok(result) => {
                    let status = result["status"].as_str().unwrap_or("error");
                    let reason = result["reason"].as_str().unwrap_or("explanation_failed");
                    let path = dir.join("checkpoint.json");
                    if status == "error"
                        && reason == "informalization_role_retries_exhausted"
                        && result["checkpoint"].is_object()
                    {
                        let key = input["apiKey"].as_str().unwrap_or_default();
                        let quoted = serde_json::to_string(key).unwrap();
                        if !key.is_empty()
                            && !result["checkpoint"]
                                .to_string()
                                .contains(&quoted[1..quoted.len() - 1])
                        {
                            let _ = write_record(
                                &path,
                                &json!({"binding":binding,"checkpoint":result["checkpoint"]}),
                            );
                        }
                    } else if input.get("checkpoint").is_some()
                        && (status == "exhausted"
                            || matches!(
                                reason,
                                "informalization_audit_invalid"
                                    | "informalization_checkpoint_changed"
                            ))
                    {
                        let _ = remove_file(&path);
                    }
                    (status.to_owned(), Some(reason.to_owned()))
                }
                Err(reason) => ("error".into(), Some(reason.into())),
            };
            finish(&mut job.record, &status, reason.as_deref());
            if write_record(&dir.join("record.json"), &job.record).is_ok() && status == "approved" {
                let _ = remove_file(&dir.join("checkpoint.json"));
            }
        }
        self.changed.notify_one();
        self.pump(&mut state, limits);
    }

    fn publish(
        dir: &Path,
        evidence: &Value,
        input: &Value,
    ) -> std::result::Result<(), &'static str> {
        let proof = input["proof"].as_str().unwrap();
        let target = input["target"].as_str().unwrap();
        let language = input["language"].as_str().unwrap();
        let (evidence, _) = proof_explanations::verify(evidence, proof, target, language, input)?;
        report::document(
            &evidence,
            &json!({"file":"Submission.lean","text":proof}),
            None,
        )
        .map_err(|_| "explanation_evidence_invalid")?;
        write_record(&dir.join("evidence.json"), &evidence).map_err(|_| "explanation_failed")
    }

    pub async fn close(&self) {
        {
            let mut state = self.state.lock().unwrap();
            state.closing = true;
            for mut job in state.jobs.drain(..) {
                finish(&mut job.record, "error", Some("explanation_interrupted"));
                let _ = write_record(&job.id.dir(&self.data).join("record.json"), &job.record);
            }
        }
        loop {
            if self.state.lock().unwrap().running == 0 {
                break;
            }
            self.changed.notified().await;
        }
    }
}

struct Admission<'a> {
    id: Id,
    owner: &'a str,
    run: &'a Value,
    input: Input,
    automatic: bool,
    reviewed: bool,
    pending: bool,
    limits: &'a Limits,
}
