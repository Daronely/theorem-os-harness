//! Run the standalone solver behind the workbench's private worker protocol.
pub(crate) mod action;
pub(crate) mod command;
mod control;
mod journal;
pub(crate) mod knowledge;
pub(crate) mod library;
mod observation;
mod rounds;
mod task;

use crate::build;
use serde_json::{Value, json};
use std::{
    env, fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use theoremos_library::{formal_eval::frozen, io as files, lean_task, module_plan, team_profiles};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    process::{Child, Command},
    signal::unix::{SignalKind, signal},
};
use url::Url;

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "math_web_solver_input_invalid";
const MAX_SOURCE: usize = 128 * 1024;
const MAX_RECORD: usize = 64 * 1024 * 1024;

fn string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(INVALID.into())
}

#[derive(Clone)]
struct Input<'a> {
    id: &'a str,
    key: &'a str,
    model: &'a str,
    effort: &'a str,
    environment: &'a str,
    provider: &'a str,
    endpoint: Url,
    team: Option<u64>,
    module_plan: Option<&'a Value>,
    skill: bool,
    skill_loading: Option<&'a str>,
    preferred_profiles: Option<String>,
    expert_cards: Option<&'a Value>,
    max_turns: u64,
    max_seconds: u64,
    max_tokens: u64,
    approve_plan: bool,
}

impl<'a> Input<'a> {
    fn read(request: &'a Value) -> Result<Self> {
        let id = string(request, "id")?;
        let settings = &request["input"];
        let provider = &request["provider"];
        let provider_id = string(provider, "id")?;
        let key = string(settings, "apiKey")?;
        let model = string(settings, "model")?;
        let effort = string(settings, "effort")?;
        let environment = settings["environment"].as_str().unwrap_or("standard");
        let endpoint = Url::parse(string(provider, "baseUrl")?).map_err(|_| INVALID)?;
        let team = match settings.get("nativeTeamCapacity") {
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|value| (2..=8).contains(value))
                    .ok_or(INVALID)?,
            ),
            None => None,
        };
        let approve_plan = settings["planApproval"] == true;
        let module_plan = settings.get("modulePlan");
        let research_mode = settings
            .get("researchMode")
            .map(|v| v.as_str().ok_or(INVALID))
            .transpose()?;
        let skill = team.is_some() || research_mode == Some("skill");
        let skill_loading = settings
            .get("skillLoading")
            .map(|v| v.as_str().ok_or(INVALID))
            .transpose()?;
        let preferred_profiles = &settings["nativeTeamPreferredProfiles"];
        let preferred_profiles = if preferred_profiles.is_null() {
            None
        } else {
            let names = preferred_profiles.as_array().ok_or(INVALID)?;
            if names.is_empty() {
                None
            } else {
                let names = names
                    .iter()
                    .map(|name| name.as_str().filter(|id| !id.contains(',')).ok_or(INVALID))
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                Some(
                    team_profiles::preferences(&names.join(","))
                        .map_err(|_| INVALID)?
                        .join(","),
                )
            }
        };
        let expert_cards = &request["researchConfiguration"]["personalExperts"];
        let expert_cards = if expert_cards.is_null() {
            None
        } else {
            team_profiles::expert_set(expert_cards)
                .map_err(|_| INVALID)?
                .map(|_| expert_cards)
        };
        let bounded = |field: &str, maximum: u64| {
            settings[field]
                .as_u64()
                .filter(|value| *value <= maximum)
                .ok_or(INVALID)
        };
        if !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            || id.len() != 36
            || settings["providerId"] != provider_id
            || provider["harness"]
                .as_str()
                .is_some_and(|value| value != "codex")
            || !(8..=4096).contains(&key.len())
            || !key.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
            || model.len() > 128
            || !model.as_bytes()[0].is_ascii_alphanumeric()
            || !model
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            || !matches!(effort, "low" | "medium" | "high" | "max")
            || !matches!(environment, "standard" | "mathlib")
            || endpoint.host_str().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || if provider_id == "sub2api" {
                model != "deepseek-flash"
                    || effort == "medium"
                    || endpoint.scheme() != "http"
                    || !matches!(endpoint.path(), "/v1" | "/v1/")
            } else {
                endpoint.scheme() != "https"
            }
            || settings["workers"] != 1
            || settings["coordination"] != "independent"
            || settings["portfolioExploration"] == true
            || settings["portfolioSeconds"].as_u64().unwrap_or(0) != 0
            || module_plan.is_some_and(|plan| {
                team.is_some()
                    || !module_plan::valid_plan(plan)
                    || (request["researchConfiguration"]["modulePlan"].is_object()
                        && request["researchConfiguration"]["modulePlan"] != *plan)
            })
            || !matches!(research_mode, None | Some("skill" | "legacy"))
            || !matches!(skill_loading, None | Some("native" | "file"))
            || (!skill && skill_loading.is_some())
            || (team.is_none()
                && (approve_plan || preferred_profiles.is_some() || expert_cards.is_some()))
            || (team.is_some() && research_mode == Some("legacy"))
        {
            return Err(INVALID.into());
        }
        Ok(Self {
            id,
            key,
            model,
            effort,
            environment,
            provider: provider_id,
            endpoint,
            team,
            module_plan,
            skill,
            skill_loading,
            preferred_profiles,
            expert_cards,
            max_turns: bounded("maxTurns", 1_000_000)?,
            max_seconds: bounded("maxRunSeconds", 86_400)?,
            max_tokens: if settings["maxTotalTokens"].is_null() {
                0
            } else {
                bounded("maxTotalTokens", 9_007_199_254_740_991)?
            },
            approve_plan,
        })
    }
}

fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn worker_build() -> Result<(PathBuf, PathBuf)> {
    let root = build::native_root().map_err(err)?;
    let index = env::var_os("THEOREMOS_WORKER_BUILD_NATIVE")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/opt/theoremos-native-build.json".into());
    let manifest = read_json(&index, 32_768)?;
    let manifest = files::resolve(Path::new(string(&manifest, "buildManifestRef")?))?;
    if !build::is_native_manifest(&manifest) {
        return Err("math_web_solver_build_invalid".into());
    }
    build::verify_solver_manifest(&manifest, &root).map_err(err)?;
    Ok((root, manifest))
}

fn read_json(path: &Path, limit: usize) -> Result<Value> {
    serde_json::from_str(&files::text(path, limit)?).map_err(err)
}

fn workspace_root() -> Result<PathBuf> {
    fs::canonicalize(
        env::var_os("THEOREMOS_WORKER_ROOT").map_or_else(|| PathBuf::from("/work"), PathBuf::from),
    )
    .map_err(err)
}

fn write_active(directory: &Path, workspace_root: &Path, id: &str, output: &Path) -> Result<()> {
    let file = workspace_root.join("active-run.json");
    let mut tmp = tempfile::NamedTempFile::new_in(workspace_root).map_err(err)?;
    serde_json::to_writer(
        tmp.as_file_mut(),
        &json!({"schema":"theorem-os.web-active-run.v1","webRunId":id,"directory":directory,"output":output}),
    )
    .map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(file).map_err(err)?;
    fs::File::open(workspace_root)
        .and_then(|dir| dir.sync_all())
        .map_err(err)
}

fn profile(input: &Input<'_>, directory: &Path) -> Result<(&'static str, PathBuf)> {
    let sub2api = input.provider == "sub2api";
    let id = if sub2api { "sub2api" } else { "web_provider" };
    let key = if sub2api {
        "SUB2API_WESTLAKE_API_KEY"
    } else {
        "THEOREMOS_PROVIDER_API_KEY"
    };
    let profile = directory.join("profile");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&profile)
        .map_err(err)?;
    let mut config = json!({
        "model":input.model,"model_provider":id,"model_reasoning_effort":input.effort,
        "model_providers":{(id):{"name":"TheoremOS Web model relay","base_url":input.endpoint.as_str(),
            "wire_api":"responses","env_key":key}}
    });
    if sub2api {
        frozen(
            &profile.join("models.json"),
            include_str!("../role_host/models.json"),
        )?;
        config["model_catalog_json"] = "models.json".into();
    }
    frozen(
        &profile.join("config.toml"),
        &toml::to_string(&config).map_err(err)?,
    )?;
    Ok((key, profile))
}

