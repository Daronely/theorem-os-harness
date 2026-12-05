//! Durable workflow for planning, checking, proving, and publishing one dependency at a time.
mod proof;
use super::{build, edit, pool_operation, replay};
use crate::role_host::{RoleInput, RoleSession, cli_harness, prompt_with_input};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::auto::{self, planner};
use tokio::time::Instant;

type Result<T> = std::result::Result<T, String>;
const INSTRUCTIONS: &str = include_str!("planner.md");
const PROMPT: &str = "Choose one useful reusable dependency using the frozen INPUT.json. Write the complete decision to OUTPUT.json using OUTPUT.schema.json as directed by ROLE.md. State a tractable prerequisite with a concrete use, or submit decision none.";
const CONTINUE: &str = "Continue the same library-planning decision and write the complete OUTPUT.json now. Submit decision none if no useful dependency is clear.";

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn now() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn digest(value: &Value) -> String {
    hash(canonical_json(value))
}
fn mkdir(path: &Path) -> Result<()> {
    build::canonical(path).map_err(|e| e.to_string())?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
fn write_new(path: &Path, bytes: impl AsRef<[u8]>) -> Result<()> {
    mkdir(path.parent().ok_or("math_path_invalid")?)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o400)
        .open(path)
        .and_then(|mut file| file.write_all(bytes.as_ref()))
        .map_err(|e| e.to_string())
}
fn load(path: &Path, limit: u64) -> Result<Option<Value>> {
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let bytes = edit::read(path, limit).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| e.to_string())
}
fn clip(text: &str, limit: usize) -> String {
    let mut units = 0;
    text.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= limit
        })
        .collect()
}
fn feedback(heading: &str, problems: &[String]) -> String {
    let lines = problems
        .iter()
        .map(|p| format!("\n- {p}"))
        .collect::<String>();
    clip(&format!("{heading}{lines}"), 16_000)
}
fn rejected(problems: &[String]) -> String {
    feedback("The host rejected the module:", problems)
}
fn planner_usage(usage: &Value) -> Option<u64> {
    usage["totalTokens"].as_u64().or_else(|| {
        usage["inputTokens"]
            .as_u64()?
            .checked_add(usage["outputTokens"].as_u64()?)
    })
}

#[derive(Default)]
pub(super) struct Preset {
    pub(super) seen: Vec<Value>,
    pub(super) opened: Vec<String>,
}

struct Workflow<'a> {
    directory: &'a Path,
    root: &'a Path,
    lease: edit::Lease,
    request: Value,
    identity: String,
    state: Value,
    elapsed_before: u64,
    started: Instant,
    preset: Option<&'a mut Preset>,
}

