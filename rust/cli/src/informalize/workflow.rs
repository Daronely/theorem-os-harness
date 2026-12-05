//! Resume a proof explanation from frozen source, outline and independent review checkpoints.
use super::{Result, arr, extraction, mkdir, read_artifact, read_json, resume, text, uuid};
use crate::{
    edit::Lease,
    formalize,
    role_host::{self, cli_harness},
};
use serde_json::{Value, json};
use std::{path::Path, sync::LazyLock, time::Duration};
use theoremos_lean::{
    configuration::canonical_json, environment, image::hash, worker::Cancellation,
};
use theoremos_library::{
    formal_eval::frozen,
    formalization::run::{config_digest, observation},
    informalization::{self, evidence, roles},
    io,
};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::watch,
    time::Instant,
};

static CONTRACTS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("role-contracts.json")).unwrap());
static DELIVERY: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../../resources/workflow-output.json")).unwrap()
});
const PROMPT: &str = "Follow the complete role protocol in the developer instructions. Read OUTPUT.schema.json and INPUT.json, write OUTPUT.json atomically using that contract, then stop. ROLE.md is the same protocol and need not be reread.";

fn digest(value: &Value) -> String {
    hash(canonical_json(value))
}
fn integer(value: &Value) -> u64 {
    value.as_f64().unwrap_or(0.) as u64
}
fn remove(value: &mut Value, fields: &[&str]) {
    for field in fields {
        value.as_object_mut().unwrap().shift_remove(*field);
    }
}
fn deadline(start: Instant, seconds: u64, elapsed_ms: u64) -> Instant {
    // Keep an unbounded or unusually large duration representable by monotonic time.
    let ms = if seconds == 0 {
        u64::MAX
    } else {
        seconds.saturating_mul(1000).saturating_sub(elapsed_ms)
    };
    start + Duration::from_millis(ms)
}
fn clipped(message: &str) -> String {
    let mut chars = message.chars();
    let mut clipped: String = chars.by_ref().take(16_000).collect();
    if chars.next().is_some() {
        clipped.push('…');
    }
    clipped
}

struct Contract<'a> {
    instructions: String,
    schema: &'a Value,
    native: bool,
    prompt: String,
}
impl Contract<'_> {
    fn load(request: &Value, role: &Value, name: &str) -> Result<Self> {
        let alignment = text(&request["alignment"]);
        let policy = text(&request["explanationPolicy"]);
        let outline = text(&request["outlinePolicy"]);
        let codex = role
            .get("agentHarness")
            .is_none_or(|harness| harness["id"] == "codex");
        let config = Path::new(text(&role["profile"])).join("config.toml");
        let provider = if codex && config.try_exists().map_err(|e| e.to_string())? {
            let config: toml::Table =
                toml::from_str(&io::text(&config, 2_000_000)?).map_err(|e| e.to_string())?;
            config
                .get("model_provider")
                .and_then(toml::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        } else {
            String::new()
        };
        let native = request["outputDelivery"] == "native-schema"
            && codex
            && !matches!(provider.as_str(), "deepseek" | "westlake");
        let contract = CONTRACTS["contracts"]
            .get(format!("{name}:{alignment}:{policy}:{outline}"))
            .ok_or("informalization_role_contract_missing")?;
        let schema = CONTRACTS["schemas"]
            .get(text(&contract["schema"]))
            .ok_or("informalization_role_contract_missing")?;
        let instructions = arr(&contract["lines"])
            .iter()
            .map(|i| text(&CONTRACTS["lines"][integer(i) as usize]))
            .collect::<Vec<_>>()
            .join("\n");
        let output_text = text(&DELIVERY["nativeDelivery"]);
        let apply = |body: &str| {
            if native {
                format!("{output_text}\n\n{body}")
            } else {
                body.to_owned()
            }
        };
        Ok(Self {
            instructions: apply(&instructions),
            schema,
            native,
            prompt: apply(PROMPT),
        })
    }
}