fn solver(
    input: &Input<'_>,
    directory: &Path,
    request: &Value,
    receipt: &Value,
    output: &Path,
    library: Option<&library::Access>,
) -> Result<Command> {
    let (root, manifest) = worker_build()?;
    let build_root = manifest
        .ancestors()
        .nth(3)
        .ok_or("math_web_solver_build_invalid")?;
    let (key_name, profile) = profile(input, directory)?;
    let math_env = directory.join("math.env");
    frozen(&math_env, "")?;
    let mut cmd = Command::new(env::current_exe().map_err(err)?);
    cmd.current_dir(&root)
        .env_clear()
        .envs(env::vars_os().filter(|(key, _)| {
            key.to_str().is_some_and(|key| {
                matches!(
                    key,
                    "PATH"
                        | "LANG"
                        | "SSL_CERT_FILE"
                        | "TMPDIR"
                        | "ELAN_HOME"
                        | "LAKE_HOME"
                        | "DEEPSCIENTIST_MATH_SANDBOX_BACKEND"
                        | "DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS"
                        | "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"
                        | "THEOREMOS_CODEX_BACKEND_EXECUTABLE"
                        | "DEEPSCIENTIST_MATH_CODEX_EXECUTABLE"
                )
            })
        }))
        .env(
            "HOME",
            env::var_os("HOME").unwrap_or_else(|| "/work/home".into()),
        )
        .env("CODEX_HOME", &profile)
        .env("DEEPSCIENTIST_MATH_ENV_FILE", &math_env)
        .env("THEOREMOS_WEB_SOLVER_PROFILE", "1")
        .env(
            "THEOREMOS_WEB_SOLVER_HIDDEN_ROOTS",
            json!([root, build_root]).to_string(),
        )
        .env(key_name, input.key)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .arg("run")
        .args(["--workspace", string(receipt, "workspaceRoot")?])
        .args(["--task-file", string(receipt, "taskFile")?])
        .args(["--receipt-file", string(receipt, "activeProblemPath")?])
        .arg("--build-manifest")
        .arg(manifest)
        .arg("--output")
        .arg(output)
        .args([
            "--model",
            input.model,
            "--effort",
            input.effort,
            "--workers",
            "1",
            "--no-explanations",
        ])
        .args(["--max-turns", &input.max_turns.to_string()])
        .args(["--max-run-seconds", &input.max_seconds.to_string()])
        .args(["--max-turn-seconds", &input.max_seconds.to_string()])
        .args(["--max-total-tokens", &input.max_tokens.to_string()]);
    if let Some(library) = library {
        cmd.env(
            library::ACCESS_ENV,
            serde_json::to_string(library).map_err(err)?,
        );
    }
    if let Some(plan) = input.module_plan {
        let file = directory.join("module-plan.json");
        frozen(&file, &plan.to_string())?;
        cmd.arg("--module-plan").arg(file);
    }
    let continuation = directory.join("continuation-input.json");
    if continuation.try_exists().map_err(err)? {
        cmd.arg("--continuation-manifest").arg(continuation);
    }
    let prepare = if input.environment == "mathlib" {
        "600"
    } else {
        "120"
    };
    cmd.args([
        "--prepare-timeout-seconds",
        if input.max_seconds == 0 { "0" } else { prepare },
    ]);
    cmd.args([
        "--evaluator-timeout-seconds",
        if input.max_seconds == 0 { "0" } else { "120" },
    ]);
    if input.max_seconds == 0 {
        cmd.args(["--proof-timeout-seconds", "0"]);
    }
    if let Some(loading) = input.skill_loading {
        cmd.args(["--skill-loading", loading]);
    }
    if let Some(team) = input.team {
        cmd.args(["--agent-team", &team.to_string()]);
        if let Some(profiles) = &input.preferred_profiles {
            cmd.args(["--skill-preferred-profiles", profiles]);
        }
        if let Some(cards) = input.expert_cards {
            let file = directory.join("personal-experts.json");
            frozen(&file, &cards.to_string())?;
            cmd.arg("--skill-expert-cards-file").arg(file);
        }
        if input.approve_plan {
            cmd.arg("--plan-approval");
        }
    } else if input.skill {
        cmd.args(["--research-mode", "skill"]);
    }
    if input.environment == "mathlib" {
        let cache = env::var_os("THEOREMOS_WEB_PROOF_CACHE_DIR")
            .unwrap_or_else(|| "/var/tmp/theoremos-web-proof".into());
        cmd.args(["--compiled-mathlib", "--proof-environment-cache-dir"])
            .arg(cache);
        if let Some(seed) = env::var_os("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED") {
            cmd.env("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED", seed);
        }
    }
    if let Some(executable) = request["provider"]["execution"]["executable"].as_str() {
        cmd.args(["--codex", executable]);
    }
    Ok(cmd)
}

