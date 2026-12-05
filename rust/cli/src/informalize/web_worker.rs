//! Run one Web explanation in its disposable worker using the existing stdin and JSONL contract.
mod checkpoint;

use super::{
    Result, arr, build, hash, informalization, io, mkdir, read_artifact, read_json, resume, text,
    workflow,
};
use crate::role_host::Gateway;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    env, fs,
    io::{Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::LazyLock,
    time::Duration,
};
use theoremos_lean::{configuration::canonical_json, environment};
use theoremos_solver::sub2api_auth::{Credential, Source};
use url::Url;

const MAX_MESSAGE: usize = 32 * 1024 * 1024;
const INVALID: &str = "explanation_input_invalid";
const RETRY_LIMIT: &str = "informalization_role_retries_exhausted";
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    id: String,
    proof: String,
    target: String,
    language: String,
    environment: String,
    model: String,
    effort: String,
    api_key: String,
    provider: Provider,
    max_run_seconds: u64,
    max_total_tokens: u64,
    max_rounds_per_batch: u64,
    auditors: u64,
    checkpoint: Option<checkpoint::Checkpoint>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Provider {
    id: String,
    name: String,
    base_url: String,
    harness: Option<String>,
    execution: Option<Execution>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Execution {
    executable: Option<String>,
}

impl Input {
    fn read() -> Result<Self> {
        let mut data = Vec::new();
        std::io::stdin()
            .lock()
            .take((MAX_MESSAGE + 4 * 1024 * 1024 + 1) as u64)
            .read_to_end(&mut data)
            .map_err(|_| INVALID)?;
        if data.len() > MAX_MESSAGE + 4 * 1024 * 1024 {
            return Err("explanation_input_too_large".into());
        }
        let input: Self = serde_json::from_slice(&data).map_err(|_| INVALID)?;
        static UUID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("(?i)^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$").unwrap()
        });
        if !UUID.is_match(&input.id)
            || input.proof.is_empty()
            || input.proof.encode_utf16().count() > 512 * 1024
            || input.target.is_empty()
            || input.target.encode_utf16().count() > 512
            || !matches!(input.language.as_str(), "zh" | "en")
            || !matches!(input.environment.as_str(), "standard" | "mathlib")
            || input.model != "deepseek-flash"
            || !matches!(input.effort.as_str(), "low" | "high" | "max")
            || !(8..=4096).contains(&input.api_key.len())
            || !input
                .api_key
                .bytes()
                .all(|byte| matches!(byte, 0x21..=0x7e))
            || input.provider.id != "sub2api"
            || input.provider.name.encode_utf16().count() > 200
            || input.provider.base_url.encode_utf16().count() > 512
            || input
                .provider
                .harness
                .as_deref()
                .is_some_and(|h| h != "codex")
            || input
                .provider
                .executable()
                .is_some_and(|p| p.is_empty() || p.encode_utf16().count() > 4096)
            || input.max_run_seconds > 86_400
            || input.max_total_tokens > MAX_SAFE_INTEGER
            || input.max_rounds_per_batch > 20
            || !(1..=5).contains(&input.auditors)
        {
            return Err(INVALID.into());
        }
        Ok(input)
    }
}

impl Provider {
    fn executable(&self) -> Option<&str> {
        self.execution.as_ref()?.executable.as_deref()
    }

    fn endpoint(&self) -> Result<Url> {
        let invalid = "explanation_provider_unsupported";
        let mut url = Url::parse(&self.base_url).map_err(|_| invalid)?;
        if url.scheme() != "http"
            || url.host().is_none()
            || !matches!(url.path(), "/v1" | "/v1/")
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid.into());
        }
        url.set_path("/v1/responses");
        Ok(url)
    }
}

fn send(message: &Value, key: &str) -> Result<()> {
    let line = message.to_string();
    if line.len() >= MAX_MESSAGE {
        return Err("explanation_result_too_large".into());
    }
    if !key.is_empty() {
        let escaped = serde_json::to_string(key).map_err(|_| "explanation_failed")?;
        if line.contains(key) || line.contains(&escaped[1..escaped.len() - 1]) {
            return Err("explanation_result_contains_credential".into());
        }
    }
    writeln!(std::io::stdout().lock(), "{line}")
        .map_err(|_| "explanation_output_unavailable".into())
}

