//! Persist proof-worker evidence in stream order and settle the run after Docker cleanup.
use super::{
    App, ReadError, identity, proof_explanations,
    run_execution::{
        project_run_action, project_run_end, project_run_event, project_run_worker_message,
    },
    run_lifecycle::{Observation, cancel_run, persist_run, persist_run_action},
    run_projection::{project_run_observation, project_run_restart},
    run_share_lock,
};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::watch,
};

const EVENT_LIMIT: u32 = 200;
const ACTION_LIMIT: u32 = 3_000;
const EXIT_ERROR: &str = "Rust 作业执行器意外退出。";
const NO_RESULT: &str = "没有收到运行结果。";
const INTERRUPTED: &str = "服务已重启；保留最后观测与已有证据。本次运行未恢复执行。";

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn terminal(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    )
}

fn merge(run: &mut Value, mut patch: Value) {
    run.as_object_mut()
        .unwrap()
        .extend(std::mem::take(patch.as_object_mut().unwrap()));
}

fn event(run: &mut Value, kind: &str, message: &str, details: Option<Value>) {
    let mut input = json!({});
    for field in [
        "status",
        "workers",
        "coordination",
        "timings",
        "modules",
        "modulePlan",
        "moduleApplications",
    ] {
        if let Some(value) = run.get(field) {
            input[field] = value.clone();
        }
    }
    input["lastSequence"] = run["events"]
        .as_array()
        .and_then(|events| events.last())
        .map_or(Value::Null, |event| event["sequence"].clone());
    if run["modules"].is_null() {
        input["events"] = run["events"].clone();
    }
    let mut next = project_run_event(input, kind.into(), message.into(), now(), details);
    merge(run, next["patch"].take());
    let events = run["events"].as_array_mut().unwrap();
    events.push(next["event"].take());
    if events.len() > EVENT_LIMIT as usize {
        events.remove(0);
    }
}

struct Run<'a> {
    record: Value,
    root: &'a Path,
    owner: &'a str,
    id: &'a str,
    observation: Observation,
}

impl<'a> Run<'a> {
    fn load(root: &'a Path, owner: &'a str, id: &'a str) -> Result<Self, ReadError> {
        let record = proof_explanations::owned_run(root, owner, id)?;
        if record["nativeDispatch"] != true {
            return Err(ReadError::Http(409, "该运行由旧调度器处理。"));
        }
        Ok(Self {
            record,
            root,
            owner,
            id,
            observation: Observation::Keep,
        })
    }

    fn run(&self) -> &Value {
        &self.record["run"]
    }

    fn run_mut(&mut self) -> &mut Value {
        &mut self.record["run"]
    }

    fn raw_owner(&self) -> &str {
        self.record["owner"].as_str().unwrap()
    }

    fn directory(&self) -> PathBuf {
        self.root
            .join("owners")
            .join(self.owner)
            .join("runs")
            .join(self.id)
    }

    fn save(mut self) -> Result<(), ReadError> {
        let run = self.record["run"].take();
        persist_run(
            self.root,
            self.record["owner"].as_str().unwrap(),
            run,
            self.observation,
            None,
            true,
        )?;
        Ok(())
    }