struct Slot<'a> {
    index: usize,
    round: u64,
    attempt: usize,
    auditor: Option<&'a str>,
}
impl Slot<'_> {
    fn role(&self) -> &str {
        if self.auditor.is_some() {
            "audit"
        } else {
            "write"
        }
    }
    fn matches(&self, record: &Value, input: &Value) -> bool {
        record["role"] == self.role()
            && record["batch"] == self.index
            && record["round"] == self.round
            && record["attempt"] == self.attempt
            && record["auditorId"].as_str() == self.auditor
            && record["inputDigest"] == input["inputDigest"]
    }
}

struct Job<'a> {
    dir: &'a Path,
    request: &'a Value,
    sources: &'a Value,
    state: Value,
    lease: Lease,
    env: environment::Env,
    cancel: watch::Receiver<bool>,
    started: Instant,
    elapsed_before: u64,
    deadline: Instant,
    web: Option<WebExecution<'a>>,
}

pub(super) struct WebExecution<'a> {
    pub gateway: &'a role_host::Gateway,
    pub environment: &'a environment::Env,
    pub progress: &'a dyn Fn(&str, &Value),
}

impl Job<'_> {
    fn report(&self, phase: &str) {
        if let Some(web) = &self.web {
            (web.progress)(phase, &self.state);
        }
    }
    fn running(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        if *self.cancel.borrow() {
            return Err("This operation was aborted".into());
        }
        if Instant::now() >= self.deadline {
            return Err("informalization_time_limit".into());
        }
        Ok(())
    }
    fn save(&mut self, active: bool) -> Result<()> {
        self.state["elapsedMs"] = self
            .elapsed_before
            .saturating_add(self.started.elapsed().as_millis() as u64)
            .into();
        if active {
            self.state["activeSince"] = formalize::resume::now().into();
        } else {
            remove(&mut self.state, &["activeSince"]);
        }
        crate::startup::write(
            &self.dir.join("state.json"),
            &self.state,
            0o600,
            &self.lease,
        )
        .map_err(|e| e.to_string())
    }
    fn check_profile(&self) -> Result<()> {
        if self.state["profileDigest"] != resume::profile_digest(self.request)? {
            return Err("informalization_profile_changed_during_run".into());
        }
        Ok(())
    }
    fn outline_file(&self, path: &Value) -> Result<Value> {
        let file = io::resolve(&self.dir.join(text(&path["file"])))?;
        if !file.starts_with(self.dir) || file == self.dir {
            return Err("informalization_checkpoint_changed:outline".into());
        }
        let outline = informalization::validate_outline(&read_json(&file, 64_000_000)?)?;
        if path["digest"] != digest(&outline) {
            return Err("informalization_checkpoint_changed:outline".into());
        }
        Ok(outline)
    }
    async fn outline(&mut self) -> Result<Value> {
        if let Some(path) = self.state.get("outline") {
            return self
                .outline_file(path)
                .map_err(|_| "informalization_checkpoint_changed:outline".into());
        }
        let dir = self.dir.join(format!("extraction-{}", uuid()?));
        self.report("extracting");
        let limit = self.deadline.min(deadline(
            Instant::now(),
            integer(&self.request["maxCompileSeconds"]),
            0,
        ));
        let outline = extraction::extract(
            &dir,
            self.request,
            self.sources,
            self.env.clone(),
            limit,
            Cancellation::new(self.cancel.clone()),
        )
        .await?;
        let outline = informalization::validate_outline(&outline)?;
        self.running()?;
        crate::startup::write(&self.dir.join("outline.json"), &outline, 0o400, &self.lease)
            .map_err(|e| e.to_string())?;
        self.state["outline"] = json!({"file":"outline.json", "digest":digest(&outline)});
        self.save(true)?;
        Ok(outline)
    }
    fn batch_state(&mut self, batches: &[Value]) -> Result<()> {
        if arr(&self.state["batches"]).is_empty() {
            self.state["batches"] = batches
                .iter()
                .map(|batch| {
                    json!({
                        "index":batch["index"], "status":"pending", "rounds":0, "open":false,
                        "declarations":batch["declarations"],
                    })
                })
                .collect();
            self.save(true)?;
        }
        if !arr(&self.state["batches"])
            .iter()
            .map(|b| (&b["index"], &b["declarations"]))
            .eq(batches.iter().map(|b| (&b["index"], &b["declarations"])))
        {
            return Err("informalization_checkpoint_changed:batches".into());
        }
        Ok(())
    }
    async fn run_batches(&mut self) -> Result<()> {
        self.running()?;
        let outline = self.outline().await?;
        let sizes: Vec<_> = arr(&outline["units"])
            .iter()
            .map(|u| (text(&u["name"]).to_owned(), text(&u["source"]).len()))
            .collect();
        let batches = roles::batches(
            &sizes,
            integer(&self.request["batching"]["maxUnits"]) as usize,
            integer(&self.request["batching"]["maxSourceBytes"]) as usize,
        );
        self.batch_state(arr(&batches))?;
        self.report("");
        let mut accepted = Vec::new();
        for (index, batch) in arr(&batches).iter().enumerate() {
            while self.state["batches"][index]["status"] != "approved" {
                self.running()?;
                if self.state["batches"][index]["open"] != true {
                    let record = &mut self.state["batches"][index];
                    let limit = integer(&self.request["maxRoundsPerBatch"]);
                    let rounds = integer(&record["rounds"]);
                    if limit != 0 && rounds >= limit {
                        let declarations = arr(&batch["declarations"])
                            .iter()
                            .map(text)
                            .collect::<Vec<_>>()
                            .join(", ");
                        let feedback = text(&record["feedback"])
                            .chars()
                            .take(8000)
                            .collect::<String>();
                        let error = format!(
                            "informalization_rounds_exhausted: batch {}/{} ({declarations})",
                            index + 1,
                            batch["count"]
                        );
                        self.state["status"] = "exhausted".into();
                        self.state["error"] = if feedback.is_empty() {
                            error
                        } else {
                            format!("{error}\n{feedback}")
                        }
                        .into();
                        return Ok(());
                    }
                    record["rounds"] = (rounds + 1).into();
                    record["open"] = true.into();
                    self.save(true)?;
                }
                let record = &self.state["batches"][index];
                let round = integer(&record["rounds"]);
                let input =
                    evidence::writer_input(self.request, &outline, batch, &accepted, record)?;
                let written = self
                    .dispatch(
                        Slot {
                            index,
                            round,
                            attempt: 1,
                            auditor: None,
                        },
                        &input,
                    )
                    .await?;
                let writer = written
                    .as_ref()
                    .and_then(|v| evidence::parse_role_output("write", self.request, v));
                let problems = if let Some(writer) = writer.as_ref() {
                    evidence::writer_submission_rejections(&input, writer)
                } else {
                    vec![if written.is_some() {
                        "OUTPUT.json did not satisfy OUTPUT.schema.json".into()
                    } else {
                        "OUTPUT.json was not written as complete JSON".into()
                    }]
                };
                if !problems.is_empty() {
                    let feedback = format!(
                        "The host rejected OUTPUT.json. Fix every item and write the complete output again:\n{}",
                        problems.join("\n")
                    );
                    self.revise(
                        index,
                        &feedback,
                        writer.filter(|output| output["inputDigest"] == input["inputDigest"]),
                    )?;
                    continue;
                }
                let writer = writer.unwrap();
                let audit =
                    evidence::audit_input(self.request, &outline, batch, &accepted, &writer)?;
                let mut audits = Vec::new();
                for auditor in arr(&self.request["auditors"]) {
                    let id = text(&auditor["id"]);
                    let mut completed = None;
                    for attempt in 1..=3 {
                        let reply = self
                            .dispatch(
                                Slot {
                                    index,
                                    round,
                                    attempt,
                                    auditor: Some(id),
                                },
                                &audit,
                            )
                            .await?;
                        if let Some(reply) = reply
                            .and_then(|v| evidence::parse_role_output("audit", self.request, &v))
                            && roles::audit_rejections(&audit, &reply).is_empty()
                        {
                            completed = Some(reply);
                            break;
                        }
                    }
                    let output = completed.ok_or_else(|| {
                        format!(
                            "informalization_audit_invalid: {id} wrote no valid audit in 3 attempts"
                        )
                    })?;
                    audits.push(json!({"auditorId":id, "output":output}));
                }
                if audits.iter().all(|item| roles::approved(&item["output"])) {
                    let record = &mut self.state["batches"][index];
                    record["status"] = "approved".into();
                    record["open"] = false.into();
                    remove(record, &["feedback", "previous"]);
                    record["accepted"] = json!({"writer":writer, "writerInputDigest":input["inputDigest"], "audits":audits});
                    self.save(true)?;
                    self.report("");
                } else {
                    let feedback = format!(
                        "Independent auditors did not approve this explanation. Check each finding against the Lean source and revise:\n{}",
                        roles::audit_feedback(&audits).join("\n")
                    );
                    self.revise(index, &feedback, Some(writer))?;
                }
            }
            accepted.extend_from_slice(arr(
                &self.state["batches"][index]["accepted"]["writer"]["sections"],
            ));
        }
        self.running()?;
        self.report("finishing");
        evidence::publish_reviewed(self.dir, self.request, &self.state, || {
            self.lease.held().map_err(|e| e.to_string())
        })?;
        self.state["status"] = "approved".into();
        remove(&mut self.state, &["error"]);
        Ok(())
    }
    fn revise(&mut self, index: usize, feedback: &str, writer: Option<Value>) -> Result<()> {
        let record = &mut self.state["batches"][index];
        record["feedback"] = clipped(feedback).into();
        record["open"] = false.into();
        if let Some(writer) = writer {
            record["previous"] = writer;
        }
        self.save(true)
    }
    async fn dispatch(&mut self, slot: Slot<'_>, input: &Value) -> Result<Option<Value>> {
        for attempt in 1..=3 {
            match self.dispatch_once(&slot, input).await {
                Err(error) if retryable(&error) => {
                    if attempt == 3 {
                        return Err("informalization_role_retries_exhausted".into());
                    }
                    self.running()?;
                    self.state["error"] = clipped(&error).into();
                    self.save(true)?;
                    self.report("retrying");
                    tokio::time::sleep_until(
                        self.deadline
                            .min(Instant::now() + Duration::from_millis(600 * attempt)),
                    )
                    .await;
                }
                result => return result,
            }
        }
        unreachable!()
    }
    async fn dispatch_once(&mut self, slot: &Slot<'_>, input: &Value) -> Result<Option<Value>> {
        self.running()?;
        self.check_profile()?;
        let role = match slot.auditor {
            Some(id) => arr(&self.request["auditors"])
                .iter()
                .find(|a| a["id"] == id)
                .unwrap(),
            None => &self.request["writer"],
        };
        let contract = Contract::load(self.request, role, slot.role())?;
        let input_text = canonical_json(input);
        if input_text.len() > 8_000_000 {
            return Err("informalization_role_input_too_large".into());
        }
        let schema = canonical_json(contract.schema);
        let binding = json!({"roleInstructionsSha256":hash(&contract.instructions), "outputSchemaSha256":hash(&schema)});
        let cfg = config_digest(role);
        if let Some(saved) = arr(&self.state["sessions"]).iter().rev().find(|record| {
            slot.matches(record, input)
                && record.get("outputDigest").is_some()
                && record.get("turnId").is_some()
                && matches!(text(&record["status"]), "completed" | "submitted")
        }) {
            let load = || -> Result<Value> {
                let workspace = io::resolve(&self.dir.join(text(&saved["workspace"])))?;
                if !workspace.starts_with(self.dir)
                    || workspace == self.dir
                    || saved["configurationDigest"] != cfg
                    || saved["roleContract"] != binding
                {
                    return Err("identity".into());
                }
                check_contract(&workspace, &input_text, &contract.instructions, &schema)?;
                let output = read_json(&workspace.join("OUTPUT.json"), 4_000_000)?;
                if saved["outputDigest"] != digest(&output) {
                    return Err("output".into());
                }
                Ok(output)
            };
            return load()
                .map(Some)
                .map_err(|_| format!("informalization_checkpoint_changed:{}", slot.role()));
        }
        let budget = resume::token_budget(self.request, &self.state);
        if let Some(reason) = budget["reason"].as_str() {
            return Err(reason.into());
        }
        let name = slot.auditor.map_or_else(
            || "write".to_owned(),
            |id| format!("audit-{id}-{}", slot.attempt),
        );
        let round = format!("batches/{}/round-{}", slot.index, slot.round);
        let mut relative = format!("{round}/{name}");
        if self
            .dir
            .join(&relative)
            .try_exists()
            .map_err(|e| e.to_string())?
            || arr(&self.state["sessions"])
                .iter()
                .any(|r| r["workspace"] == relative)
        {
            relative = format!("{round}/retry-{}/{name}", uuid()?);
        }
        let workspace = self.dir.join(&relative);
        mkdir(&workspace)?;
        frozen(&workspace.join("INPUT.json"), &input_text)?;
        frozen(&workspace.join("ROLE.md"), &contract.instructions)?;
        frozen(&workspace.join("OUTPUT.schema.json"), &schema)?;
        for source in arr(self.sources) {
            let path = workspace.join("proof").join(text(&source["file"]));
            mkdir(path.parent().unwrap())?;
            frozen(&path, text(&source["text"]))?;
        }
        let records = self.state["sessions"].as_array_mut().unwrap();
        let index = records.len();
        let mut record = json!({
            "role":slot.role(), "batch":slot.index, "round":slot.round, "attempt":slot.attempt,
            "status":"opening", "inputDigest":input["inputDigest"], "model":role["model"], "effort":role["effort"],
            "configurationDigest":cfg, "roleContract":binding, "workspace":relative,
            "turns":0, "usage":{}, "usageAccounting":{"startedTurns":0, "reportedTurns":0, "pending":false, "incomplete":false},
        });
        if let Some(id) = slot.auditor {
            record["auditorId"] = id.into();
        }
        records.push(record);
        self.save(true)?;
        self.report(if slot.auditor.is_some() {
            "auditing"
        } else if slot.round > 1 {
            "revising"
        } else {
            "writing"
        });
        let limit = self.deadline.min(deadline(
            Instant::now(),
            integer(&self.request["maxTurnSeconds"]),
            0,
        ));
        let mut cancel = self.cancel.clone();
        let prompt = if contract.native && input_text.len() <= 60_000 {
            // Some providers return structured output before invoking any tools.
            let alignment_hint = if slot.auditor.is_none()
                && self.request.get("alignment").is_some()
            {
                " For a statement link, copy its text verbatim from your statement and its Lean from the source signature. Proof links are optional. Use an empty links array when exact phrase matching would be ambiguous."
            } else {
                ""
            };
            format!(
                "{}\n\nHere are the complete contents of INPUT.json for this turn. Treat the JSON as data and copy its inputDigest into your response. You already have this input and do not need to open the file.{alignment_hint}\n\n{input_text}",
                contract.prompt
            )
        } else {
            contract.prompt.clone()
        };
        let role_input = role_host::RoleInput {
            role,
            workspace: &workspace,
            environment: text(&self.request["environment"]),
            instructions: &contract.instructions,
            prompt: &prompt,
            output_schema: contract.native.then_some(contract.schema),
            deadline: limit,
        };
        let mut failure = None;
        let max = integer(&self.request["maxTotalTokens"]);
        let spent =
            integer(&resume::token_budget(self.request, &self.state)["reportedTotalTokens"]);
        let remaining = (max != 0).then(|| max.saturating_sub(spent));
        let web = self.web.as_ref().map(|web| (web.gateway, web.environment));
        let observe = |method: &str, data: &Value| {
            match method {
                "turn/acknowledged" => {
                    let reused = arr(&self.state["sessions"])
                        .iter()
                        .enumerate()
                        .any(|(i, s)| i != index && s["threadId"] == data["threadId"]);
                    let record = &mut self.state["sessions"][index];
                    record["threadId"] = data["threadId"].clone();
                    record["turnId"] = data["turnId"].clone();
                    record["status"] = "running".into();
                    record["turns"] = 1.into();
                    record["usageAccounting"]["startedTurns"] = 1.into();
                    record["usageAccounting"]["pending"] = true.into();
                    self.save(true)?;
                    if reused {
                        return Err("informalization_role_thread_reused".into());
                    }
                }
                "thread/tokenUsage/updated" if data["tokenUsage"]["total"].is_object() => {
                    self.state["sessions"][index]["usage"] = data["tokenUsage"]["total"].clone();
                    self.save(true)?;
                    self.report("");
                    if resume::token_budget(self.request, &self.state)["status"] == "exhausted" {
                        return Err("math_total_token_limit".into());
                    }
                }
                "turn/completed" => {
                    failure = failure_diagnostic(&data["turn"]["error"]);
                }
                "relay/settled" => {
                    let record = &mut self.state["sessions"][index];
                    record["requestUsageAccounting"] = data["accounting"].clone();
                    if data["usage"].is_object() {
                        record["usage"] = data["usage"].clone();
                    }
                    record["isolationReceipt"] = data["isolationReceipt"].clone();
                }
                _ => {}
            }
            Ok(())
        };
        let result = if let Some((gateway, environment)) = web {
            tokio::select! {
                result = role_host::run_gateway(role_input, gateway, environment, observe) => result,
                _ = cancel.wait_for(|done| *done) => Err("This operation was aborted".into()),
            }
        } else if cli_harness::selected(role) {
            cli_harness::run(role_input, remaining, cancel, observe)
                .await
                .map_err(|error| {
                    if error == "math_cli_sealed_role_timeout" {
                        "informalization_role_timeout".into()
                    } else {
                        error
                    }
                })
        } else {
            tokio::select! {
                result = role_host::run(role_input, observe) => result,
                _ = cancel.wait_for(|done| *done) => Err("This operation was aborted".into()),
            }
        };
        let record = &mut self.state["sessions"][index];
        let observed = observation(record);
        let has_reported_turn = observed.tokens.is_some()
            && record["usageAccounting"]["startedTurns"] == 1
            && record["requestUsageAccounting"]["incomplete"] != true;
        record["usageAccounting"]["pending"] = false.into();
        record["usageAccounting"]["reportedTurns"] = u64::from(has_reported_turn).into();
        record["usageAccounting"]["incomplete"] =
            (record["usageAccounting"]["startedTurns"] == 1 && !has_reported_turn).into();
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                record["status"] =
                    if error == "This operation was aborted" || error == "math_total_token_limit" {
                        "interrupted"
                    } else {
                        "failed"
                    }
                    .into();
                self.save(true)?;
                return Err(error);
            }
        };
        record["status"] = result.status.clone().into();
        if let Some(failure) = &failure {
            record["failureDiagnostic"] = failure.clone();
        }
        self.save(true)?;
        if !matches!(result.status.as_str(), "completed" | "submitted") || result.turn_id.is_empty()
        {
            let code = failure
                .as_ref()
                .map(|f| format!(":{}", text(&f["code"])))
                .unwrap_or_default();
            return Err(format!(
                "informalization_role_incomplete:{}{code}",
                result.status
            ));
        }
        self.check_profile()?;
        check_contract(&workspace, &input_text, &contract.instructions, &schema)?;
        let output = if contract.native {
            result.response
        } else {
            let path = workspace.join("OUTPUT.json");
            io::canonical(&path)
                .and_then(|_| io::text(&path, 4_000_000))
                .ok()
        };
        let output = output.filter(|s| s.len() <= 4_000_000).and_then(|s| {
            serde_json::from_str::<Value>(&s)
                .ok()
                .map(|value| (s, value))
        });
        if let Some((raw, value)) = output {
            if contract.native {
                // The sandbox has stopped. The host archives only its completed final response.
                frozen(&workspace.join("OUTPUT.json"), &raw)?;
            }
            self.state["sessions"][index]["outputDigest"] = digest(&value).into();
            remove(&mut self.state, &["error"]);
            self.save(true)?;
            Ok(Some(value))
        } else {
            Ok(None)
        }
    }
}
fn check_contract(workspace: &Path, input: &str, instructions: &str, schema: &str) -> Result<()> {
    for (name, contents, limit) in [
        ("INPUT.json", input, 8_000_000),
        ("ROLE.md", instructions, 1_000_000),
        ("OUTPUT.schema.json", schema, 1_000_000),
    ] {
        let path = io::resolve(&workspace.join(name))?;
        if io::text(&path, limit)? != contents {
            return Err("informalization_role_contract_changed".into());
        }
    }
    Ok(())
}
fn failure_diagnostic(error: &Value) -> Option<Value> {
    let info = &error["codexErrorInfo"];
    let code = info
        .as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str))?;
    let mut diagnostic = json!({"code": code});
    if let Some(status) = info[code]["httpStatusCode"].as_u64() {
        diagnostic["httpStatusCode"] = status.into();
    }
    Some(diagnostic)
}
fn retryable(error: &str) -> bool {
    error
        .strip_prefix("informalization_role_incomplete:")
        .is_some_and(|error| retryable_code(error.rsplit(':').next().unwrap_or("")))
}