fn progress(event: &Value) -> Option<Value> {
    let name = event["event"].as_str()?;
    if name == "web_agent_action" {
        return Some(json!({"type":"action","action":event["action"]}));
    }
    if name == "custom_module_applied" {
        return Some(
            json!({"type":"progress","event":name,"message":"已将自定义策略加入本轮上下文",
            "details":{"moduleId":event["moduleId"],"slot":event["slot"],"mode":event["mode"]}}),
        );
    }
    let text = match name {
        "ready" => "原题与运行环境已固定",
        "preparation_finished" => "题目准备完成",
        "solve_started" => "开始研究",
        "turn_started" => "Agent 正在构造候选",
        "turn_checkpoint" => "当前尝试已记录检查点",
        "proof_check_started" => "正在检查候选证明",
        "proof_checked" => "候选检查完成",
        "candidate_selected" => "已选出候选，准备最终验收",
        "evaluation_started" => "正在独立验收完整原题",
        "evaluation_finished" => "完整原题验收结束",
        "plan_approval_requested" => "研究计划等待你批准，Agent 暂不开始工作",
        "plan_approved" => "研究计划已批准，Agent 开始工作",
        "plan_approval_wait_started" => "等待你确认计划，证明预算已暂停",
        "plan_approval_wait_ended" => "继续本次研究，证明预算恢复计时",
        "worker_failed" => "Agent 会话已停止",
        "finished" => "求解流程结束",
        _ => return None,
    };
    Some(json!({"type":"progress","event":name,"message":text}))
}

fn candidate(directory: &Path, path: &Path) -> Option<String> {
    path.starts_with(directory)
        .then(|| files::text(path, MAX_SOURCE).ok())
        .flatten()
        .filter(|text| !text.is_empty())
}

fn sample(
    directory: &Path,
    runtime: &Path,
    last: &mut String,
    sink: &mut journal::Sink,
) -> Result<()> {
    let path = runtime.join("worktree/generated/problem/Submission.lean");
    if let Some(source) = candidate(directory, &path)
        && source != *last
    {
        *last = source;
        sink.send(&json!({"type":"artifact","artifact":{"source":last,"workerId":"solver","capturedAt":now(),"status":"candidate"}}))?;
    }
    Ok(())
}