pub(super) async fn run(
    root: &Path,
    directory: &Path,
    preset: Option<&mut Preset>,
) -> Result<Value> {
    let lease = edit::Lease::acquire(directory, "run.lock").map_err(|e| e.to_string())?;
    let verify = |file: &Path| build::verify_solver_manifest(file, root).map_err(|e| e.to_string());
    if let Some(summary) = auto::build::terminal(directory, &verify)? {
        return Ok(summary);
    }
    let request = auto::build::request(directory, &verify)?;
    let identity = digest(&request);
    let mut state = auto::build::state(directory)?.unwrap_or_else(|| {
        json!({
            "schema":"theorem-os.auto-library-state.v1", "requestDigest":identity,
            "status":"running", "modules":[], "sessions":[], "elapsedMs":0
        })
    });
    if state["requestDigest"] != identity {
        return Err("auto_library_resume_identity_changed".into());
    }
    if preset.is_none() && !super::supports_runtime(&request) {
        return Err("This automatic library configuration needs its historical packaged runtime. The Rust CLI supports Codex or sealed Responses CLI planning with an independent Codex prover or team.".into());
    }
    let elapsed_before = number(&state["elapsedMs"]).saturating_add(
        state["activeSince"]
            .as_u64()
            .map_or(0, |since| now().saturating_sub(since)),
    );
    state.as_object_mut().unwrap().remove("error");
    state["status"] = "running".into();
    for session in state["sessions"].as_array_mut().unwrap() {
        let accounting = &mut session["usageAccounting"];
        if accounting["pending"] == true {
            accounting["pending"] = false.into();
            accounting["incomplete"] = true.into();
            session["status"] = "interrupted".into();
        }
    }
    let mut job = Workflow {
        directory,
        root,
        lease,
        request,
        identity,
        state,
        elapsed_before,
        started: Instant::now(),
        preset,
    };
    job.save(true)?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|e| e.to_string())?;
    let outcome = tokio::select! {
        result = job.execute() => result,
        result = tokio::signal::ctrl_c() => {
            result.map_err(|e| e.to_string())?;
            Err("auto_library_interrupted".into())
        }
        _ = terminate.recv() => Err("auto_library_interrupted".into()),
    };
    if let Err(reason) = outcome {
        let status = if matches!(
            reason.as_str(),
            "auto_library_time_limit"
                | "auto_library_token_limit"
                | "auto_library_usage_unavailable"
        ) {
            if job.published() {
                "built"
            } else {
                "exhausted"
            }
        } else {
            "stopped"
        };
        job.state["status"] = status.into();
        job.state["error"] = clip(&reason, 16_000).into();
    }
    job.save(false)?;
    Ok(auto::build::summary(directory, &job.state))
}