fn stop_reason(status: &str, error: &str) -> (&'static str, String) {
    if status == "exhausted" || error.starts_with("informalization_rounds_exhausted") {
        return ("exhausted", "informalization_rounds_exhausted".into());
    }
    for (prefix, state, reason) in [
        (
            "math_total_token_limit",
            "exhausted",
            "explanation_token_limit",
        ),
        (
            "informalization_token_limit",
            "exhausted",
            "explanation_token_limit",
        ),
        (
            "informalization_time_limit",
            "exhausted",
            "informalization_time_limit",
        ),
        (
            "math_model_usage_unavailable",
            "error",
            "explanation_usage_unavailable",
        ),
    ] {
        if error.starts_with(prefix) {
            return (state, reason.into());
        }
    }
    let code = error
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit() && c != '_')
        .next()
        .unwrap_or_default();
    for prefix in ["explanation_", "informalization_"] {
        if code
            .strip_prefix(prefix)
            .is_some_and(|s| (1..=80).contains(&s.len()))
        {
            return ("error", code.into());
        }
    }
    for prefix in ["formalization_", "math_"] {
        if let Some(name) = code
            .strip_prefix(prefix)
            .filter(|s| (1..=60).contains(&s.len()))
        {
            return ("error", format!("explanation_{name}"));
        }
    }
    ("error", "explanation_failed".into())
}

fn override_path(name: &str, default: impl FnOnce() -> PathBuf) -> PathBuf {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map_or_else(default, PathBuf::from)
}