    fn apply(&mut self, mut message: Value) -> Result<bool, ReadError> {
        let kind = message["type"].as_str().unwrap_or_default();
        if terminal(self.run())
            && !matches!(kind, "observation" | "catalog")
            && !(kind == "library_restart" && self.run()["status"] == "cancelled")
        {
            return Ok(false);
        }
        match kind {
            "progress" => {
                let phase = message["event"].as_str().unwrap_or_default().to_owned();
                let text = message["message"].as_str().unwrap_or_default().to_owned();
                self.run_mut()["phase"] = phase.clone().into();
                event(
                    self.run_mut(),
                    &phase,
                    &text,
                    message.as_object_mut().unwrap().shift_remove("details"),
                );
            }
            "action" => {
                let mut next = project_run_action(
                    self.run().get("actions").cloned(),
                    message["action"].take(),
                    now(),
                    ACTION_LIMIT,
                );
                if let Some(record) = next.as_object_mut().unwrap().shift_remove("record") {
                    persist_run_action(self.root, self.raw_owner(), self.id, record)?;
                }
                self.run_mut()["actions"] = next["tally"].take();
            }
            "library_restart" => {
                let Some(next) = project_run_restart(self.projection_input()?, message) else {
                    return Ok(false);
                };
                self.run_mut()["solverAttempt"] = next;
                self.observation = Observation::Clear;
            }
            "observation" => {
                let Some(mut patch) = project_run_observation(
                    self.projection_input()?,
                    message["observation"].take(),
                )?
                else {
                    return Ok(false);
                };
                self.observation = Observation::Replace(
                    patch
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("observation")
                        .unwrap(),
                );
                merge(self.run_mut(), patch);
            }
            "catalog" => match catalog::import(self.root, self.owner, message["catalog"].take()) {
                Ok(digest) => self.run_mut()["knowledgeCatalogDigest"] = digest.into(),
                Err(_) => event(
                    self.run_mut(),
                    "archive_failed",
                    "本次知识材料未能保存；已有证明验收状态不变。",
                    None,
                ),
            },
            "artifact" | "result" | "error" => {
                let Some(patch) =
                    project_run_worker_message(message, !self.run()["result"].is_null(), now())?
                else {
                    return Ok(false);
                };
                merge(self.run_mut(), patch);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn projection_input(&self) -> Result<Value, ReadError> {
        let mut input = json!({});
        for field in [
            "id",
            "solverAttempt",
            "harness",
            "agentHarness",
            "researchMode",
            "nativeTeamCapacity",
            "nativeTeamPreferredProfiles",
            "researchConfiguration",
            "skillLoading",
            "researchSkill",
            "planApproval",
            "initialPlanApproval",
        ] {
            if let Some(value) = self.run().get(field) {
                input[field] = value.clone();
            }
        }
        if input["solverAttempt"].is_null()
            && let Some(sequence) = self.record["observationSequence"].as_u64()
            && let Some(frame) = identity::record(
                &self
                    .directory()
                    .join("observations")
                    .join(format!("{sequence}.json")),
            )?
        {
            input["observation"] = json!({"solverRunId":frame["solverRunId"], "sequence":sequence});
        }
        Ok(input)
    }
}

fn wake(app: &App, owner: &str, id: &str) {
    app.sessions.lock().unwrap().wake_runs(
        owner,
        &format!(
            "native/{id}/{}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ),
    );
}

fn write(
    app: &App,
    owner: &str,
    id: &str,
    change: impl FnOnce(&mut Run<'_>) -> Result<bool, ReadError>,
) -> Result<bool, ReadError> {
    let changed = {
        let _lock = run_share_lock::lock(&app.data)?;
        let mut run = Run::load(&app.data, owner, id)?;
        if change(&mut run)? {
            run.save()?;
            true
        } else {
            false
        }
    };
    if changed {
        wake(app, owner, id);
    }
    Ok(changed)
}

pub(super) fn cancel(app: &App, owner: &str, id: &str) -> Result<Value, ReadError> {
    write(app, owner, id, |stored| {
        let Some(next) = cancel_run(stored.run().clone(), now(), EVENT_LIMIT)? else {
            return Ok(false);
        };
        *stored.run_mut() = next;
        Ok(true)
    })?;
    let directory = app.data.join("owners").join(owner).join("runs").join(id);
    super::run_write::hydrate_run(
        &directory,
        &proof_explanations::owned_run(&app.data, owner, id)?,
    )
}

fn start(app: &App, owner: &str, id: &str) -> Result<bool, ReadError> {
    write(app, owner, id, |stored| {
        let run = stored.run_mut();
        if run["status"] != "queued" {
            return Ok(false);
        }
        run["status"] = "running".into();
        run["startedAt"] = now().into();
        run.as_object_mut().unwrap().shift_remove("queue");
        event(run, "preparing", "正在准备独立运行环境", None);
        Ok(true)
    })
}

fn finish(run: &mut Value) {
    let phase = run["result"]["status"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let state = json!({
        "formalization":run["formalization"],
    });
    let mut state = state;
    if let Some(at) = run.get("finishedAt") {
        state["finishedAt"] = at.clone();
    }
    let mut next = project_run_end(state, phase, now());
    merge(run, next["patch"].take());
    run.as_object_mut().unwrap().shift_remove("queue");
    if run["events"]
        .as_array()
        .and_then(|events| events.last())
        .is_none_or(|event| event["type"] != "finished")
    {
        event(run, "finished", next["message"].as_str().unwrap(), None);
    }
}

fn settle(
    app: &Arc<App>,
    owner: &str,
    id: &str,
    failure: Option<String>,
    provider: &Value,
    key: &str,
) -> Result<(), ReadError> {
    let mut outcome = None;
    write(app, owner, id, |stored| {
        let run = stored.run_mut();
        if terminal(run) {
            return Ok(false);
        }
        if failure.is_none() && !run["result"].is_null() {
            finish(run);
        } else {
            let message = failure
                .or_else(|| run["error"].as_str().map(str::to_owned))
                .unwrap_or_else(|| NO_RESULT.into());
            run["status"] = "error".into();
            run["phase"] = "error".into();
            run["error"] = message.clone().into();
            run["finishedAt"] = now().into();
            if run["failure"].is_null() {
                run["failure"] = json!({"kind":"environment"});
            }
            event(run, "error", &message, None);
        }
        outcome = Some((stored.raw_owner().to_owned(), stored.run().clone()));
        Ok(true)
    })?;
    if let Some((raw_owner, run)) = outcome {
        if run["status"] == "completed" && run["result"]["status"] == "evaluated_passed" {
            let queued = {
                let mut sessions = app.sessions.lock().unwrap();
                if proof_explanations::reviewed(&run) {
                    sessions.proof_milestone(&raw_owner, "firstAcceptedAt");
                }
                sessions.automatic_proof_explanations(&raw_owner, &run, provider, key)
            };
            if !queued {
                write(app, owner, id, |stored| {
                    event(
                        stored.run_mut(),
                        "explanation_queue_failed",
                        "证明已验收，自动讲解未能保存；请稍后重试。",
                        None,
                    );
                    Ok(true)
                })?;
            }
        }
        if proof_explanations::reviewed(&run) {
            let app = app.clone();
            tokio::task::spawn_blocking(move || {
                super::proof_notifications::send(&app, &raw_owner, &run, false)
            });
        }
    }
    Ok(())
}

fn clean(value: Value, key: &str) -> serde_json::Result<Value> {
    if key.is_empty() {
        return Ok(value);
    }
    let quoted = serde_json::to_string(key)?;
    serde_json::from_str(
        &value
            .to_string()
            .replace(&quoted[1..quoted.len() - 1], "[REDACTED]"),
    )
}

pub(super) async fn execute(
    app: Arc<App>,
    owner: String,
    id: String,
    request: Value,
    socket: PathBuf,
    cancel: watch::Receiver<()>,
) {
    let service = app.clone();
    let run = id.clone();
    let actor = owner.clone();
    match tokio::task::spawn_blocking(move || start(&service, &actor, &run)).await {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => return,
        error => {
            eprintln!("[proof {id}] start failed: {error:?}");
            return;
        }
    }
    let provider = request["provider"].clone();
    let key = request["input"]["apiKey"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let failure = supervise(&app, &owner, &id, request, socket, cancel, &key)
        .await
        .err();
    if let Err(error) = tokio::task::spawn_blocking(move || {
        if let Err(error) = settle(&app, &owner, &id, failure, &provider, &key) {
            eprintln!("[proof {id}] terminal record: {error:?}");
        }
    })
    .await
    {
        eprintln!("[proof] terminal record task: {error}");
    }
}

async fn supervise(
    app: &Arc<App>,
    owner: &str,
    id: &str,
    request: Value,
    socket: PathBuf,
    mut cancel: watch::Receiver<()>,
    key: &str,
) -> Result<(), String> {
    const START_ERROR: &str = "无法启动 Rust 作业执行器。";
    let mut request = request.to_string().into_bytes();
    request.push(b'\n');
    let stream = UnixStream::connect(socket).await.map_err(|_| START_ERROR)?;
    let (input, mut output) = stream.into_split();
    output.write_all(&request).await.map_err(|_| START_ERROR)?;
    drop(request);
    let mut input = BufReader::new(input);
    let mut raw = Vec::new();
    let mut cancelled = false;
    let mut failure = None;
    let mut exited = false;
    loop {
        let read = tokio::select! {
            biased;
            _ = cancel.changed(), if !cancelled => {
                cancelled = true;
                let _ = output.write_all(b"cancel\n").await;
                continue;
            }
            read = input.read_until(b'\n', &mut raw) => read,
        };
        let Ok(length) = read else { break };
        if length == 0 {
            break;
        }
        let packet = serde_json::from_slice::<Value>(&raw);
        raw.clear();
        let Ok(mut packet) = packet else { continue };
        match packet["kind"].as_str() {
            Some("message") if failure.is_none() => {
                let message = packet["value"].take();
                if cancelled
                    && !matches!(
                        message["type"].as_str(),
                        Some("observation" | "library_restart" | "catalog")
                    )
                {
                    continue;
                }
                let service = app.clone();
                let actor = owner.to_owned();
                let run = id.to_owned();
                let key = key.to_owned();
                let applied = tokio::task::spawn_blocking(move || {
                    let message = clean(message, &key)?;
                    let waiting = message["type"] == "progress"
                        && message["event"] == "plan_approval_requested";
                    let mut notification = None;
                    let changed = write(&service, &actor, &run, |stored| {
                        let changed = stored.apply(message)?;
                        if changed && waiting {
                            notification =
                                Some((stored.raw_owner().to_owned(), stored.run().clone()));
                        }
                        Ok(changed)
                    })?;
                    if let Some((owner, run)) = notification {
                        tokio::task::spawn_blocking(move || {
                            super::proof_notifications::send(&service, &owner, &run, true)
                        });
                    }
                    Ok::<_, ReadError>(changed)
                })
                .await;
                if !matches!(applied, Ok(Ok(_))) {
                    eprintln!("[proof {id}] worker update could not be saved");
                    failure = Some("运行状态未能保存；服务恢复后请重新查看。".into());
                    if !cancelled {
                        cancelled = true;
                        let _ = output.write_all(b"cancel\n").await;
                    }
                }
            }
            Some("failure") => {
                failure
                    .get_or_insert_with(|| packet["message"].as_str().unwrap_or(EXIT_ERROR).into());
            }
            Some("exit") => exited = packet["code"] == 0,
            _ => {}
        }
    }
    // The exit packet follows the worker's checkpoint and Docker cleanup.
    if let Some(failure) = failure {
        Err(failure)
    } else if exited || cancelled {
        Ok(())
    } else {
        Err(EXIT_ERROR.into())
    }
}

fn recover_tail(stored: &mut Run<'_>) -> Result<bool, ReadError> {
    use crate::record_file::page;
    let directory = stored.directory();
    let mut changed = false;
    let events = stored.run_mut()["events"].as_array_mut().unwrap();
    let mut sequence = events
        .last()
        .and_then(|event| event["sequence"].as_u64())
        .unwrap_or(0);
    while let Some(event) = identity::record(
        &directory
            .join("events")
            .join(format!("{}.json", sequence + 1)),
    )? {
        sequence += 1;
        events.push(event);
        if events.len() > EVENT_LIMIT as usize {
            events.remove(0);
        }
        changed = true;
    }
    let after = stored.run()["actions"]["count"].as_u64().unwrap_or(0);
    let (_, _, action) = page(&directory.join("actions"), u64::MAX, 0)?;
    if action > after {
        stored.run_mut()["actions"]["count"] = action.into();
        changed = true;
    }
    let after = stored.run()["solverAttempt"]["sequence"]
        .as_u64()
        .or_else(|| stored.record["observationSequence"].as_u64())
        .unwrap_or(0);
    let (_, _, sequence) = page(&directory.join("observations"), u64::MAX, 0)?;
    if sequence > after
        && let Some(frame) = identity::record(
            &directory
                .join("observations")
                .join(format!("{sequence}.json")),
        )?
    {
        let mut frames = super::run_observations::hydrate(&directory, vec![frame])?;
        changed |= stored.apply(json!({"type":"observation","observation":frames.remove(0)}))?;
    }
    Ok(changed)
}

pub(super) fn recover(root: &Path) -> Result<(), ReadError> {
    let _lock = run_share_lock::lock(root)?;
    let entries = |dir: &Path| match fs::read_dir(dir) {
        Ok(entries) => Ok(Some(entries)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    for owner in entries(&root.join("owners"))?.into_iter().flatten() {
        let owner = owner?;
        if !owner.file_type()?.is_dir() {
            continue;
        }
        let owner_name = owner.file_name();
        let Some(owner_name) = owner_name.to_str() else {
            continue;
        };
        for run in entries(&owner.path().join("runs"))?.into_iter().flatten() {
            let run = run?;
            if !run.file_type()?.is_dir() {
                continue;
            }
            let run_name = run.file_name();
            let Some(run_name) = run_name.to_str() else {
                continue;
            };
            let Some(record) = identity::record(&run.path().join("run.json"))? else {
                continue;
            };
            if record["nativeDispatch"] != true {
                continue;
            }
            let mut stored = Run::load(root, owner_name, run_name)?;
            let recovered = recover_tail(&mut stored)?;
            let run = stored.run_mut();
            let accepted = run["result"]["status"] == "evaluated_passed";
            if !run["result"].is_null()
                && (!terminal(run) || (run["phase"] == "interrupted" && accepted))
            {
                if run["phase"] == "interrupted" {
                    let fields = run.as_object_mut().unwrap();
                    for name in ["error", "failure", "finishedAt"] {
                        fields.shift_remove(name);
                    }
                }
                finish(run);
            } else if !terminal(run) {
                run["status"] = "error".into();
                run["phase"] = "interrupted".into();
                run["finishedAt"] = now().into();
                run["error"] = INTERRUPTED.into();
                run["failure"] = json!({"kind":"interrupted"});
                run.as_object_mut().unwrap().shift_remove("queue");
                event(run, "interrupted", INTERRUPTED, None);
            } else if !recovered {
                continue;
            }
            stored.save()?;
        }
    }
    Ok(())
}

mod catalog;

pub(super) async fn capture(
    app: Arc<App>,
    owner: String,
    id: String,
    helper: PathBuf,
    api_key: String,
) -> Result<(), ReadError> {
    use std::{process::Stdio, time::Duration};
    use tokio::{io::AsyncReadExt, process::Command};
    const UNREADY: ReadError = ReadError::Http(409, "运行环境未返回有效的归档检查点。");
    let receipt = tokio::time::timeout(Duration::from_secs(20), async {
        let mut child = Command::new(helper)
            .arg("command")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let request = json!({"id":id, "command":{"type":"capture"}});
        let payload = request.to_string() + "\n";
        stdin.write_all(payload.as_bytes()).await.ok()?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()?
            .take(32 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .ok()?;
        if bytes.len() > 32 * 1024 * 1024 || !child.wait().await.ok()?.success() {
            return None;
        }
        let mut packet: Value = serde_json::from_slice(&bytes).ok()?;
        (packet["kind"] == "value"
            && packet["value"]["id"] == "capture"
            && packet["value"]["status"] == "captured")
            .then(|| packet["value"].take())
    })
    .await
    .ok()
    .flatten()
    .ok_or(UNREADY)?;
    tokio::task::spawn_blocking(move || {
        let mut receipt = clean(receipt, &api_key)?;
        // The observation belongs to the captured attempt. Apply the transition
        // before its observation while both are protected from other writers.
        write(&app, &owner, &id, |stored| {
            let mut changed = false;
            for (field, kind) in [
                ("libraryRestart", "library_restart"),
                ("observation", "observation"),
                ("catalog", "catalog"),
            ] {
                if let Some(mut item) = receipt.as_object_mut().unwrap().shift_remove(field) {
                    let message = if field == "libraryRestart" {
                        item["type"] = kind.into();
                        item
                    } else {
                        json!({"type":kind, (field):item})
                    };
                    changed |= stored.apply(message)?;
                }
            }
            Ok(changed)
        })?;
        Ok(())
    })
    .await
    .map_err(io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::{super::run_lifecycle::persist_native_run, *};
    use crate::record_file::write_record;

    #[test]
    fn recovers_records_synced_before_the_summary() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let owner = identity::digest("session");
        let id = "proof-fixture";
        let directory = root.join("owners").join(&owner).join("runs").join(id);
        let accepted = json!({
            "id":id, "status":"running", "phase":"evaluated_passed",
            "result":{"status":"evaluated_passed"},
            "events":[{"sequence":1,"type":"queued"}]
        });
        let receipt = json!({"requestId":"client-request","digest":"fixture"});
        persist_native_run(root, "session", accepted, Some(receipt.clone())).unwrap();
        write_record(
            &directory.join("events/2.json"),
            &json!({"sequence":2,"type":"finished"}),
        )
        .unwrap();
        persist_run_action(root, "session", id, json!({"sequence":1,"type":"tool"})).unwrap();

        recover(root).unwrap();
        let stored = Run::load(root, &owner, id).unwrap();
        let run = stored.run();
        assert_eq!(run["status"], "completed");
        assert_eq!(run["phase"], "evaluated_passed");
        assert_eq!(run["events"].as_array().unwrap().len(), 2);
        assert_eq!(run["actions"]["count"], 1);
        assert_eq!(stored.record["creation"], receipt);
    }

    #[test]
    fn binds_late_observation_and_hides_its_key_in_a_cancelled_run() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let owner = identity::digest("session");
        let id = "proof-fixture";
        let detail = json!({
            "id":id, "status":"queued", "phase":"queued",
            "events":[{"sequence":1,"type":"queued"}]
        });
        persist_native_run(root, "session", detail, None).unwrap();
        let mut stored = Run::load(root, &owner, id).unwrap();
        *stored.run_mut() = cancel_run(stored.run().clone(), now(), EVENT_LIMIT)
            .unwrap()
            .unwrap();
        let key = "fixture-api-key";
        assert!(
            !stored
                .apply(json!({"type":"result", "result":{"status":"evaluated_passed"}}))
                .unwrap()
        );
        let observation = clean(
            json!({
                "type":"observation", "observation":{
                    "webRunId":id, "solverRunId":"fixture-worker", "sequence":1, "observedAt":now(),
                    "snapshot":{"runId":"fixture-worker"},"checks":[],
                    "sources":[{"source":format!("-- {key}")}]
                }
            }),
            key,
        )
        .unwrap();
        assert!(stored.apply(observation).unwrap());
        let directory = stored.directory();
        stored.save().unwrap();

        let stored = Run::load(root, &owner, id).unwrap();
        assert_eq!(stored.run()["status"], "cancelled");
        assert_eq!(stored.record["observationSequence"], 1);
        let summary = super::super::run_write::hydrate_run(&directory, &stored.record).unwrap();
        assert_eq!(
            summary["observation"]["sources"][0]["source"],
            "-- [REDACTED]"
        );
        assert!(summary["result"].is_null());
    }
}