fn result(
    input: &Input<'_>,
    directory: &Path,
    receipt: &Value,
    raw: &Value,
    last: &str,
    disconnected: bool,
) -> Result<Value> {
    let status = string(raw, "status")?;
    let mut report = serde_json::Map::new();
    for name in [
        "schema",
        "runId",
        "problemId",
        "status",
        "solution_commit",
        "solver_ready_receipt_valid",
        "completion_signal_valid",
        "evaluator",
        "turns",
        "solveWallMs",
        "solveExecutionMs",
        "solveWaitingMs",
        "usage",
        "winningWorker",
        "workers",
        "teamContributions",
        "reason",
        "tokenBudget",
        "libraryResearch",
        "libraryUsage",
    ] {
        if let Some(value) = raw.get(name) {
            report.insert(name.into(), value.clone());
        }
    }
    let environment = lean_task::current_environment(input.environment).ok_or(INVALID)?;
    let mut environment = environment.as_object().ok_or(INVALID)?.clone();
    environment.retain(|key, _| {
        matches!(
            key.as_str(),
            "id" | "toolchain" | "dependencyDigest" | "mathlibRevision"
        )
    });
    report.insert("environment".into(), environment.into());
    let proof = if status == "evaluated_passed" {
        if raw["completion_signal_valid"] != true || raw["evaluator"]["status"] != "passed" {
            return Err("math_web_solver_result_invalid".into());
        }
        let path =
            Path::new(string(receipt, "workspaceRoot")?).join("generated/problem/Submission.lean");
        let source = candidate(directory, &path).ok_or("math_web_solver_proof_unavailable")?;
        let digest = theoremos_lean::image::hash(&source);
        let results = raw["evaluator"]["verification"]["verification"]["results"]
            .as_array()
            .ok_or("math_web_solver_result_invalid")?;
        if results.is_empty() || results.iter().any(|row| row["proofHash"] != digest) {
            return Err("math_web_solver_result_invalid".into());
        }
        source
    } else {
        if disconnected {
            report.insert("reason".into(), "math_host_disconnected".into());
            report.insert(
                "failure".into(),
                json!({"kind":"network","reason":"math_host_disconnected"}),
            );
        }
        last.to_owned()
    };
    Ok(json!({"type":"result","result":{"status":status,"proof":proof,"report":report}}))
}

async fn stop(child: &mut Child) {
    if let Some(pid) = child.id() {
        unsafe { libc::kill(pid as i32, libc::SIGTERM) };
        if tokio::time::timeout(Duration::from_secs(15), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
    }
}

async fn observe(
    directory: &Path,
    output: &Path,
    id: &str,
    sink: &journal::Sink,
) -> Result<observation::Observation> {
    let (directory, output, id) = (directory.to_owned(), output.to_owned(), id.to_owned());
    let catalog = sink.current_catalog();
    tokio::task::spawn_blocking(move || observation::capture(&directory, &output, &id, catalog))
        .await
        .map_err(err)?
}

struct Attempt {
    directory: PathBuf,
    receipt: Value,
    previous: Option<(String, Value)>,
    round: usize,
    offset: u64,
}

impl Attempt {
    fn publish(
        &self,
        sink: &mut journal::Sink,
        sequence: &mut u64,
        transition: &mut Option<Value>,
        captured: observation::Observation,
    ) -> Result<Value> {
        let mut observation = captured.value;
        let next = observation["sequence"]
            .as_u64()
            .and_then(|next| next.checked_add(self.offset))
            .filter(|next| *next < (1_u64 << 53))
            .ok_or("web_bridge_sequence_invalid")?;
        observation["sequence"] = next.into();
        if let Some((previous, _)) = &self.previous
            && transition.is_none()
        {
            let data = json!({"previousSolverRunId":previous,"solverRunId":observation["solverRunId"],"round":self.round});
            let mut message = data.clone();
            message["type"] = "library_restart".into();
            sink.send(&message)?;
            *transition = Some(data);
        }
        if next > *sequence {
            sink.send(&json!({"type":"observation","observation":observation}))?;
            *sequence = next;
        }
        sink.publish_catalog(captured.catalog)?;
        Ok(observation)
    }
}

struct Finished {
    last: String,
    interrupted: bool,
    disconnected: bool,
    sequence: u64,
}

struct RoundSources<'a> {
    library: Option<&'a library::Access>,
    knowledge: Option<&'a knowledge::Snapshot>,
}

