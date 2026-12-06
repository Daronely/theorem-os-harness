//! Run a frozen direct authoring request, keeping model work and compiler evidence in separate directories.
mod compatibility;
mod falsification;
mod independent;
mod retrieval;
use super::{Result, compiler, library, project, replay, resume};
use crate::{
    build,
    edit::Lease,
    role_host::{self, RoleInput, cli_harness},
    startup::responses_relay::RoleRequests,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    fs,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};
use theoremos_lean::{
    configuration::canonical_json, environment, image::hash, worker::Cancellation,
};
use theoremos_library::{
    formal_eval::frozen,
    formalization::{self, request, role::Protocol, run},
    io, lean_task,
};
use tokio::signal::unix::{SignalKind, signal};

pub(super) fn supports(request: &Value) -> bool {
    let native = request["buildManifestRef"]
        .as_str()
        .is_some_and(|manifest| build::is_native_manifest(Path::new(manifest)));
    (request["reviewMode"] == "direct"
        || request["schema"] == "theorem-os.formalization-request.v3"
            && request.get("workflow").is_some())
        && request["execution"] == "model"
        && run::configurations(request)
            .into_iter()
            .all(|role| role_host::supports(role, native) || cli_harness::supports(role))
}

fn native_output(request: &Value, role: &Value) -> bool {
    request["outputDelivery"] == "native-schema" && !cli_harness::selected(role)
}

const ENGINE_FILE: &str = "native-authoring.json";

fn engine_receipt(request: &Value) -> Value {
    json!({"schema":"theorem-os.formalization-native-authoring.v1","requestDigest":digest(request)})
}

pub(super) fn record_engine(directory: &Path, request: &Value) -> Result<()> {
    if supports(request) {
        frozen(
            &directory.join(ENGINE_FILE),
            &canonical_json(&engine_receipt(request)),
        )?;
    }
    Ok(())
}

pub(super) fn owns(directory: &Path, request: &Value) -> bool {
    request["buildManifestRef"]
        .as_str()
        .is_some_and(|manifest| build::is_native_manifest(Path::new(manifest)))
        || inspect_json(&directory.join(ENGINE_FILE), 1024)
            .is_ok_and(|saved| saved == engine_receipt(request))
}

fn digest(value: &Value) -> String {
    hash(canonical_json(value))
}

fn id() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned())
}

fn inspect_json(file: &Path, limit: usize) -> Result<Value> {
    formalization::with_archive_json(&io::text(file, limit)?, Ok)
}

fn after(start: Instant, seconds: u64, elapsed: Duration) -> Option<Instant> {
    (seconds > 0)
        .then(|| start.checked_add(Duration::from_secs(seconds).saturating_sub(elapsed)))
        .flatten()
}

fn instructions(statement_only: bool, native: bool, environment: &str) -> String {
    let mut lines = vec![
        "Translate the complete mathematical task in INPUT.json into Lean 4 declarations in the pinned environment. Read the frozen input and the supplied output schema.",
        "Preserve every requested conclusion, domain, quantifier, hypothesis and definition. Copy coverage.originalText exactly from the decoded input statement and map it to each corresponding qualified target name. Explain the assumptions and definitions in the accompanying fields.",
        "Use ordinary def, abbrev, named instance, theorem and lemma declarations. Use the corresponding pinned library names and imports. Keep definitions and statement types free of placeholders, including inferable underscores. Axioms, structures, inductive declarations, custom notation, metaprogramming and changed dependencies are unsupported.",
        "The host performs source admission and Lean compilation. Use feedback and previousCandidate from INPUT.json when repairing a prior candidate. Admit unresolved modeling questions in the notes.",
    ];
    let layout = if statement_only {
        format!(
            "Encode the open question as the closed root-level definition def formalizedQuestion : Prop := .... Preserve the question itself. Close every scope and append exactly this probe on a new line: {}",
            formalization::QUESTION_PROBE.trim()
        )
    } else {
        "Use := by sorry for each theorem body. A requested equivalence belongs in one iff target. Auxiliary proof requirements remain in the original task for the solver.".into()
    };
    lines.push(&layout);
    if environment == "standard" {
        lines.push("Use only the pinned Lean standard library.");
    }
    lines.push(if native {
        "Return one complete JSON object in the native structured response."
    } else {
        "Write one complete JSON object atomically: write OUTPUT.json.tmp in this working directory, then rename it to OUTPUT.json."
    });
    lines.push("Keep INPUT.json, ROLE.md and OUTPUT.schema.json frozen. Stop after submission.");
    lines.join("\n")
}