impl Workflow<'_> {
    fn elapsed(&self) -> u64 {
        self.elapsed_before
            .saturating_add(self.started.elapsed().as_millis() as u64)
    }

    fn save(&mut self, active: bool) -> Result<()> {
        self.state["elapsedMs"] = self.elapsed().into();
        if active {
            self.state["activeSince"] = now().into();
        } else {
            self.state.as_object_mut().unwrap().remove("activeSince");
        }
        crate::startup::write(
            &self.directory.join("state.json"),
            &self.state,
            0o600,
            &self.lease,
        )
        .map_err(|e| e.to_string())
    }

    fn published(&self) -> bool {
        array(&self.state["modules"])
            .iter()
            .any(|module| module.get("published").is_some())
    }

    fn operation(&self, operation: &str, mut input: Value) -> Result<Value> {
        input["requestDigest"] = self.identity.clone().into();
        match operation {
            "taken" | "reserve" | "publish" => pool_operation(operation, self.directory, &input),
            _ => auto::build::operation(operation, self.directory, input),
        }
    }

    fn spent_tokens(&self) -> Option<f64> {
        let summary = auto::build::summary(self.directory, &self.state);
        summary["plannerTokens"]
            .as_f64()
            .zip(summary["proverTokens"].as_f64())
            .map(|(plan, proof)| plan + proof)
    }

    fn admission(&self) -> Result<Value> {
        self.operation("admit", json!({
            "elapsedMs":self.elapsed(), "used":self.spent_tokens(),
            "maxRunSeconds":self.request["maxRunSeconds"], "maxTotalTokens":self.request["maxTotalTokens"],
            "proverSeconds":self.request["prover"]["maxRunSeconds"], "proverTokens":self.request["prover"]["maxTotalTokens"]
        }))
    }

    fn limits(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        match self.admission()?["reason"].as_str() {
            Some(reason) => Err(reason.to_owned()),
            None => Ok(()),
        }
    }

    fn pinned(&self, round: &Value) -> Value {
        let mut input = json!({"pool":round["pool"]});
        if let Some(digests) = round.get("poolDigests") {
            input["poolDigests"] = digests.clone();
        }
        input
    }

    fn pack(&self, round: &Value) -> Result<Value> {
        Ok(self.operation("snapshot", self.pinned(round))?["pack"].clone())
    }

    fn round(&self, m: usize, r: usize) -> &Value {
        &self.state["modules"][m]["rounds"][r]
    }

    fn update(&mut self, m: usize, r: usize, apply: impl FnOnce(&mut Value)) -> Result<()> {
        apply(&mut self.state["modules"][m]["rounds"][r]);
        self.save(true)
    }

    fn finish(
        &mut self,
        m: usize,
        r: usize,
        outcome: &str,
        feedback: Option<String>,
    ) -> Result<()> {
        self.update(m, r, |round| {
            round["phase"] = "done".into();
            round["outcome"] = outcome.into();
            if let Some(text) = feedback {
                round["feedback"] = text.into();
            }
        })
    }

    fn round_directory(&self, m: usize, r: usize) -> PathBuf {
        self.directory
            .join("modules")
            .join(m.to_string())
            .join(format!("round-{}", r + 1))
    }

    async fn execute(&mut self) -> Result<()> {
        for module in array(&self.state["modules"]) {
            for round in array(&module["rounds"]) {
                self.pack(round)?;
            }
        }
        loop {
            let modules = array(&self.state["modules"]);
            let m = modules.len().saturating_sub(1);
            let module = modules.last().unwrap_or(&Value::Null);
            let rounds = array(&module["rounds"]);
            let r = rounds.len().saturating_sub(1);
            let round = rounds.last().unwrap_or(&Value::Null);
            let next = self.operation("next", json!({
                "modules":modules.len(), "maxModules":self.request["maxModules"], "status":module["status"],
                "rounds":rounds.len(), "maxRounds":self.request["maxRounds"],
                "phase":round["phase"], "outcome":round["outcome"], "published":self.published()
            }))?;
            match string(&next["action"]) {
                "finish" => {
                    self.state["status"] = next["status"].clone();
                    return Ok(());
                }
                "module" => {
                    self.limits()?;
                    let new = json!({"index":modules.len(),"status":"open","openedAtMs":self.elapsed(),"rounds":[]});
                    self.state["modules"].as_array_mut().unwrap().push(new);
                    self.save(true)?;
                }
                "close" => {
                    self.state["modules"][m]["status"] = next["status"].clone();
                    self.save(true)?;
                }
                "round" => {
                    self.limits()?;
                    let mut snapshot = self.operation("snapshot", json!({}))?;
                    snapshot["round"] = (rounds.len() + 1).into();
                    snapshot["phase"] = "plan".into();
                    snapshot["taken"] = self.operation("taken", json!({}))?;
                    self.state["modules"][m]["rounds"]
                        .as_array_mut()
                        .unwrap()
                        .push(snapshot);
                    self.save(true)?;
                }
                "execute" => {
                    let pack = self.pack(round)?;
                    match string(&next["phase"]) {
                        "plan" => self.plan(m, r, &pack).await?,
                        "check" => self.check(m, r, &pack).await?,
                        "prove" => self.prove(m, r).await?,
                        "extract" => self.extract(m, r, &pack).await?,
                        "verify" => self.verify(m, r, &pack).await?,
                        "publish" => self.publish(m, r)?,
                        _ => return Err("auto_library_round_phase_invalid".into()),
                    }
                }
                _ => return Err("auto_library_transition_invalid".into()),
            }
        }
    }

    async fn plan(&mut self, m: usize, r: usize, pack: &Value) -> Result<()> {
        self.limits()?;
        let round = self.round(m, r);
        let previous = r
            .checked_sub(1)
            .map(|i| self.round(m, i))
            .unwrap_or(&Value::Null);
        let mut data = json!({
            "challengeId":self.request["challengeId"], "challenge":self.request["challengeSource"],
            "task":self.request["task"], "environment":self.request["environment"], "taken":round["taken"],
            "module":m, "round":r+1, "maxRounds":self.request["maxRounds"], "feedback":previous["feedback"],
            "modules":array(&pack["modules"])
        });
        if let Some(plan) = previous.get("plan") {
            data["previous"] = Value::Object(
                [
                    "name",
                    "summary",
                    "lean",
                    "target",
                    "application",
                    "remaining",
                ]
                .into_iter()
                .map(|key| (key.to_owned(), plan[key].clone()))
                .collect(),
            );
        }
        for key in ["definitionTargets", "demand"] {
            if let Some(value) = self.request.get(key) {
                data[key] = value.clone();
            }
        }
        let input = planner::input(&data.to_string())?;
        if input.is_null() {
            return Err("auto_library_planner_input_invalid".into());
        }
        let output = self.planner(m, r, &input, pack).await?;
        let (plan, problems) = if let Some(output) = output {
            planner::validate(&output, &input, &self.request["definitionTargets"])
        } else {
            (
                None,
                vec!["the planner wrote no readable OUTPUT.json".into()],
            )
        };
        if let Some(plan) = plan {
            self.update(m, r, |round| round["plan"] = plan)?;
        }
        if !problems.is_empty() {
            return self.finish(m, r, "rejected", Some(rejected(&problems)));
        }
        let plan = &self.round(m, r)["plan"];
        if plan["decision"] == "none" {
            return self.finish(m, r, "none", None);
        }
        let name = string(&plan["name"]).to_owned();
        if self.operation("reserve", json!({"name":name}))? != true {
            return self.finish(
                m,
                r,
                "rejected",
                Some(rejected(&[format!(
                    "name {name} was taken by another build; choose another"
                )])),
            );
        }
        self.update(m, r, |round| {
            round["phase"] = "check".into();
            round["name"] = name.into();
        })
    }

    async fn planner(
        &mut self,
        m: usize,
        r: usize,
        input: &Value,
        pack: &Value,
    ) -> Result<Option<Value>> {
        let sessions = array(&self.state["sessions"]);
        let same_round = |s: &&Value| s["module"] == m && s["round"] == r + 1;
        let past = sessions.iter().filter(same_round);
        if let Some(done) = past.clone().rev().find(|s| {
            s["inputDigest"] == input["inputDigest"]
                && s["outputDigest"].is_string()
                && s["turnId"].is_string()
                && matches!(s["status"].as_str(), Some("completed" | "submitted"))
        }) {
            let output = load(
                &self
                    .directory
                    .join(string(&done["workspace"]))
                    .join("OUTPUT.json"),
                1 << 20,
            )?
            .ok_or("auto_library_checkpoint_changed")?;
            if done["outputDigest"] != digest(&output) {
                return Err("auto_library_checkpoint_changed".into());
            }
            return Ok(Some(output));
        }
        let attempt = past.count() + 1;
        let base = self.round_directory(m, r);
        mkdir(&base)?;
        let dir = tempfile::Builder::new()
            .prefix(&format!("plan-{attempt}-"))
            .tempdir_in(base)
            .map_err(|e| e.to_string())?
            .keep();
        let input_text = canonical_json(input);
        let schema: Value = serde_json::from_str(include_str!("plan.schema.json")).unwrap();
        write_new(&dir.join("INPUT.json"), &input_text)?;
        write_new(&dir.join("ROLE.md"), INSTRUCTIONS)?;
        write_new(&dir.join("OUTPUT.schema.json"), canonical_json(&schema))?;
        mkdir(&dir.join("library"))?;
        for item in array(&pack["modules"]) {
            write_new(
                &dir.join("library").join(string(&item["file"])),
                string(&item["source"]),
            )?;
        }
        let s = sessions.len();
        let relative = dir
            .strip_prefix(self.directory)
            .map_err(|e| e.to_string())?;
        let entry = json!({
            "module":m, "round":r+1, "attempt":attempt, "status":"opening",
            "inputDigest":input["inputDigest"], "workspace":relative,
            "model":self.request["planner"]["model"], "effort":self.request["planner"]["effort"],
            "turns":0, "usage":{}, "usageAccounting":{"startedTurns":0,"reportedTurns":0,"pending":false,"incomplete":false}
        });
        self.state["sessions"].as_array_mut().unwrap().push(entry);
        self.save(true)?;
        let result = if self.preset.is_none() && cli_harness::selected(&self.request["planner"]) {
            self.plan_with_cli(s, &input_text, &dir).await
        } else {
            self.planner_turns(s, input, &input_text, &dir).await
        };
        let record = &mut self.state["sessions"][s];
        if matches!(record["status"].as_str(), Some("opening" | "running")) {
            record["status"] = "failed".into();
        }
        record["usageAccounting"]["pending"] = false.into();
        record["usageAccounting"]["incomplete"] = (record["usageAccounting"]["startedTurns"]
            != record["usageAccounting"]["reportedTurns"])
            .into();
        if let Ok(Some(output)) = &result {
            record["outputDigest"] = digest(output).into();
        }
        self.save(true)?;
        result
    }

    fn deadline(&self) -> Instant {
        let local = number(&self.request["plannerTurnSeconds"]);
        let total = number(&self.request["maxRunSeconds"]);
        // Tokio needs a concrete deadline. Use a distant horizon for an unlimited build.
        let unlimited = 100 * 365 * 24 * 3600;
        let turn = Duration::from_secs(if local == 0 {
            unlimited
        } else {
            local.min(unlimited)
        });
        let remaining = if total == 0 {
            turn
        } else {
            Duration::from_millis(
                total
                    .saturating_mul(1000)
                    .saturating_sub(self.elapsed())
                    .max(1),
            )
        };
        Instant::now() + turn.min(remaining)
    }

    async fn plan_with_cli(
        &mut self,
        index: usize,
        input_text: &str,
        workspace: &Path,
    ) -> Result<Option<Value>> {
        self.limits()?;
        let max = number(&self.request["maxTotalTokens"]);
        let remaining = (max != 0)
            .then(|| max.saturating_sub(self.spent_tokens().unwrap_or(max as f64) as u64));
        let role = self.request["planner"].clone();
        let environment = string(&self.request["environment"]).to_owned();
        let input = RoleInput {
            role: &role,
            workspace,
            environment: &environment,
            instructions: INSTRUCTIONS,
            prompt: PROMPT,
            output_schema: None,
            deadline: self.deadline(),
        };
        let (_keep_open, cancel) = tokio::sync::watch::channel(false);
        let reply = cli_harness::run(input, remaining, cancel, |event, data| {
            let record = &mut self.state["sessions"][index];
            match event {
                "turn/acknowledged" => {
                    record["threadId"] = data["threadId"].clone();
                    record["turnId"] = data["turnId"].clone();
                    record["turns"] = 1.into();
                    record["status"] = "running".into();
                    record["usageAccounting"]["startedTurns"] = 1.into();
                    record["usageAccounting"]["pending"] = true.into();
                }
                "relay/settled" => {
                    if planner_usage(&data["usage"]).is_some() {
                        record["usage"] = data["usage"].clone();
                        if data["accounting"]["incomplete"] == false {
                            record["usageAccounting"]["reportedTurns"] = 1.into();
                        }
                    }
                    record["usageAccounting"]["pending"] = false.into();
                }
                _ => return Ok(()),
            }
            self.save(true)
        })
        .await?;
        self.state["sessions"][index]["status"] = reply.status.into();
        planner_output(workspace, input_text)
    }

    async fn planner_turns(
        &mut self,
        s: usize,
        input: &Value,
        input_text: &str,
        workspace: &Path,
    ) -> Result<Option<Value>> {
        let role = self.request["planner"].clone();
        let environment = string(&self.request["environment"]);
        let prompt = prompt_with_input(PROMPT, input_text);
        let mut session = if let Some(preset) = self.preset.as_mut() {
            let thread = format!("preset-planner-{}", preset.opened.len() + 1);
            preset.opened.push(thread.clone());
            self.state["sessions"][s]["threadId"] = thread.into();
            None
        } else {
            Some(
                RoleSession::open(RoleInput {
                    role: &role,
                    workspace,
                    environment,
                    instructions: INSTRUCTIONS,
                    prompt: &prompt,
                    output_schema: None,
                    deadline: self.deadline(),
                })
                .await?,
            )
        };
        let result = async {
            let mut last = String::new();
            for turn in 0..3 {
                self.limits()?;
                let record = &mut self.state["sessions"][s];
                record["usageAccounting"]["startedTurns"] = (turn + 1).into();
                record["usageAccounting"]["pending"] = true.into();
                record["status"] = "running".into();
                self.save(true)?;
                let (status, thread, turn_id, usage) = if let Some(preset) = self.preset.as_mut() {
                    let library = array(&input["library"]).iter().map(|v| v["module"].clone()).collect::<Vec<_>>();
                    let theorems = array(&input["library"]).iter().flat_map(|v| array(&v["theorems"]).iter().cloned()).collect::<Vec<_>>();
                    preset.seen.push(json!({"module":input["module"], "round":input["round"],
                        "feedback":input["feedback"], "library":library, "autoTheorems":theorems, "taken":input["takenNames"]}));
                    let output = replay::plan(&json!({"input":input, "turn":preset.seen.len()}))?;
                    let status = if output.is_null() {
                        "checkpoint"
                    } else {
                        write_new(&workspace.join("OUTPUT.json"), canonical_json(&output))?;
                        "completed"
                    };
                    (status.to_owned(), preset.opened.last().unwrap().clone(),
                        format!("preset-plan-{}", preset.seen.len()),
                        Some(json!({"inputTokens":0,"outputTokens":0,"totalTokens":0})))
                } else {
                    let deadline = self.deadline();
                    let reply = session.as_mut().unwrap().turn(
                        if turn == 0 { &prompt } else { CONTINUE }, None, deadline,
                        |method, notification| {
                            if method == "turn/acknowledged" {
                                if let Some(turn_id) = notification["turnId"].as_str() {
                                    let record = &mut self.state["sessions"][s];
                                    record["turnId"] = turn_id.into();
                                    record["turns"] = (turn + 1).into();
                                    self.save(true)?;
                                }
                            } else if method == "thread/tokenUsage/updated" {
                                let usage = &notification["tokenUsage"]["total"];
                                if planner_usage(usage).is_some() {
                                    let record = &mut self.state["sessions"][s];
                                    record["usage"] = usage.clone();
                                    self.save(true)?;
                                }
                            }
                            Ok(())
                        }
                    ).await?;
                    (reply.status, reply.thread_id, reply.turn_id, reply.usage)
                };
                let record = &mut self.state["sessions"][s];
                record["threadId"] = thread.into();
                if !turn_id.is_empty() {
                    record["turnId"] = turn_id.into();
                    record["turns"] = (turn + 1).into();
                }
                record["status"] = status.clone().into();
                if let Some(usage) = usage.filter(|usage| planner_usage(usage).is_some()) {
                    // Codex reports totals for the thread. They already include its earlier turns.
                    record["usage"] = usage;
                    let reported = number(&record["usageAccounting"]["reportedTurns"]);
                    record["usageAccounting"]["reportedTurns"] = (reported + 1).into();
                }
                record["usageAccounting"]["pending"] = false.into();
                self.save(true)?;
                last = status;
                if last != "checkpoint" {
                    break;
                }
            }
            if !matches!(last.as_str(), "completed" | "submitted") {
                return Err(format!("auto_library_planner_incomplete:{last}"));
            }
            planner_output(workspace, input_text)
        }.await;
        if let Some(mut session) = session {
            let stopped = session.stop();
            if result.is_ok() {
                stopped?;
            }
        }
        result
    }
}

fn planner_output(workspace: &Path, input: &str) -> Result<Option<Value>> {
    if edit::read(&workspace.join("INPUT.json"), 8_000_000).map_err(|error| error.to_string())?
        != input.as_bytes()
    {
        return Err("auto_library_planner_input_changed".into());
    }
    Ok(load(&workspace.join("OUTPUT.json"), 1 << 20).unwrap_or(None))
}