async fn run_round(
    request: &Value,
    input: &Input<'_>,
    control: &control::Control,
    sink: &mut journal::Sink,
    attempt: &Attempt,
    sources: RoundSources<'_>,
    signals: &mut (tokio::signal::unix::Signal, tokio::signal::unix::Signal),
) -> Result<Finished> {
    let directory = &attempt.directory;
    let output = directory.join("result.json");
    let runtime = directory.join("result.json.runtime");
    let mut process = solver(
        input,
        directory,
        request,
        &attempt.receipt,
        &output,
        sources.library,
    )?;
    // Docker mounts /work noexec. Only the host's frozen tool binary needs an executable mount.
    let tools = tempfile::Builder::new()
        .prefix("tmos-web-tools-")
        .tempdir()
        .map_err(err)?;
    process.env("THEOREMOS_WEB_SOLVER_TOOLS", tools.path());
    if let Some(knowledge) = sources.knowledge {
        knowledge.project(tools.path(), &mut process)?;
    }
    let captures = UnixListener::bind(command::socket_path(directory)).map_err(err)?;
    write_active(directory, &workspace_root()?, input.id, &output)?;
    if control.is_disconnected() {
        return Err("math_host_disconnected".into());
    }
    let mut child = process.spawn().map_err(err)?;
    let mut lines = BufReader::new(
        child
            .stdout
            .take()
            .ok_or("math_web_solver_output_unavailable")?,
    );
    let mut last = string(&request["input"], "source")?.to_owned();
    let mut timer = tokio::time::interval(Duration::from_millis(1500));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut line = Vec::new();
    let mut disconnected = false;
    let mut sequence = attempt.offset;
    let mut transition = None;
    let mut interrupted = false;
    let transport = async {
        loop {
            const MAX_EVENT: usize = 1024 * 1024;
            let mut frame = (&mut lines).take((MAX_EVENT - line.len()) as u64);
            tokio::select! {
                _ = control.disconnected() => { disconnected = true; break; }
                _ = signals.0.recv() => { interrupted = true; break; }
                _ = signals.1.recv() => { interrupted = true; break; }
                _ = timer.tick() => {
                    sample(directory, &runtime, &mut last, sink)?;
                    if let Ok(observation) = observe(directory, &output, input.id, sink).await {
                        attempt.publish(sink, &mut sequence, &mut transition, observation)?;
                    }
                }
                accepted = captures.accept() => {
                    let (mut stream, _) = accepted.map_err(err)?;
                    let reply = match observe(directory, &output, input.id, sink).await {
                        Ok(observation) => {
                            let observation = attempt.publish(sink, &mut sequence, &mut transition, observation)?;
                            sink.capture_reply(observation, transition.as_ref())
                        }
                        Err(error) => Err(error),
                    }.unwrap_or_else(|_| json!({"id":"capture","status":"rejected","reason":"math_web_capture_unavailable"}));
                    // A disconnected reader must not delay solving or other commands.
                    tokio::spawn(async move {
                        let bytes = reply.to_string();
                        let _ = tokio::time::timeout(Duration::from_secs(5), stream.write_all(bytes.as_bytes())).await;
                    });
                }
                size = frame.read_until(b'\n', &mut line) => {
                    let size = size.map_err(err)?;
                    if line.is_empty() { return child.wait().await.map(|_| ()).map_err(err); }
                    if line.last() != Some(&b'\n') {
                        if line.len() == MAX_EVENT || size == 0 {
                            return Err("math_web_solver_event_invalid".into());
                        }
                        continue;
                    }
                    if let Ok(event) = serde_json::from_slice::<Value>(&line)
                        && let Some(message) = progress(&event)
                    {
                        sink.send(&message)?;
                    }
                    line.clear();
                }
            }
        }
        Ok::<_, String>(())
    }
    .await;
    if child.id().is_some() {
        stop(&mut child).await;
    }
    transport?;
    sample(directory, &runtime, &mut last, sink)?;
    if let Ok(observation) = observe(directory, &output, input.id, sink).await {
        attempt.publish(sink, &mut sequence, &mut transition, observation)?;
    }
    if disconnected && !output.is_file() {
        return Err("math_host_disconnected".into());
    }
    Ok(Finished {
        last,
        interrupted,
        disconnected,
        sequence,
    })
}