struct Job<'a> {
    directory: &'a Path,
    lease: Lease,
    request: Value,
    state: Value,
    env: environment::Env,
    deadline: Option<Instant>,
    cancel: Cancellation,
    stop: tokio::sync::watch::Receiver<bool>,
    web: Option<WebExecution<'a>>,
}

#[derive(Clone, Copy)]
pub(super) struct WebExecution<'a> {
    pub provider: &'a role_host::WebProvider,
    pub environment: &'a environment::Env,
    pub budget: &'a Rc<RoleRequests>,
    pub progress: &'a dyn Fn(&str, &Value),
    pub compiled: &'a dyn Fn(Value) -> Result<()>,
    pub activity: &'a dyn Fn(Value),
}

struct RoleSpec<'a> {
    role: &'a str,
    slot: &'a str,
    config: &'a Value,
    reviewer: Option<&'a Value>,
    schema: &'a Value,
    instructions: &'a str,
    input: &'a Value,
    input_digest: String,
    require_cached: bool,
}

impl Job<'_> {
    fn save(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        resume::save(self.directory, &self.state)?;
        self.progress("");
        Ok(())
    }

    fn progress(&self, phase: &str) {
        if let Some(web) = self.web {
            (web.progress)(phase, &self.state);
        }
    }

    fn activity(&self, mut step: Value) {
        if let Some(web) = self.web {
            step["round"] = self.state["rounds"].as_u64().unwrap_or(0).max(1).into();
            (web.activity)(step);
        }
    }

    fn budget(&self) -> Value {
        run::summarize(self.directory, &self.request, &self.state)["tokenBudget"].clone()
    }

    fn check_running(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        if self.cancel.stopped() {
            return Err("formalization_cancelled".into());
        }
        if self.deadline.is_some_and(|at| Instant::now() >= at) {
            return Err("formalization_time_limit".into());
        }
        Ok(())
    }

    fn timeout(&self, key: &str) -> Option<Instant> {
        let stage = after(
            Instant::now(),
            self.request[key].as_u64().unwrap(),
            Duration::ZERO,
        );
        self.deadline.into_iter().chain(stage).min()
    }

    fn begin_round(&mut self) -> Result<()> {
        if self.state.get("activeRound").is_some() {
            return Ok(());
        }
        let round = self.state["rounds"].as_u64().unwrap() + 1;
        let name = format!("round-{round}-{}", id()?);
        replay::mkdir(&self.directory.join(&name))?;
        self.state["rounds"] = round.into();
        let mut active = project(&self.state, &["feedback", "previousCandidate"]);
        active["directory"] = name.into();
        self.state["activeRound"] = active;
        self.save()
    }

    fn generation_input(&self) -> Value {
        let name = self.request["environment"].as_str().unwrap();
        let mut input = project(&self.request, &["problemId", "statement", "environment"]);
        input["toolchain"] = lean_task::current_environment(name).unwrap()["toolchain"].clone();
        input["round"] = self.state["rounds"].clone();
        let active = &self.state["activeRound"];
        input.as_object_mut().unwrap().extend(
            project(active, &["feedback", "previousCandidate"])
                .as_object()
                .unwrap()
                .clone(),
        );
        if let Some(items) = self.request["exemplars"]["items"].as_array() {
            input["exemplars"] = items
                .iter()
                .map(|item| project(item, &["id", "statement", "lean"]))
                .collect();
        }
        input
    }

    async fn dispatch(
        &mut self,
        round: &Path,
        spec: RoleSpec<'_>,
        validate: impl Fn(&Value) -> Result<Value>,
    ) -> Result<(Value, usize)> {
        Self::dispatch_role(&RefCell::new(self), round, spec, validate).await
    }

    async fn dispatch_role(
        job: &RefCell<&mut Self>,
        round: &Path,
        spec: RoleSpec<'_>,
        validate: impl Fn(&Value) -> Result<Value>,
    ) -> Result<(Value, usize)> {
        let RoleSpec {
            role,
            slot,
            config,
            reviewer,
            schema,
            instructions,
            input,
            input_digest,
            require_cached,
        } = spec;
        let (
            environment,
            native,
            input_text,
            protocol,
            remaining,
            workspace,
            index,
            deadline,
            mut stop,
        ) = {
            let mut job = job.borrow_mut();
            job.check_running()?;
            let environment = job.request["environment"].as_str().unwrap().to_owned();
            let native = native_output(&job.request, config);
            let input_text = canonical_json(input);
            let protocol = Protocol::new(
                input_text.clone(),
                instructions.into(),
                canonical_json(schema),
            );
            let configuration_digest = job
                .request
                .get("workflow")
                .map(|_| run::config_digest(config));
            let sessions = job.state["sessions"].as_array().unwrap();
            if let Some((index, saved)) = sessions.iter().enumerate().rev().find(|(_, saved)| {
                saved["role"] == role
                    && saved["round"] == job.state["rounds"]
                    && saved["inputDigest"] == input_digest
                    && saved.get("reviewerId") == reviewer
                    && saved.get("outputDigest").is_some()
                    && matches!(saved["status"].as_str(), Some("completed" | "submitted"))
            }) {
                let restore = || -> Result<Value> {
                    if saved["model"] != config["model"]
                        || saved["effort"] != config["effort"]
                        || saved["configurationDigest"].as_str() != configuration_digest.as_deref()
                    {
                        return Err("role configuration mismatch".into());
                    }
                    let path = job.directory.join(
                        saved["workspace"]
                            .as_str()
                            .ok_or("missing role workspace")?,
                    );
                    let raw = protocol.restore(round, &path, &saved["roleContract"])?;
                    let output = formalization::with_archive_json(&raw, Ok)?;
                    if saved["outputDigest"] != digest(&output) {
                        return Err("role output mismatch".into());
                    }
                    validate(&output)
                };
                return restore()
                    .map(|output| (output, index))
                    .map_err(|e| format!("formalization_checkpoint_changed:{role}: {e}"));
            }
            if require_cached {
                return Err(format!("formalization_checkpoint_changed:{role}"));
            }
            let budget = job.budget();
            if let Some(reason) = budget["reason"].as_str() {
                return Err(reason.to_owned());
            }
            let max_tokens = job.request["maxTotalTokens"].as_u64().unwrap();
            let remaining = (max_tokens != 0).then(|| {
                let spent = budget["reportedTotalTokens"].as_f64().unwrap_or_default() as u64;
                max_tokens.saturating_sub(spent)
            });
            let workspace = protocol.prepare(round, slot)?;
            let relative = workspace
                .strip_prefix(job.directory)
                .map_err(|e| e.to_string())?;
            let index = sessions.len();
            let mut record = json!({
                "role":role,"round":job.state["rounds"],"status":"opening","inputDigest":input_digest,
                "model":config["model"],"effort":config["effort"],"workspace":relative,
                "roleContract":protocol.contract(),"turns":0,"usage":{},
                "usageAccounting":{"startedTurns":0,"reportedTurns":0,"pending":false,"incomplete":false}
            });
            if let Some(digest) = configuration_digest {
                record["configurationDigest"] = digest.into();
            }
            if let Some(id) = reviewer {
                record["reviewerId"] = id.clone();
            }
            job.state["sessions"].as_array_mut().unwrap().push(record);
            job.save()?;
            let role_deadline = if role == "refute" {
                after(
                    Instant::now(),
                    job.request["falsification"]["maxTurnSeconds"]
                        .as_u64()
                        .unwrap_or(0),
                    Duration::ZERO,
                )
            } else {
                None
            };
            let deadline = job
                .timeout("maxTurnSeconds")
                .into_iter()
                .chain(role_deadline)
                .min()
                .unwrap_or_else(|| Instant::now() + Duration::from_secs(100 * 365 * 24 * 3600));
            let stop = job.stop.clone();
            (
                environment,
                native,
                input_text,
                protocol,
                remaining,
                workspace,
                index,
                deadline,
                stop,
            )
        };
        let prompt = if native {
            "Use the frozen INPUT.json and return your result using the supplied native response schema."
        } else if role == "generate" {
            "Use the frozen INPUT.json. In the working directory, use Python json.dumps to serialize the complete result defined by OUTPUT.schema.json, then rename OUTPUT.json.tmp to OUTPUT.json. List the qualified names of the Lean targets you declare in source in coverage. Do not put example code or a placeholder in source. End the turn after writing the file."
        } else {
            "Read INPUT.json and write OUTPUT.json as directed in ROLE.md."
        };
        let prompt = if role == "generate" {
            role_host::prompt_with_input(prompt, &input_text)
        } else {
            prompt.into()
        };
        let role_input = RoleInput {
            role: config,
            workspace: &workspace,
            environment: &environment,
            instructions,
            prompt: &prompt,
            output_schema: native.then_some(schema),
            deadline: deadline.into(),
        };
        let (worker_id, web, web_environment) = {
            let view = job.borrow();
            view.progress(match role {
                "plan" => "planning",
                "generate" => "generating",
                "backtranslate" => "translating",
                _ => "reviewing",
            });
            let worker_id = format!("r{}-{slot}", view.state["rounds"]);
            view.activity(json!({"step":"role","workerId":worker_id,"role":role,"slot":slot,"state":"started"}));
            let web = view.web;
            let web_environment = web.map(|_| view.env.clone());
            (worker_id, web, web_environment)
        };
        let role_step = |state: &str| json!({"step":"role","workerId":worker_id,"role":role,"slot":slot,"state":state});
        let mut terminal_failure = None;
        let observe = |method: &str, data: &Value| {
            let mut job = job.borrow_mut();
            if method == "turn/acknowledged" {
                let record = &mut job.state["sessions"][index];
                record["status"] = "running".into();
                record["threadId"] = data["threadId"].clone();
                record["turnId"] = data["turnId"].clone();
                record["turns"] = 1.into();
                record["usageAccounting"] =
                    json!({"startedTurns":1,"reportedTurns":0,"pending":true,"incomplete":false});
                job.save()?;
            } else if method == "thread/tokenUsage/updated"
                && let Some(usage) = normalized_usage(&data["tokenUsage"]["total"])
            {
                record_usage(&mut job.state["sessions"][index], Some(usage));
                job.save()?;
            } else if method == "relay/settled" {
                let record = &mut job.state["sessions"][index];
                record["requestUsageAccounting"] = data["accounting"].clone();
                record["isolationReceipt"] = data["isolationReceipt"].clone();
                record_usage(record, normalized_usage(&data["usage"]));
                job.save()?;
            } else if role == "refute"
                && method == "turn/completed"
                && data["turn"]["status"] == "failed"
            {
                terminal_failure =
                    falsification::terminal_failure(&data["turn"]["error"]["codexErrorInfo"]);
            }
            Ok(())
        };
        let result = if cli_harness::selected(config) {
            cli_harness::run(role_input, remaining, stop, observe).await
        } else if let Some(web) = web {
            tokio::select! { biased;
                _ = stop.wait_for(|stopped| *stopped) => Err("formalization_cancelled".into()),
                result = web.provider.run(role_input, web_environment.as_ref().unwrap(), web.budget, observe) => result,
            }
        } else {
            tokio::select! { biased;
                _ = stop.wait_for(|stopped| *stopped) => Err("formalization_cancelled".into()),
                result = role_host::run(role_input, observe) => result,
            }
        };
        let mut job = job.borrow_mut();
        let record = &mut job.state["sessions"][index];
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                record["status"] = "failed".into();
                record_usage(record, record.get("usage").and_then(normalized_usage));
                job.save()?;
                job.activity(role_step("failed"));
                job.check_running()?;
                return Err(format!("formalization_role_failed: {error}"));
            }
        };
        record["status"] = result.status.clone().into();
        record["threadId"] = result.thread_id.into();
        record["turnId"] = result.turn_id.into();
        record["turns"] = 1.into();
        record["isolationReceipt"] = result.isolation;
        if let Some(code) = terminal_failure {
            record["failureDiagnostic"] = json!({"code":code});
        }
        record_usage(record, result.usage.as_ref().and_then(normalized_usage));
        job.save()?;
        job.check_running()?;
        protocol.check(&workspace, false)?;
        if !matches!(result.status.as_str(), "completed" | "submitted") {
            job.activity(role_step("failed"));
            if let Some(code) = terminal_failure {
                return Err(format!(
                    "formalization_role_incomplete:{}:{code}",
                    result.status
                ));
            }
            return Err(format!("formalization_role_incomplete:{}", result.status));
        }
        let output_file = workspace.join("OUTPUT.json");
        let raw = if native {
            result.response.ok_or_else(|| {
                format!("formalization_role_output_invalid:{role}: missing structured response")
            })?
        } else {
            io::text(&output_file, 2_000_000)
                .map_err(|e| format!("formalization_role_output_invalid:{role}: {e}"))?
        };
        let decoded = formalization::with_archive_json(&raw, Ok).map_err(|e| {
            job.activity(role_step("failed"));
            format!("formalization_role_output_invalid:{role}: {e}")
        })?;
        let output = validate(&decoded).map_err(|e| {
            job.activity(role_step("failed"));
            format!("formalization_role_output_invalid:{role}: {e}")
        })?;
        if native {
            frozen(&output_file, &canonical_json(&output))?;
        }
        job.state["sessions"][index]["outputDigest"] =
            digest(if native { &output } else { &decoded }).into();
        job.save()?;
        job.activity(role_step("finished"));
        Ok((output, index))
    }

    fn receipt(&self, index: usize, output: &Value) -> Value {
        let record = &self.state["sessions"][index];
        let mut receipt = project(
            record,
            &[
                "role",
                "threadId",
                "turnId",
                "status",
                "completionReason",
                "inputDigest",
                "model",
                "effort",
                "usage",
                "configurationDigest",
                "reviewerId",
            ],
        );
        receipt["outputDigest"] = digest(output).into();
        receipt
    }

    async fn author(&mut self) -> Result<Value> {
        let round = self
            .directory
            .join(self.state["activeRound"]["directory"].as_str().unwrap());
        io::canonical(&round)?;
        let workflow = self.request.get("workflow").cloned();
        let mut input = self.generation_input();
        let mut receipts = Vec::new();
        let plan = if let Some(workflow) = workflow.as_ref() {
            let (plan, receipt) = self.plan(&round, workflow, &input).await?;
            receipts.push(receipt);
            input["plan"] = plan["output"].clone();
            input["planDigest"] = plan["digest"].clone();
            if let Some(config) = self.request.get("retrieval").cloned() {
                input["retrieval"] = self.retrieve(&round, &config, &plan["output"]).await?;
            }
            Some(plan)
        } else {
            None
        };
        let config = self.request.clone();
        let name = config["environment"].as_str().unwrap();
        let native = native_output(&self.request, &config);
        let mut instructions = if plan.is_some() {
            independent::generation_instructions(native)
        } else {
            instructions(config["statementOnly"] == true, native, name)
        };
        compatibility::instruction(&self.request, &mut instructions);
        library::instruction(&self.request, &mut instructions);
        falsification::author_instructions(&self.request, &mut instructions);
        if let Some(config) = self.request.get("retrieval") {
            retrieval::instruction(config, &mut instructions);
        }
        let (output, index) = self
            .dispatch(
                &round,
                RoleSpec {
                    role: "generate",
                    slot: "generate",
                    config: &config,
                    reviewer: None,
                    schema: &replay::CONTRACTS["generate"]["outputSchema"],
                    instructions: &instructions,
                    input: &input,
                    input_digest: digest(&input),
                    require_cached: false,
                },
                formalization::candidate,
            )
            .await?;
        receipts.push(self.receipt(index, &output));
        self.state["previousCandidate"] = output.clone();
        if self.state["sessions"][index]["candidateCounted"] != true {
            self.state["sessions"][index]["candidateCounted"] = true.into();
            self.state["generatedCandidates"] =
                (self.state["generatedCandidates"].as_u64().unwrap_or(0) + 1).into();
        }
        self.save()?;
        let candidate = formalization::admit(&self.request, &output)?;
        if let Some(plan) = &plan {
            formalization::check_plan_candidate(&self.request, &candidate, &plan["output"])?;
            if self.state["rejectedCandidates"]
                .as_array()
                .is_some_and(|rejected| {
                    rejected.contains(&json!(hash(candidate["source"].as_str().unwrap())))
                })
            {
                return Err("formalization_candidate_unchanged_after_rejection".into());
            }
        }
        self.state["previousCandidate"] = candidate.clone();
        self.save()?;
        self.progress("compiling");
        self.activity(json!({"step":"compile","state":"started"}));
        let source = candidate["source"].as_str().unwrap();
        let compiled =
            if let Some(expected) = self.state["activeRound"]["elaborationDigest"].as_str() {
                let saved = inspect_json(&round.join("elaboration-result.json"), 16_000_000)?;
                if digest(&saved) != expected
                    || saved["source"] != source
                    || saved["environmentDigest"] != self.request["environmentDigest"]
                {
                    return Err("formalization_checkpoint_changed:elaboration".into());
                }
                saved
            } else {
                let dir = round.join(format!("elaboration-{}", id()?));
                let compiled = compiler::compile(
                    &dir,
                    source,
                    &self.request,
                    &self.env,
                    self.timeout("maxCompileSeconds"),
                    self.cancel.clone(),
                )
                .await
                .inspect_err(|_| self.activity(json!({"step":"compile","state":"failed"})))?;
                self.state["activeRound"]["elaborationDigest"] = digest(&compiled).into();
                self.save()?;
                compiled
            };
        self.activity(json!({"step":"compile","state":"passed"}));
        if let Some(config) = self.request.get("compatibility") {
            compatibility::check(self.directory, config, &compiled["snapshot"])?;
        }
        if self.budget()["status"] == "usage-unavailable" {
            return Err("math_model_usage_unavailable".into());
        }
        let mut evidence = json!({
            "schema":"theorem-os.formalization-evidence.v4","status":"approved","authority":"compiler",
            "method":"generation-and-compilation","semanticReview":"not-performed","execution":"model",
            "modelInvoked":true,"proofVerified":false,"request":self.request,"requestDigest":self.state["requestDigest"],
            "candidate":candidate,"inputDigest":digest(&json!({"requestDigest":self.state["requestDigest"],"candidate":candidate})),
            "generation":{"input":input,"output":output},"round":self.state["rounds"],
            "approvedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        });
        evidence.as_object_mut().unwrap().extend(
            project(
                &compiled,
                &[
                    "sourceSha256",
                    "targets",
                    "snapshot",
                    "snapshotDigest",
                    "compilation",
                ],
            )
            .as_object()
            .unwrap()
            .clone(),
        );
        if let Some(web) = self.web
            && workflow.is_some()
        {
            let mut outlet = project(
                &evidence,
                &[
                    "request",
                    "requestDigest",
                    "candidate",
                    "inputDigest",
                    "sourceSha256",
                    "targets",
                    "snapshot",
                    "snapshotDigest",
                    "compilation",
                    "round",
                ],
            );
            outlet["schema"] = "theorem-os.formalization-compiled-candidate.v1".into();
            (web.compiled)(outlet)?;
        }
        if let Some((workflow, plan)) = workflow.as_ref().zip(plan.as_ref()) {
            evidence["schema"] = "theorem-os.formalization-evidence.v3".into();
            evidence["authority"] = "model".into();
            evidence["method"] = "independent-backtranslation-and-comparison".into();
            evidence
                .as_object_mut()
                .unwrap()
                .shift_remove("semanticReview");
            self.review(&round, workflow, plan, &mut evidence, &mut receipts)
                .await?;
        }
        if self.budget()["status"] == "usage-unavailable" {
            return Err("math_model_usage_unavailable".into());
        }
        evidence["sessions"] = receipts.into();
        self.publish(&round, &evidence).await
    }

    async fn publish(&mut self, round: &Path, evidence: &Value) -> Result<Value> {
        self.check_running()?;
        self.progress("finishing");
        let publication = id()?;
        let staging = round.join(&publication);
        replay::mkdir(&staging)?;
        let raw = canonical_json(evidence);
        let artifact = formalization::write_artifact(&staging, &raw)?;
        let evidence_digest = hash(io::text(&artifact.join("evidence.json"), 16_000_000)?);
        self.state["activeRound"]["publication"] = json!({
            "directory":publication, "evidenceSha256":evidence_digest
        });
        self.save()?;
        self.check_running()?;
        formalization::publish_round(
            self.directory,
            &staging,
            self.state["requestDigest"].as_str().unwrap(),
            self.state["rounds"].as_u64().unwrap(),
            &evidence_digest,
        )?;
        if self.request["statementOnly"] == true || self.web.is_some() {
            let artifact = self.directory.join("artifact");
            Ok(json!({"artifact":artifact,"statementFile":artifact.join("Statement.lean")}))
        } else {
            let directory = self.directory.to_owned();
            tokio::task::spawn_blocking(move || {
                formalization::seed::bootstrap(&directory, None, &std::env::vars().collect())
            })
            .await
            .map_err(|e| e.to_string())?
        }
    }

    async fn work(&mut self) -> Result<Value> {
        loop {
            self.check_running()?;
            let max_rounds = self.request["maxRounds"].as_u64().unwrap();
            if self.state.get("activeRound").is_none()
                && max_rounds > 0
                && self.state["rounds"].as_u64().unwrap() >= max_rounds
            {
                self.state["status"] = "exhausted".into();
                return Ok(json!({}));
            }
            self.begin_round()?;
            match self.author().await {
                Ok(result) => {
                    self.state["status"] = "approved".into();
                    self.activity(json!({"step":"approved"}));
                    for key in ["activeRound", "error", "feedback", "unknownRounds"] {
                        self.state.as_object_mut().unwrap().shift_remove(key);
                    }
                    return Ok(result);
                }
                Err(error) => {
                    let message = error.chars().take(4000).collect::<String>();
                    if message.starts_with("formalization_semantic_unknown:") {
                        self.state["unknownRounds"] =
                            (self.state["unknownRounds"].as_u64().unwrap_or(0) + 1).into();
                    } else {
                        self.state
                            .as_object_mut()
                            .unwrap()
                            .shift_remove("unknownRounds");
                    }
                    let round = self
                        .directory
                        .join(self.state["activeRound"]["directory"].as_str().unwrap());
                    replay::durable(
                        &round.join("failure.json"),
                        &json!({"round":self.state["rounds"],"error":message}),
                    )?;
                    self.state["error"] = message.clone().into();
                    self.save()?;
                    if message.starts_with("formalization_semantic_changes_requested:") {
                        // The hosted queue uses this event to close work on the superseded statement.
                        self.activity(json!({
                            "step":"revision","stage":"round",
                            "text":"formalization_semantic_changes_requested: review rejected the current statement",
                        }));
                    }
                    if self.state["activeRound"].get("publication").is_some()
                        || self.check_running().is_err()
                        || self.budget().get("reason").is_some()
                        || ![
                            "formalization_role_output_invalid",
                            "formalization_candidate_invalid",
                            "formalization_candidate_unchanged_after_rejection",
                            "formalization_plan_targets_invalid",
                            "formalization_plan_definition_",
                            "formalization_plan_coverage_invalid",
                            "formalization_semantic_changes_requested",
                            "formalization_semantic_unknown",
                            "formalization_coverage_invalid",
                            "formalization_targets_missing",
                            "formalization_unsupported_declaration",
                            "formalization_placeholder_outside_proof",
                            "formalization_statement_only_shape",
                            "formalization_elaboration_failed",
                            "formalization_library_selection_failed",
                            "formalization_refuted:",
                            "formalization_compatibility_names_unavailable",
                            "formalization_reference_target_mapping_invalid",
                            "formalization_reference_not_established",
                        ]
                        .iter()
                        .any(|prefix| message.starts_with(prefix))
                    {
                        return Err(message);
                    }
                    self.state["feedback"] = message.into();
                    self.state
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("activeRound");
                    if self.state["unknownRounds"].as_u64().unwrap_or(0) >= 3 {
                        self.state["status"] = "exhausted".into();
                        return Ok(json!({}));
                    }
                    self.save()?;
                }
            }
        }
    }
}

fn normalized_usage(value: &Value) -> Option<Value> {
    value.as_object()?;
    let mut usage = json!({});
    for key in [
        "inputTokens",
        "outputTokens",
        "totalTokens",
        "cachedInputTokens",
        "reasoningOutputTokens",
    ] {
        if let Some(n) = value[key].as_u64().filter(|n| *n <= 9_007_199_254_740_991) {
            usage[key] = n.into();
        }
    }
    if usage.get("totalTokens").is_some()
        || (usage.get("inputTokens").is_some() && usage.get("outputTokens").is_some())
    {
        Some(usage)
    } else {
        None
    }
}

fn record_usage(record: &mut Value, usage: Option<Value>) {
    let started = record["turns"].as_u64().unwrap_or(0);
    let reported = u64::from(
        started > 0 && usage.is_some() && record["requestUsageAccounting"]["incomplete"] != true,
    );
    record["usageAccounting"] = json!({
        "startedTurns":started,"reportedTurns":reported,"pending":false,"incomplete":started>reported
    });
    record["usage"] = usage.unwrap_or_else(|| json!({}));
}

pub(super) fn execute(directory: &Path, root: &Path) -> Result<(Value, u8)> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(execute_async(directory, root, None))
}

