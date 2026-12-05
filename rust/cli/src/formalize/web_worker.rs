//! Run a Web authoring request in its disposable container.
use super::{
    Result, online, web_worker_audit,
    web_worker_input::{self as wire, Common, Generate, Input},
    web_worker_prepare,
};
use crate::{
    build,
    role_host::{Gateway, WebProvider},
    startup::responses_relay::RoleRequests,
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use theoremos_lean::environment::{self, Env};
use theoremos_library::{formal_eval::frozen, formalization, io};
use theoremos_solver::sub2api_auth::{Credential, Source};

pub(super) fn send(message: &Value, key: &str) -> Result<()> {
    let mut line = serde_json::to_string(message).map_err(|error| error.to_string())?;
    if !key.is_empty() {
        let encoded = serde_json::to_string(key).map_err(|error| error.to_string())?;
        line = line.replace(&encoded[1..encoded.len() - 1], "[REDACTED]");
    }
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{line}")
        .and_then(|_| stdout.flush())
        .map_err(|error| error.to_string())
}

fn stop(status: &str, error: &str, timed_out: bool) -> Value {
    let (status, reason) = if error.starts_with("math_total_token_limit")
        || error.starts_with("formalization_token_limit")
    {
        ("exhausted", "formalization_token_limit")
    } else if timed_out || error.starts_with("formalization_time_limit") {
        ("exhausted", "formalization_time_limit")
    } else if status == "exhausted" {
        ("exhausted", "formalization_rounds_exhausted")
    } else {
        let code = error
            .split(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_'))
            .next()
            .unwrap_or_default();
        let reason = if ["formalization_", "math_", "lean_task_"]
            .into_iter()
            .any(|prefix| {
                code.strip_prefix(prefix)
                    .is_some_and(|name| (1..=100).contains(&name.len()))
            }) {
            code
        } else {
            "formalization_failed"
        };
        ("error", reason)
    };
    json!({"type":"result","status":status,"reason":reason})
}

fn manifest() -> Result<PathBuf> {
    let index = ["THEOREMOS_WORKER_BUILD_NATIVE", "THEOREMOS_WORKER_BUILD"]
        .into_iter()
        .find_map(|name| env::var_os(name).filter(|path| !path.is_empty()))
        .map_or_else(
            || PathBuf::from("/opt/theoremos-native-build.json"),
            PathBuf::from,
        );
    let index: Value = serde_json::from_str(&io::text(&index, 32_768)?)
        .map_err(|_| "formalization_web_build_invalid")?;
    let manifest = index["buildManifestRef"]
        .as_str()
        .ok_or("formalization_web_build_invalid")?;
    let manifest = io::resolve(Path::new(manifest))?;
    if !build::is_native_manifest(&manifest) {
        return Err("formalization_web_build_invalid".into());
    }
    Ok(manifest)
}

fn worker_environment(
    common: &Common,
    scratch: &Path,
) -> Result<(WebProvider, Env, PathBuf, String)> {
    let profile = scratch.join("profile");
    fs::create_dir(&profile).map_err(|error| error.to_string())?;
    let mut endpoint = common.provider.url()?;
    let credential = Rc::new(Credential::new(Source::Environment(Some(
        common.api_key.clone(),
    ))));
    let provider = if common.provider.id == "sub2api" {
        endpoint.set_path("/v1/responses");
        frozen(
            &profile.join("config.toml"),
            "model_provider = \"sub2api\"\n",
        )?;
        WebProvider::Gateway(Gateway {
            endpoint,
            credential,
        })
    } else {
        let base = toml::Value::String(endpoint.to_string());
        let model = toml::Value::String(common.model.clone());
        frozen(
            &profile.join("config.toml"),
            &format!(
                "model = {model}\nmodel_provider = \"web_provider\"\n\n[model_providers.web_provider]\nbase_url = {base}\nwire_api = \"responses\"\nenv_key = \"THEOREMOS_PROVIDER_API_KEY\"\n"
            ),
        )?;
        endpoint
            .path_segments_mut()
            .map_err(|_| "formalization_input_invalid")?
            .pop_if_empty()
            .push("responses");
        WebProvider::Https {
            endpoint,
            credential,
        }
    };
    let env_file = scratch.join("math.env");
    frozen(&env_file, "")?;
    let mut propagated = environment::projected(
        &env::vars()
            .map(|(name, value)| (name, value.into()))
            .collect(),
    );
    let env_file = env_file.to_str().ok_or("math_path_invalid")?;
    propagated.insert("DEEPSCIENTIST_MATH_ENV_FILE".into(), env_file.into());
    let environment = environment::resolve(propagated, env_file, &[])?;
    let executable = common
        .provider
        .executable()
        .map(str::to_owned)
        .or_else(|| {
            env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .unwrap_or_else(|| "codex".into());
    Ok((provider, environment, profile, executable))
}

async fn generate(input: Generate, scratch: &Path) -> Result<Value> {
    let common = &input.common;
    let started = Instant::now();
    let root = build::native_root().map_err(|error| error.to_string())?;
    let manifest = manifest()?;
    let (provider, environment, profile, executable) = worker_environment(common, scratch)?;
    let directory =
        web_worker_prepare::prepare(&input, scratch, &root, &manifest, &profile, &executable)?;
    let request = formalization::request::read(&directory)?;
    let last = RefCell::new(json!({"phase":"preparing"}));
    let progress = |phase: &str, state: &Value| {
        let mut next = last.borrow().clone();
        if !phase.is_empty() {
            next["phase"] = phase.into();
        }
        if let Some(round) = state["rounds"].as_u64() {
            next["round"] = round.into();
        }
        let summary = formalization::run::summarize(&directory, &request, state);
        if let Some(tokens) = summary["tokenBudget"]["reportedTotalTokens"].as_f64() {
            next["tokens"] = tokens.into();
        }
        if next != *last.borrow() {
            let _ = send(&json!({"type":"progress","progress":next}), &common.api_key);
            *last.borrow_mut() = next;
        }
    };
    let compiled = |candidate| {
        send(
            &json!({"type":"compiled","candidate":candidate}),
            &common.api_key,
        )
    };
    let activity = |step| {
        let _ = send(
            &json!({"type":"activity","activity":{"type":"step","step":step}}),
            &common.api_key,
        );
    };
    let budget = RoleRequests::budget(common.max_total_tokens);
    let work = online::execute_async(
        &directory,
        &root,
        Some(online::WebExecution {
            provider: &provider,
            environment: &environment,
            budget: &budget,
            progress: &progress,
            compiled: &compiled,
            activity: &activity,
        }),
    );
    tokio::pin!(work);
    let period = Duration::from_secs(10);
    let mut heartbeat = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    let (report, _) = loop {
        tokio::select! {
            value = &mut work => break value?,
            _ = heartbeat.tick() => { send(&json!({"type":"progress","progress":*last.borrow()}), &common.api_key)?; }
        }
    };
    if report["status"] == "approved" {
        let evidence = formalization::read_artifact(&directory.join("artifact"))?;
        return Ok(json!({"type":"result","status":"approved","evidence":evidence}));
    }
    let result = stop(
        report["status"].as_str().unwrap_or_default(),
        report["tokenBudget"]["reason"]
            .as_str()
            .or_else(|| report["error"].as_str())
            .unwrap_or_default(),
        common.max_run_seconds > 0
            && started.elapsed() >= Duration::from_secs(common.max_run_seconds),
    );
    activity(json!({
        "step":"stopped", "round":report["rounds"].as_u64().unwrap_or(0).max(1), "reason":result["reason"],
    }));
    Ok(result)
}

fn execute(work: impl AsyncFnOnce(&Path) -> Result<Value>) -> Result<Value> {
    let parent = fs::canonicalize(env::temp_dir()).map_err(|error| error.to_string())?;
    let scratch = tempfile::Builder::new()
        .prefix("formalize-")
        .tempdir_in(parent)
        .map_err(|error| error.to_string())?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(work(scratch.path()))
}

pub(crate) fn run(args: &[String]) -> Result<u8> {
    if !args.is_empty() {
        return Err("formalization_input_invalid".into());
    }
    let mut bytes = Vec::new();
    let input = std::io::stdin()
        .lock()
        .take((wire::MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "formalization_input_invalid".into())
        .and_then(|_| wire::parse(&bytes));
    drop(bytes);
    match input {
        Ok(Input::Generate(input)) => {
            let key = input.common.api_key.clone();
            send(
                &json!({"type":"progress","progress":{"phase":"preparing"}}),
                &key,
            )?;
            let result = execute(async |scratch| generate(input, scratch).await);
            match result {
                Ok(result) => {
                    send(&result, &key)?;
                    Ok(0)
                }
                Err(error) => {
                    send(&stop("error", &error, false), &key)?;
                    Ok(1)
                }
            }
        }
        Ok(Input::Audit(audit)) => {
            let key = audit.common.api_key.clone();
            let result = execute(async |scratch| {
                audit.check_binding()?;
                let root = build::native_root().map_err(|error| error.to_string())?;
                build::verify_solver_manifest(&manifest()?, &root)
                    .map_err(|error| error.to_string())?;
                let (provider, environment, _, executable) =
                    worker_environment(&audit.common, scratch)?;
                web_worker_audit::run(audit, scratch, provider, environment, executable).await
            });
            match result {
                Ok(result) => {
                    send(&result, &key)?;
                    Ok(0)
                }
                Err(error) => {
                    send(
                        &json!({"type":"audit-error","reason":stop("error", &error, false)["reason"]}),
                        &key,
                    )?;
                    Ok(1)
                }
            }
        }
        Err(error) => {
            send(&stop("error", &error, false), "")?;
            Ok(1)
        }
    }
}