async fn solve(
    request: &Value,
    input: &Input<'_>,
    control: &control::Control,
    sink: &mut journal::Sink,
) -> Result<Value> {
    let workspace_root = workspace_root()?;
    let new_directory = || {
        tempfile::Builder::new()
            .prefix("run-")
            .tempdir_in(&workspace_root)
            .map_err(err)
    };
    let directory = new_directory()?;
    let knowledge = knowledge::Snapshot::freeze(directory.path(), request)?;
    let task_request = request.clone();
    let (directory, receipt, library) = tokio::task::spawn_blocking(move || {
        let (receipt, library) = task::prepare(directory.path(), &task_request)?;
        task::continuation(directory.path(), &task_request, &receipt)?;
        Ok::<_, String>((directory, receipt, library))
    })
    .await
    .map_err(err)??;
    let (original, original_task, mut digest) = rounds::contract(&receipt)?;
    let mut attempt = Attempt {
        directory: directory.keep(),
        receipt,
        previous: None,
        round: 0,
        offset: 0,
    };
    let history_directory = attempt.directory.clone();
    let mut limits = input.clone();
    let mut signals = (
        signal(SignalKind::terminate()).map_err(err)?,
        signal(SignalKind::interrupt()).map_err(err)?,
    );
    let mut history = rounds::History::default();
    loop {
        let finished = run_round(
            request,
            &limits,
            control,
            sink,
            &attempt,
            RoundSources {
                library: library.as_ref(),
                knowledge: knowledge.as_ref(),
            },
            &mut signals,
        )
        .await?;
        let output = attempt.directory.join("result.json");
        let mut raw = read_json(&output, MAX_RECORD)?;
        if let Some(access) = library.as_ref() {
            let runtime = attempt.directory.join("result.json.runtime");
            let state = read_json(&runtime.join("state.json"), MAX_RECORD)?;
            history.record(
                &raw,
                &state,
                &digest,
                attempt
                    .previous
                    .as_ref()
                    .map(|(id, names)| (id.as_str(), names)),
            )?;
            if raw["status"] == "library_requested" {
                if finished.disconnected || finished.interrupted || control.is_disconnected() {
                    raw["status"] = "limit_reached".into();
                    raw["reason"] = if finished.disconnected || control.is_disconnected() {
                        "math_host_disconnected"
                    } else {
                        "math_run_stopped"
                    }
                    .into();
                } else {
                    let worktree = Path::new(string(&raw["libraryRequest"], "worktree")?);
                    if worktree != runtime.join("worktree")
                        || state["worktree"].as_str().map(Path::new) != Some(worktree)
                        || files::resolve(worktree)? != worktree
                        || !state["solveStartedAt"].is_u64()
                        || !state["solveFinishedAt"].is_u64()
                    {
                        return Err("math_library_request_worker_changed".into());
                    }
                    let next = library::request::resolve(
                        &state["problem"],
                        &raw["libraryRequest"]["request"],
                        access,
                        worktree,
                    )
                    .await?;
                    let summary = history.rounds.last_mut().unwrap();
                    summary["libraryRequest"] = next.request.clone();
                    summary["librarySelection"] = next.selection;
                    match history.next(input) {
                        Err(reason) => {
                            raw["status"] = "limit_reached".into();
                            raw["reason"] = reason.into();
                        }
                        Ok(remaining) => {
                            history
                                .collect(&attempt.directory, &runtime, &state, limits.approve_plan)
                                .await?;
                            let directory = new_directory()?;
                            let task_request = request.clone();
                            let (directory, receipt) = tokio::task::spawn_blocking(move || {
                                let receipt = task::seed(
                                    directory.path(),
                                    &task_request,
                                    None,
                                    Some(next.pack),
                                )?;
                                Ok::<_, String>((directory, receipt))
                            })
                            .await
                            .map_err(err)??;
                            let (contract, task, new_digest) = rounds::contract(&receipt)?;
                            if contract != original || task != original_task {
                                return Err("math_library_request_original_changed".into());
                            }
                            history.freeze(directory.path(), &task, &new_digest)?;
                            let round = attempt.round + 1;
                            let mut report = json!({
                                "pending":{
                                    "round":round,"previousSolverRunId":state["runId"],"problemReceiptDigest":new_digest,
                                    "selection":history.rounds.last().unwrap()["librarySelection"],"request":next.request,
                                }
                            });
                            history.report(&mut report, input.max_tokens);
                            journal::durable(
                                &history_directory,
                                "library-research.json",
                                report.to_string().as_bytes(),
                            )
                            .map_err(err)?;
                            attempt = Attempt {
                                directory: directory.keep(),
                                receipt,
                                previous: Some((
                                    string(&state, "runId")?.to_owned(),
                                    next.request["names"].clone(),
                                )),
                                round,
                                offset: finished.sequence,
                            };
                            digest = new_digest;
                            limits = remaining;
                            sink.send(&json!({"type":"progress","event":"library_continuation_started","message":format!("已装入请求的库依赖，保留原题与研究材料，开始第 {} 轮。", round + 1)}))?;
                            continue;
                        }
                    }
                }
            }
            history.report(&mut raw, input.max_tokens);
            raw["libraryUsage"] = access.usage(&state["problem"], &raw, attempt.round)?;
            journal::durable(
                &history_directory,
                "library-research.json",
                raw.to_string().as_bytes(),
            )
            .map_err(err)?;
        }
        return result(
            input,
            &attempt.directory,
            &attempt.receipt,
            &raw,
            &finished.last,
            finished.disconnected,
        );
    }
}

