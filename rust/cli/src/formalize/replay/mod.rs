//! Replay the bundled offline authoring tutorial using its original role protocol and actual Lean checks.
pub(super) mod roles;
use super::{Result, compiler, project, resume};
use crate::{build, edit::Lease};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};
use theoremos_lean::{
    configuration::canonical_json, environment, formalization_source, image::hash,
    worker::Cancellation,
};
use theoremos_library::{
    formal_eval::{frozen, structured},
    formalization::{self, request, run as authoring},
    io, lean_task,
};
use tokio::signal::unix::{SignalKind, signal};

static PRESET: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../../resources/formalization-replay/preset.json"
    ))
    .unwrap()
});
pub(super) static CONTRACTS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("role-contracts.json")).unwrap());
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn digest(v: &Value) -> String {
    hash(canonical_json(v))
}
pub(super) fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
pub(super) fn durable(file: &Path, value: &Value) -> Result<()> {
    let parent = file.parent().ok_or("math_path_invalid")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(canonical_json(value).as_bytes())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist(file).map_err(|e| e.to_string())?;
    fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
pub(super) fn frozen_json(file: &Path, v: &Value) -> Result<()> {
    frozen(file, &(canonical_json(v) + "\n"))
}
fn overlay(data: &mut Value, extra: &Value) {
    data.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
}
struct Job<'a> {
    dir: &'a Path,
    request: Value,
    state: Value,
    lease: Lease,
    env: environment::Env,
    cancel: Cancellation,
    start: Instant,
    deadline: Instant,
}
impl Job<'_> {
    fn running(&self) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        if self.cancel.stopped() {
            return Err("This operation was aborted".into());
        }
        if Instant::now() >= self.deadline {
            return Err("formalization_time_limit".into());
        }
        Ok(())
    }
    fn save(&mut self, active: bool) -> Result<()> {
        self.lease.held().map_err(|e| e.to_string())?;
        self.state["elapsedMs"] = (self.start.elapsed().as_millis() as u64).into();
        if active {
            self.state["activeSince"] = resume::now().into();
        } else {
            self.state
                .as_object_mut()
                .unwrap()
                .shift_remove("activeSince");
        }
        durable(&self.dir.join("state.json"), &self.state)
    }

    async fn round(&mut self, n: usize) -> Result<Value> {
        self.running()?;
        let uuid = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
        let relative = format!("round-{n:02}-{}", uuid.trim());
        let round_dir = self.dir.join(&relative);
        mkdir(&round_dir)?;
        self.state["rounds"] = n.into();
        self.state["activeRound"] = project(&self.state, &["feedback", "previousCandidate"]);
        self.state["activeRound"]["directory"] = relative.into();
        self.save(true)?;
        let mut base = project(&self.request, &["problemId", "statement", "environment"]);
        base["toolchain"] =
            lean_task::current_environment("standard").unwrap()["toolchain"].clone();
        base["round"] = n.into();
        overlay(&mut base, &project(&self.state, &["feedback"]));
        let mut plan_input = base.clone();
        plan_input["planningRound"] = 1.into();
        let plan = &PRESET["plan"];
        let plan_digest = digest(plan);
        let mut receipts = vec![self.role("plan", &plan_input, plan, None)?];
        self.state["activeRound"]["planning"] = project(&self.state["activeRound"], &["feedback"]);
        self.state["activeRound"]["planning"]["round"] = 1.into();
        let mut generation_input = base;
        generation_input["plan"] = plan.clone();
        generation_input["planDigest"] = plan_digest.clone().into();
        overlay(
            &mut generation_input,
            &project(&self.state["activeRound"], &["previousCandidate"]),
        );
        let generated = &PRESET["candidates"][n - 1];
        receipts.push(self.role("generate", &generation_input, generated, None)?);
        let mut candidate = generated.clone();
        candidate["source"] = formalization_source::erase(text(&generated["source"]))?.into();
        self.state["previousCandidate"] = candidate.clone();
        self.state["generatedCandidates"] = n.into();
        self.state["sessions"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap()["candidateCounted"] = true.into();
        self.save(true)?;
        let compiled = compiler::compile(
            &round_dir.join("elaboration"),
            text(&candidate["source"]),
            &self.request,
            &self.env,
            Some(self.deadline.min(Instant::now() + Duration::from_secs(120))),
            self.cancel.clone(),
        )
        .await?;
        self.state["activeRound"]["elaborationDigest"] = digest(&compiled).into();
        self.save(true)?;
        let input_digest =
            digest(&json!({"requestDigest":self.state["requestDigest"],"candidate":candidate}));
        let mut evidence = json!({"schema":"theorem-os.formalization-evidence.v3","status":"approved","authority":"model",
            "method":"independent-backtranslation-and-comparison","execution":"replay","modelInvoked":false,"proofVerified":false,
            "request":self.request,"requestDigest":self.state["requestDigest"],"candidate":candidate,"inputDigest":input_digest,
            "generation":{"input":generation_input,"output":generated},"round":n});
        overlay(
            &mut evidence,
            &project(
                &compiled,
                &[
                    "sourceSha256",
                    "targets",
                    "snapshot",
                    "snapshotDigest",
                    "compilation",
                ],
            ),
        );
        // Only the preset role outputs depend on the script. The panel decision and publication inspect those outputs.
        let script = if n == 2 { "revision" } else { "repair" };
        let mut translation_input = compiled["snapshot"].clone();
        translation_input["snapshotDigest"] = compiled["snapshotDigest"].clone();
        let translation =
            roles::translate(&compiled["snapshot"], &compiled["snapshotDigest"], script)?;
        receipts.push(self.role("backtranslate", &translation_input, &translation, None)?);
        evidence["translationDigest"] = digest(&translation).into();
        evidence["translation"] = translation;
        let mut reviews = Vec::new();
        for config in self.request["workflow"]["reviewers"]
            .as_array()
            .unwrap()
            .clone()
        {
            let id = &config["id"];
            let input = formalization::review_input(&evidence, Some((&json!(plan_digest), id)))?;
            let review = roles::review(&input, script)?;
            receipts.push(self.role("compare", &input, &review, id.as_str())?);
            reviews.push(json!({"review":review,"reviewerId":id}));
        }
        let panel = reviews
            .iter()
            .map(|r| r["review"].clone())
            .collect::<Vec<_>>();
        let decision = structured::agreement(&panel)?;
        let approved = panel.iter().all(|r| r["verdict"] == "approved");
        durable(
            &round_dir.join("reviews.json"),
            &json!({"policy":"all-approve","agreement":if approved{"unanimous-approval"}else{"no-approval"},
            "protocol":"structured-semantic-blind-review-v2-evidence-v1","decision":decision,"reviews":reviews}),
        )?;
        if !approved {
            if decision["verdict"] == "changes_requested" {
                self.state["rejectedCandidates"] = json!([hash(text(&candidate["source"]))]);
            }
            return Err(roles::rejection(&reviews));
        }
        evidence["review"] = panel[0].clone();
        evidence["workflow"] = json!({"schema":"theorem-os.formalization-workflow-evidence.v3","plan":{"input":plan_input,"output":plan,"digest":plan_digest},
            "reviews":reviews,"reviewAgreement":"unanimous","distinctModelConfigurations":1,"profileDigest":self.state["profileDigest"],"selectionPolicy":"first-unanimously-approved"});
        evidence["sessions"] = receipts.into();
        evidence["approvedAt"] = chrono::Utc::now()
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
            .into();
        self.running()?;
        formalization::write_artifact(self.dir, &canonical_json(&evidence))?;
        let directory = self.dir.to_owned();
        tokio::task::spawn_blocking(move || {
            formalization::seed::bootstrap(&directory, None, &std::env::vars().collect())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    async fn execute(&mut self) -> Result<(Value, u8)> {
        self.save(true)?;
        let mut fields = json!({});
        for n in 1..=self.request["maxRounds"].as_u64().unwrap() as usize {
            match self.round(n).await {
                Ok(files) => {
                    fields = files;
                    self.state["status"] = "approved".into();
                    for key in ["feedback", "error", "activeRound"] {
                        self.state.as_object_mut().unwrap().shift_remove(key);
                    }
                    break;
                }
                Err(error) => {
                    self.state["error"] = error.clone().into();
                    if let Some(round) = self.state["activeRound"]["directory"].as_str() {
                        durable(
                            &self.dir.join(round).join("failure.json"),
                            &json!({"round":n,"error":error}),
                        )?;
                    }
                    if self.cancel.stopped()
                        || self.dir.join("artifact").exists()
                        || Instant::now() >= self.deadline
                        || [
                            "formalization_sandbox",
                            "formalization_relay",
                            "formalization_profile",
                            "formalization_build",
                            "formalization_library",
                            "formalization_retrieval",
                            "formalization_checkpoint",
                            "formalization_fidelity_comparison_interrupted",
                            "math_library_catalog_changed",
                            "math_library_catalog_source_changed",
                            "math_library_catalog_environment_changed",
                            "math_model_api_key_missing",
                            "math_codex_transport_closed",
                            "math_codex_rpc_failed",
                            "math_codex_session_binding_mismatch",
                        ]
                        .iter()
                        .any(|code| error.contains(code))
                    {
                        self.state["status"] = "stopped".into();
                        break;
                    }
                    self.state["feedback"] = error.into();
                    self.state
                        .as_object_mut()
                        .unwrap()
                        .shift_remove("activeRound");
                    self.save(true)?;
                }
            }
        }
        if self.state["status"] == "running" {
            self.state["status"] = "exhausted".into();
        }
        self.save(false)?;
        let mut report = authoring::summarize(self.dir, &self.request, &self.state);
        overlay(&mut report, &fields);
        Ok((
            report,
            if self.state["status"] == "approved" {
                0
            } else {
                2
            },
        ))
    }
}
pub(super) fn execute(dir: &Path, root: &Path, manifest: &Path) -> Result<(Value, u8)> {
    if dir.try_exists().map_err(|e| e.to_string())? {
        return Err("formalization_directory_exists".into());
    }
    let manifest = io::resolve(manifest)?;
    build::verify_solver_manifest(&manifest, root).map_err(|e| e.to_string())?;
    let mut request = PRESET["request"].clone();
    request["statementSha256"] = hash(text(&request["statement"])).into();
    request["environmentDigest"] = lean_task::environment_digest("standard").unwrap().into();
    request["buildManifestRef"] = json!(manifest);
    request["buildDigest"] = hash(io::text(&manifest, 8_000_000)?).into();
    request = request::parse(&request)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir.parent().ok_or("math_path_invalid")?)
        .map_err(|e| e.to_string())?;
    mkdir(dir)?;
    frozen(&dir.join("request.json"), &canonical_json(&request))?;
    let env = resume::environment()?;
    let lease = Lease::acquire(dir, "run.lock").map_err(|e| e.to_string())?;
    let state = json!({"schema":"theorem-os.formalization-state.v1","requestDigest":digest(&request),"status":"running","rounds":0,
        "elapsedMs":0,"environmentDigest":digest(&Value::Object(environment::projected(&env))),"profileDigest":digest(&json!("preset-replay")),"sessions":[]});
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(async {
            let mut interrupt = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
            let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
            let (tx, rx) = tokio::sync::watch::channel(false);
            let watcher = tokio::spawn(async move {
                tokio::select! {_=interrupt.recv()=>(),_=term.recv()=>()};
                tx.send_replace(true);
            });
            let start = Instant::now();
            let deadline = start + Duration::from_secs(request["maxRunSeconds"].as_u64().unwrap());
            let mut job = Job {
                dir,
                lease,
                env,
                request,
                state,
                start,
                deadline,
                cancel: Cancellation::new(rx),
            };
            let result = job.execute().await;
            watcher.abort();
            result
        })
}