fn run_directory(
    input: &Input,
    scratch: &Path,
    root: &Path,
    endpoint: &Url,
) -> Result<(Value, environment::Env)> {
    let index = override_path("THEOREMOS_WORKER_BUILD", || {
        "/opt/theoremos-native-build.json".into()
    });
    let manifest = read_json(&index, 32_768)?;
    let manifest = io::resolve(Path::new(text(&manifest["buildManifestRef"])))?;
    build::verify_solver_manifest(&manifest, root).map_err(|e| e.to_string())?;
    let project = scratch.join("project");
    let profile = scratch.join("profile");
    mkdir(&project)?;
    mkdir(&profile)?;
    // This descriptor is bound to the request for restart. The bearer is held by the private relay in memory.
    theoremos_library::formal_eval::frozen(
        &profile.join("config.toml"),
        &format!(
            "model_provider = \"sub2api\"\n\n[model_providers.sub2api]\nbase_url = \"{endpoint}\"\n"
        ),
    )?;
    let proof = project.join("Submission.lean");
    theoremos_library::formal_eval::frozen(&proof, &input.proof)?;
    let env_file = scratch.join("math.env");
    theoremos_library::formal_eval::frozen(&env_file, "")?;
    let mut env = environment::projected(
        &env::vars()
            .map(|(name, value)| (name, Value::String(value)))
            .collect(),
    );
    let env_file = env_file.to_str().ok_or("math_path_invalid")?;
    env.insert("DEEPSCIENTIST_MATH_ENV_FILE".into(), env_file.into());
    let env = environment::resolve(env, env_file, &[])?;

    let executable = input
        .provider
        .executable()
        .map(str::to_owned)
        .or_else(|| {
            env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| "codex".into());
    let role = json!({"model":input.model,"effort":input.effort,"profile":profile,"executable":executable});
    let auditors: Vec<_> = (1..=input.auditors)
        .map(|number| {
            let mut auditor = role.clone();
            auditor["id"] = format!("auditor-{number}").into();
            auditor
        })
        .collect();
    let proof_id: String = Regex::new("[^A-Za-z0-9_-]+")
        .unwrap()
        .replace_all(&input.target, "_")
        .chars()
        .take(128)
        .collect();
    let request = informalization::prepare(
        &scratch.join("run"),
        &json!({
            "proofId":proof_id,"proofFile":proof,"projectRoot":project,"target":input.target,
            "environment":input.environment,"statement":null,"language":input.language,
            "alignment":"lean-phrase-alignment-v2","explanationPolicy":"mathematical-steps-v2",
            "outlinePolicy":"proof-outline-v1","writer":role,"auditors":auditors,
            "batching":{"maxUnits":12,"maxSourceBytes":60_000},
            "maxRoundsPerBatch":input.max_rounds_per_batch,"maxRunSeconds":input.max_run_seconds,
            "maxTurnSeconds":0,"maxCompileSeconds":0,"maxTotalTokens":input.max_total_tokens,
            "buildManifestRef":manifest,
        }),
    )?;
    Ok((request, env))
}

async fn explain(mut input: Input) -> Result<Value> {
    let gateway = Gateway {
        endpoint: input.provider.endpoint()?,
        credential: Rc::new(Credential::new(Source::Environment(Some(
            input.api_key.clone(),
        )))),
    };
    let root = build::native_root().map_err(|e| e.to_string())?;
    let scratch = fs::canonicalize(override_path("THEOREMOS_EXPLAIN_ROOT", env::temp_dir))
        .map_err(|e| e.to_string())?
        .join("explanation");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&scratch)
        .map_err(|e| e.to_string())?;
    let (request, environment) = run_directory(&input, &scratch, &root, &gateway.endpoint)?;
    let digest = hash(canonical_json(&request));
    let directory = scratch.join("run");
    let restored = input
        .checkpoint
        .take()
        .map(|checkpoint| checkpoint::restore(&directory, &digest, &checkpoint))
        .transpose()?
        .unwrap_or(false);
    let frozen = informalization::read(&directory)?;
    let last_progress = RefCell::new(json!({"phase":"preparing"}));
    let send_progress = |value: &Value| {
        let _ = send(&json!({"type":"progress","progress":value}), &input.api_key);
    };
    let progress = |next: &str, state: &Value| {
        let mut update = last_progress.borrow_mut();
        if !next.is_empty() {
            update["phase"] = next.into();
        }
        let batches = arr(&state["batches"]);
        if !batches.is_empty() {
            update["batches"] = batches.len().into();
            update["approvedBatches"] = batches
                .iter()
                .filter(|batch| batch["status"] == "approved")
                .count()
                .into();
            if let Some(round) = batches
                .iter()
                .find(|batch| batch["open"] == true)
                .and_then(|batch| batch["rounds"].as_u64())
            {
                update["round"] = round.into();
            }
        }
        if state["sessions"].is_array() {
            update["tokens"] = resume::token_budget(&request, state)["reportedTotalTokens"]
                .as_f64()
                .unwrap_or_default()
                .into();
            update["modelRequestFailures"] = arr(&state["sessions"])
                .iter()
                .filter(|role| workflow::retryable_code(text(&role["failureDiagnostic"]["code"])))
                .count()
                .into();
        }
        send_progress(&update);
    };
    let execute = || async {
        let work = workflow::execute_with_signals(
            &directory,
            &root,
            &frozen,
            Some(workflow::WebExecution {
                gateway: &gateway,
                environment: &environment,
                progress: &progress,
            }),
        );
        tokio::pin!(work);
        let period = Duration::from_secs(10);
        let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = heartbeat.tick() => send_progress(&last_progress.borrow()),
            }
        }
    };
    let mut report = execute().await;
    if restored
        && report
            .as_ref()
            .is_err_and(|error| error == "informalization_resume_identity_changed")
    {
        fs::remove_file(directory.join("state.json")).map_err(|e| e.to_string())?;
        fs::remove_file(directory.join("outline.json")).map_err(|e| e.to_string())?;
        if directory.join("batches").exists() {
            fs::remove_dir_all(directory.join("batches")).map_err(|e| e.to_string())?;
        }
        report = execute().await;
    }
    let report = report?;
    if report["status"] == "approved" {
        let (evidence, _) = read_artifact(&directory.join("artifact"), &digest)?;
        return Ok(json!({"type":"result","status":"approved","evidence":evidence}));
    }
    let (status, reason) = stop_reason(text(&report["status"]), text(&report["error"]));
    let mut result = json!({"type":"result","status":status,"reason":reason});
    if reason == RETRY_LIMIT
        && let Ok(Some(checkpoint)) = checkpoint::capture(&directory, &input.api_key)
    {
        result["checkpoint"] = serde_json::to_value(checkpoint).map_err(|e| e.to_string())?;
    }
    Ok(result)
}

pub(crate) fn run(args: &[String]) -> Result<u8> {
    let execute = || {
        if !args.is_empty() {
            return Err(INVALID.into());
        }
        let input = Input::read()?;
        let key = input.api_key.clone();
        send(
            &json!({"type":"progress","progress":{"phase":"preparing"}}),
            &key,
        )?;
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| "explanation_runtime_unavailable")?
            .block_on(explain(input))?;
        send(&result, &key)
    };
    match execute() {
        Ok(()) => Ok(0),
        Err(error) => {
            let (status, reason) = stop_reason("stopped", &error);
            send(
                &json!({"type":"result","status":status,"reason":reason}),
                "",
            )?;
            Ok(1)
        }
    }
}