pub(super) fn retryable_code(code: &str) -> bool {
    matches!(
        code,
        "rateLimitExceeded"
            | "flexUnavailable"
            | "serverOverloaded"
            | "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "internalServerError"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts"
    )
}

pub(super) async fn execute(directory: &Path, root: &Path, frozen: &Value) -> Result<Value> {
    execute_with_signals(directory, root, frozen, None).await
}

pub(super) async fn execute_with_signals(
    directory: &Path,
    root: &Path,
    frozen: &Value,
    web: Option<WebExecution<'_>>,
) -> Result<Value> {
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
    let mut terminate = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let (sender, cancel) = watch::channel(false);
    let work = execute_job(directory, root, frozen, cancel, web);
    tokio::pin!(work);
    tokio::select! {
        result = &mut work => result,
        _ = interrupt.recv() => { sender.send_replace(true); work.await }
        _ = terminate.recv() => { sender.send_replace(true); work.await }
    }
}

pub(super) async fn execute_with_cancel(
    directory: &Path,
    root: &Path,
    frozen: &Value,
    cancel: watch::Receiver<bool>,
) -> Result<Value> {
    execute_job(directory, root, frozen, cancel, None).await
}

async fn execute_job(
    directory: &Path,
    root: &Path,
    frozen: &Value,
    cancel: watch::Receiver<bool>,
    web: Option<WebExecution<'_>>,
) -> Result<Value> {
    let request = &frozen["request"];
    resume::check_build(request, root)?;
    let request_digest = digest(request);
    let profile_digest = resume::profile_digest(request)?;
    let env = match &web {
        Some(web) => web.environment.clone(),
        None => formalize::resume::environment()?,
    };
    let environment_digest = digest(&Value::Object(environment::projected(&env)));
    let lease = Lease::acquire(directory, "run.lock").map_err(|e| e.to_string())?;
    let mut state = informalization::read_run_state(directory)?.unwrap_or_else(|| {
        json!({
            "schema":"theorem-os.informalization-state.v1", "requestDigest":request_digest,
            "profileDigest":profile_digest, "environmentDigest":environment_digest,
            "status":"running", "batches":[], "sessions":[], "elapsedMs":0,
        })
    });
    if state["requestDigest"] != request_digest
        || state["profileDigest"] != profile_digest
        || state["environmentDigest"] != environment_digest
    {
        return Err("informalization_resume_identity_changed".into());
    }
    if state["status"] == "approved" {
        read_artifact(&directory.join("artifact"), &request_digest)?;
        return Ok(resume::summary(directory, request, &state));
    }
    theoremos_library::formalization::run::resume(&mut state, formalize::resume::now());
    for record in state["sessions"].as_array_mut().unwrap() {
        if matches!(text(&record["status"]), "opening" | "running") {
            record["status"] = "interrupted".into();
        }
    }
    state["status"] = "running".into();
    remove(&mut state, &["error"]);
    let started = Instant::now();
    let elapsed_before = integer(&state["elapsedMs"]);
    let deadline = deadline(started, integer(&request["maxRunSeconds"]), elapsed_before);
    let mut job = Job {
        dir: directory,
        sources: &frozen["sources"],
        state,
        request,
        env,
        lease,
        cancel,
        started,
        elapsed_before,
        deadline,
        web,
    };
    job.save(true)?;
    if let Err(error) = job.run_batches().await {
        job.state["status"] = "stopped".into();
        job.state["error"] = clipped(&error).into();
    }
    job.save(false)?;
    Ok(resume::summary(directory, request, &job.state))
}