pub(super) async fn execute_async(
    directory: &Path,
    root: &Path,
    web: Option<WebExecution<'_>>,
) -> Result<(Value, u8)> {
    let request = request::read(directory)?;
    if !supports(&request) {
        return Err("This formalization request needs the compatibility runtime. Native runs support Codex and sealed Responses CLI authoring.".into());
    }
    let manifest = Path::new(request["buildManifestRef"].as_str().unwrap());
    let bytes = build::verify_solver_manifest(manifest, root).map_err(|e| e.to_string())?;
    if request["buildDigest"] != hash(bytes) {
        return Err("formalization_build_changed".into());
    }
    let env = match web {
        Some(web) => web.environment.clone(),
        None => resume::environment()?,
    };
    let environment_digest = digest(&Value::Object(environment::projected(&env)));
    let profile_digest = resume::profile_digest(&request)?;
    let request_digest = digest(&request);
    let lease = Lease::acquire(directory, "run.lock").map_err(|e| e.to_string())?;
    let mut state = run::read(directory)?.unwrap_or_else(|| json!({
        "schema":"theorem-os.formalization-state.v1","status":"running","requestDigest":request_digest,
        "environmentDigest":environment_digest,"profileDigest":profile_digest,"rounds":0,"elapsedMs":0,"sessions":[],
    }));
    if state["requestDigest"] != request_digest
        || state["environmentDigest"] != environment_digest
        || state["profileDigest"] != profile_digest
    {
        return Err("formalization_resume_identity_changed".into());
    }
    if state["status"] == "approved"
        || directory.join("artifact").exists()
        || state["activeRound"].get("publication").is_some()
    {
        drop(lease);
        return resume::terminal(directory, root);
    }
    let now = resume::now();
    let start = Instant::now();
    run::resume(&mut state, now);
    let elapsed = state["elapsedMs"]
        .as_u64()
        .unwrap_or_else(|| state["elapsedMs"].as_f64().unwrap_or(0.) as u64);
    let duration = Duration::from_millis(elapsed);
    let deadline = after(start, request["maxRunSeconds"].as_u64().unwrap(), duration);
    state["status"] = "running".into();
    state["activeSince"] = now.into();
    {
        let mut intr = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let (tx, stop) = tokio::sync::watch::channel(false);
        let watch = tokio::spawn(async move {
            tokio::select! {_=intr.recv()=>(),_=term.recv()=>()};
            tx.send_replace(true);
        });
        let mut job = Job {
            directory,
            lease,
            request,
            state,
            env,
            deadline,
            cancel: Cancellation::new(stop.clone()),
            stop,
            web,
        };
        job.save()?;
        let result = match job.work().await {
            Ok(files) => files,
            Err(error) => {
                job.state["status"] = "stopped".into();
                job.state["error"] = error.into();
                json!({})
            }
        };
        job.state
            .as_object_mut()
            .unwrap()
            .shift_remove("activeSince");
        job.state["elapsedMs"] =
            (elapsed.saturating_add(start.elapsed().as_millis() as u64)).into();
        job.save()?;
        watch.abort();
        let status = if job.state["status"] == "approved" {
            0
        } else {
            2
        };
        let mut report = run::summarize(directory, &job.request, &job.state);
        report
            .as_object_mut()
            .unwrap()
            .extend(result.as_object().unwrap().clone());
        Ok((report, status))
    }
}