pub(crate) fn run(args: &[String]) -> Result<u8> {
    if !args.is_empty() {
        return Err(INVALID.into());
    }
    let parsed = control::read_request();
    let (request, control) = match &parsed {
        Ok(request) => request,
        Err(_) => {
            println!(
                "{}",
                json!({"type":"error","message":"运行输入无效或环境无法初始化。","failure":{"kind":"protocol","reason":INVALID}})
            );
            return Ok(1);
        }
    };
    let input = match Input::read(request) {
        Ok(input) => input,
        Err(_) => {
            println!(
                "{}",
                json!({"type":"error","message":"运行输入无效或环境无法初始化。","failure":{"kind":"protocol","reason":INVALID}})
            );
            return Ok(1);
        }
    };
    let journal = env::var_os("THEOREMOS_WORKER_JOURNAL").map(PathBuf::from);
    let mut sink = journal::Sink::new(
        input.id,
        input.key,
        journal.as_deref(),
        request["observationSourceRefs"] == true,
    )?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(err)?;
    match rt.block_on(solve(request, &input, control, &mut sink)) {
        Ok(message) => {
            sink.send(&message)?;
            Ok(0)
        }
        Err(error) => {
            let (kind, reason) = match error.as_str() {
                "math_host_disconnected" => ("network", "math_host_disconnected"),
                "formalization_binding_missing" | "formalization_binding_changed" => {
                    ("source", "math_web_formalization_binding_invalid")
                }
                "math_web_continuation_binding_invalid" => {
                    ("source", "math_web_continuation_binding_invalid")
                }
                knowledge::INVALID => ("source", knowledge::INVALID),
                _ => ("unknown", "math_web_solver_failed"),
            };
            let failure = json!({"kind":kind,"reason":reason});
            sink.send(&json!({"type":"error","message":"运行未能完成。请检查 Lean 原题、模型服务配置与隔离环境。","failure":failure}))?;
            Ok(1)
        }
    }
}
