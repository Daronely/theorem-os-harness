//! Finalize recorded model reviews under the original build, profile and writer lease.
use super::*;
use crate::{
    build,
    role_host::{self, cli_harness},
};
use std::path::PathBuf;
use std::{future::Future, time::Duration};
use theoremos_lean::worker::Cancellation;
use theoremos_library::{auto, lean_task::current_environment};
use tokio::time::Instant;

pub(super) fn available(flags: &Flags) -> bool {
    if flags.get("execution") != Some(&"model") {
        return false;
    }
    let Some(run) = flags.get("run-directory") else {
        return false;
    };
    let run = Path::new(run);
    let Ok(state) = read(&run.join("state.json"), 64_000_000) else {
        return false;
    };
    if !matches!(
        state["schema"].as_str(),
        Some(
            "theorem-os.formalization-review-state.v1" | "theorem-os.formalization-review-state.v2"
        )
    ) {
        return false;
    }
    if state["status"] == "complete" {
        return true;
    }
    // The last case file is durable before its digest and the terminal status are saved.
    // Choose the native reader only if the whole frozen roster is present. The reader
    // authenticates every receipt against the actual bundle under the run lease.
    let Ok(Some(saved)) = previous(run) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(run.join("receipts")) else {
        return false;
    };
    let names = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect::<std::collections::HashSet<_>>();
    saved["inputDigests"].as_array().is_some_and(|inputs| {
        !inputs.is_empty()
            && inputs.iter().all(|input| {
                input["caseId"]
                    .as_str()
                    .is_some_and(|id| names.contains(&format!("{id}.json")))
            })
    })
}

pub(super) fn version<'a>(flags: &Flags<'a>, saved: Option<&Value>) -> Result<&'a str> {
    let prior = saved.map(|v| {
        if v["schema"] == "theorem-os.formalization-review-run.v2" {
            "v2"
        } else {
            "v1"
        }
    });
    let version = flags.get("protocol").copied().or(prior).unwrap_or("v2");
    if !matches!(version, "v1" | "v2") {
        return Err("--protocol must be v1 or v2".into());
    }
    if prior.is_some_and(|v| v != version) {
        return Err("formalization_review_request_changed".into());
    }
    Ok(version)
}

pub(super) fn active(flags: &Flags) -> bool {
    if flags.get("execution") != Some(&"model") {
        return false;
    }
    let Some(run) = flags.get("run-directory") else {
        return false;
    };
    let Ok(saved) = previous(Path::new(run)) else {
        return false;
    };
    let Ok(version) = version(flags, saved.as_ref()) else {
        return false;
    };
    let requested = flags
        .get("environment")
        .copied()
        .unwrap_or(if version == "v2" { "auto" } else { "mathlib" });
    if !matches!(
        (version, requested),
        (_, "standard" | "mathlib") | ("v2", "auto" | "mathlib-4.8")
    ) {
        return false;
    }
    configuration(flags, saved.as_ref().unwrap_or(&Value::Null), requested).is_ok_and(|config| {
        (cli_harness::selected(&config)
            && auto::sealed_cli_configuration(&config).is_ok_and(|(cli, _)| {
                auto::sealed_responses_configuration(&cli)
                    && (cli["session"]["mode"] != "reported"
                        || build::is_native_manifest(Path::new(s(&config["buildManifestRef"]))))
            }))
            || (role_host::supports(
                &config,
                build::is_native_manifest(Path::new(s(&config["buildManifestRef"]))),
            ) && role_host::sandbox::codex(s(&config["executable"])).is_ok())
    })
}

pub(super) fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
}

pub(super) async fn cancelled() {
    while !STOPPED.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(super) async fn lean_task<T, F>(task: impl FnOnce(Cancellation) -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    cancellable(|receive| task(Cancellation::new(receive))).await
}

pub(super) async fn cancellable<T, F>(
    task: impl FnOnce(tokio::sync::watch::Receiver<bool>) -> F,
) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    let (send, receive) = tokio::sync::watch::channel(false);
    let signal = tokio::spawn(async move {
        cancelled().await;
        send.send_replace(true);
    });
    let result = task(receive).await;
    signal.abort();
    result
}

pub(super) fn deadline() -> Instant {
    // Zero is the frozen workflow time limit. Transport RPCs still enforce their own timeout.
    Instant::now() + Duration::from_secs(365 * 24 * 60 * 60)
}

pub(super) fn observe_attempt(
    state: &mut Value,
    index: usize,
    method: &str,
    data: &Value,
) -> Result<bool> {
    match method {
        "turn/acknowledged" => {
            let id = s(&state["attempts"][index]["id"]);
            review_state::attach_thread(&state["attempts"], id, s(&data["threadId"]))?;
            let a = &mut state["attempts"][index];
            a["threadId"] = data["threadId"].clone();
            a["turnId"] = data["turnId"].clone();
            a["status"] = json!("running");
            if let Some(turn) = a
                .get_mut("turns")
                .and_then(Value::as_array_mut)
                .and_then(|turns| turns.last_mut())
            {
                turn["turnId"] = data["turnId"].clone();
                turn["messageId"] = data["messageId"].clone();
            }
            Ok(true)
        }
        "thread/tokenUsage/updated" if data["tokenUsage"]["total"].is_object() => {
            let a = &mut state["attempts"][index];
            *a = review_state::usage(
                a,
                a["turns"]
                    .as_array()
                    .and_then(|t| t.last())
                    .and_then(|t| t["messageId"].as_str()),
                Some(data["tokenUsage"]["total"].clone()),
            )?;
            Ok(true)
        }
        "relay/settled" => {
            let attempt = &mut state["attempts"][index];
            attempt["isolationReceipt"] = data["isolationReceipt"].clone();
            let message_id = attempt["turns"]
                .as_array()
                .and_then(|turns| turns.last())
                .and_then(|turn| turn["messageId"].as_str())
                .map(str::to_owned);
            if data["usage"].is_object() {
                *attempt = review_state::usage(
                    attempt,
                    message_id.as_deref(),
                    Some(data["usage"].clone()),
                )?;
            }
            if !data["usage"].is_object() || data["accounting"]["incomplete"] == true {
                *attempt = review_state::usage(attempt, message_id.as_deref(), None)?;
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn configuration(flags: &Flags, saved: &Value, env: &str) -> Result<Value> {
    // Only requests with an explicit harness inherit model settings on the CLI.
    let prior = saved["configuration"]
        .get("agentHarness")
        .map(|_| &saved["configuration"]);
    let setting = |flag, key, default: String| -> Result<String> {
        if flags.contains_key(flag) {
            Ok(required(flags, flag)?.to_owned())
        } else {
            Ok(prior
                .and_then(|v| v[key].as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or(default))
        }
    };
    let default_profile = std::env::var("CODEX_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            std::env::home_dir()
                .unwrap_or_default()
                .join(".config/deepscientist/math-sol-codex")
                .to_string_lossy()
                .into_owned()
        });
    let profile = io::absolute(Path::new(&setting("profile", "profile", default_profile)?))?;
    let executable = std::env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "codex".into());
    let model = setting("model", "model", "deepseek-flash".into())?;
    let effort = setting("effort", "effort", "max".into())?;
    if [&model, &effort].into_iter().any(|v| {
        v.trim_matches(theoremos_lean::declarations::whitespace)
            .is_empty()
            || v.encode_utf16().count() > 16_000
    }) {
        return Err("formalization_review_request_changed".into());
    }
    let mut config = json!({
        "execution":"model", "environment":env, "model":model, "effort":effort, "profile":profile,
        "executable":setting("codex","executable",executable)?,
        "buildManifestRef":io::absolute(Path::new(required(flags,"build-manifest")?))?,
    });
    if let Some(prior) = prior {
        config["agentHarness"] = prior["agentHarness"].clone();
    }
    auto::configure_sealed_role(flags, &mut config, &profile)?;
    Ok(config)
}

pub(super) fn binding(config: &Value, root: &Path) -> Result<(String, bool)> {
    let manifest = build::verify_solver_manifest(Path::new(s(&config["buildManifestRef"])), root)
        .map_err(|e| e.to_string())?;
    let build: Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
    let profile = Path::new(s(&config["profile"]));
    io::canonical(profile)?;
    let config_file = profile.join("config.toml");
    let raw =
        if cli_harness::selected(config) && !config_file.try_exists().map_err(|e| e.to_string())? {
            None
        } else {
            Some(io::text(&config_file, 2_000_000)?)
        };
    let table: toml::Table = raw
        .as_deref()
        .map(toml::from_str)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let catalog = match table.get("model_catalog_json").and_then(|v| v.as_str()) {
        None => None,
        Some(file) => {
            let path = PathBuf::from(file);
            if !path.is_absolute() {
                return Err("formalization_review_catalog_path_invalid".into());
            }
            io::canonical(&path)?;
            Some(hash(io::text(&path, 2_000_000)?))
        }
    };
    let mut identity =
        json!({"build":build, "profileSha256":raw.as_deref().map(hash), "catalog":catalog});
    let harness = config.get("agentHarness");
    if let Some(harness) = harness {
        auto::verify_sealed_role(config)?;
        identity["harness"] = json!({"agentHarness":harness});
        if harness["id"] == "codex" {
            identity["harness"]["files"] = Value::Null;
        }
    }
    let native_output = harness.is_none_or(|h| h["id"] == "codex")
        && !matches!(
            table.get("model_provider").and_then(toml::Value::as_str),
            Some("deepseek" | "westlake")
        );
    Ok((digest(&identity), native_output))
}

pub(super) fn role_instructions(base: &str, native_output: bool) -> String {
    if !native_output {
        return base.into();
    }
    let delivery: Value = serde_json::from_str(include_str!(
        "../../../../../resources/workflow-output.json"
    ))
    .unwrap();
    format!("{}\n\n{base}", s(&delivery["nativeDelivery"]))
}

pub(super) fn check_sandbox(
    attempt: &Value,
    env: &Value,
    config: &Value,
    input: String,
    instructions: String,
    schema: String,
) -> Result<()> {
    formal_eval::isolation::check(
        &formal_eval::isolation::ReviewRole {
            toolchain: s(&env["toolchain"]).into(),
            dependency_digest: s(&env["dependencyDigest"]).into(),
            mathlib: !env["mathlibRevision"].is_null(),
            allow_source_packages: false,
            input,
            instructions,
            schema,
            library_digest: None,
            cli_profile_digest: cli_harness::selected(config)
                .then(|| s(&config["agentHarness"]["configurationDigest"]).to_owned()),
        },
        attempt.get("isolationReceipt"),
    )
}

pub(super) fn direct(
    flags: &Flags,
    directory: &Path,
    root: &Path,
    run: &Path,
) -> Result<(Value, u8)> {
    if flags.contains_key("replay") {
        return Err("--replay is not valid for --execution model".into());
    }
    if flags.get("protocol").is_some_and(|v| *v != "v1") {
        return Err("formalization_review_request_changed".into());
    }
    let env = flags.get("environment").copied().unwrap_or("mathlib");
    if !matches!(env, "standard" | "mathlib") {
        return Err("--environment is not supported by --protocol v1".into());
    }
    let prepared = formal_eval::read(directory, root)?;
    io::canonical(run)?;
    if run.starts_with(root) || root.starts_with(run) {
        return Err("formalization_review_directory_must_be_external".into());
    }
    if run.starts_with(directory) || directory.starts_with(run) {
        return Err("formalization_review_run_overlaps_bundle".into());
    }
    let existed = run.try_exists().map_err(|e| e.to_string())?;
    mkdir(run)?;
    let lease = Lease::acquire(run, "run.lock").map_err(|e| e.to_string())?;
    let _signals = Signals::watch();
    let saved = previous(run)?;
    let active = active(flags);
    let config = configuration(flags, saved.as_ref().unwrap_or(&Value::Null), env)?;
    let (execution_binding, native_output) = binding(&config, root)?;
    let adapter = config["agentHarness"]["id"].as_str().unwrap_or("codex");
    let base = s(&legacy::CONTRACT["instructions"]);
    let instructions = role_instructions(
        base,
        native_output
            && saved
                .as_ref()
                .is_none_or(|v| v["outputDelivery"] == "native-schema"),
    );
    let mut cases: Vec<_> = prepared.inputs.keys().cloned().collect();
    cases.sort();
    let mut request = legacy::request(
        &prepared,
        &cases,
        &config,
        &execution_binding,
        adapter,
        &instructions,
    )?;
    match saved.as_ref().map(|v| v.get("outputDelivery")) {
        Some(Some(v)) if v == "file" || v == "native-schema" => {
            request["outputDelivery"] = v.clone()
        }
        Some(None) => {
            request
                .as_object_mut()
                .unwrap()
                .shift_remove("outputDelivery");
        }
        None => (),
        _ => return Err("formalization_review_request_changed".into()),
    }
    let request_text = canonical_json(&request);
    let request_digest = hash(&request_text);
    let request_file = run.join("request.json");
    if saved.is_some() {
        if review_state::read_frozen(&request_file, 32_000_000)? != request_text {
            return Err("formalization_review_request_changed".into());
        }
    } else {
        start_request(run, &request_file, &request_text, existed, active)?;
    }
    let state_file = run.join("state.json");
    let prior = if state_file.try_exists().map_err(|e| e.to_string())? {
        read(&state_file, 64_000_000)?
    } else {
        json!({"schema":"theorem-os.formalization-review-state.v1","requestDigest":request_digest,
            "status":"running","attempts":[],"receipts":{}})
    };
    let mut state = review_state::recover(1, &prior, &request_digest, &cases)?;
    mkdir(&run.join("roles"))?;
    mkdir(&run.join("receipts"))?;
    let environment = current_environment(env).ok_or("lean_task_environment_unavailable")?;
    let mut completed = legacy::recover(
        run,
        &prepared,
        &mut state,
        &request_digest,
        &instructions,
        Some((environment, &config)),
    )?;
    if completed.len() != cases.len() && !active {
        return Err("formalization_review_receipt_missing".into());
    }
    let current = || {
        lease.held().map_err(|e| e.to_string())?;
        if review_state::read_frozen(&request_file, 32_000_000)? != request_text
            || binding(&config, root)?.0 != execution_binding
            || formal_eval::read(directory, root)?.digest != prepared.digest
        {
            return Err("formalization_review_request_changed".into());
        }
        Ok(())
    };
    let decisions_file = run.join("decisions.json");
    let save = |state: &Value, completed: &HashMap<String, Value>| {
        lease.held().map_err(|e| e.to_string())?;
        durable(&state_file, state)?;
        durable(
            &decisions_file,
            &legacy::decisions(&prepared, &cases, completed, config["model"].as_str()),
        )
    };
    let delivery = native_output && request["outputDelivery"] == "native-schema";
    if completed.len() < cases.len() {
        state["status"] = json!("running");
        save(&state, &completed)?;
        for id in &cases {
            if STOPPED.load(Ordering::Relaxed) {
                break;
            }
            if completed.contains_key(id) {
                continue;
            }
            current()?;
            let input = &prepared.inputs[id];
            let output = legacy::execute_model(
                legacy::ModelCase {
                    run,
                    request_digest: &request_digest,
                    input,
                    config: &config,
                    environment,
                    instructions: &instructions,
                    native_output: delivery,
                },
                &mut state,
                &|state| save(state, &completed),
                &current,
            )?;
            if let Some(output) = output {
                completed.insert(id.clone(), output);
            }
            save(&state, &completed)?;
        }
    }
    current()?;
    let (status, code) = if completed.len() == cases.len() {
        ("complete", 0)
    } else if STOPPED.load(Ordering::Relaxed) {
        ("stopped", 130)
    } else {
        ("partial", 2)
    };
    state["status"] = json!(status);
    save(&state, &completed)?;
    let attempts = state["attempts"].as_array().unwrap();
    Ok((
        json!({
            "schema":"theorem-os.formalization-review-run-result.v1", "status":status,
            "directory":run, "bundleDigest":prepared.digest, "requestDigest":request_digest, "execution":"model", "adapter":adapter,
            "modelInvoked":attempts.iter().any(|a| !s(&a["turnId"]).is_empty()),
            "interpretation":"direct-semantic-review-against-supplied-labels", "totalCases":cases.len(),
            "completedCases":completed.len(), "failedOrPendingCases":cases.len() - completed.len(),
            "unknownCases":cases.iter().filter(|id| completed.get(*id).is_none_or(|v| v["verdict"]=="unknown")).count(),
            "attempts":attempts.len(), "decisionsFile":decisions_file, "compilationObserved":false, "timeoutMs":0,
        }),
        code,
    ))
}

pub(super) fn start_request(
    run: &Path,
    file: &Path,
    request: &str,
    existed: bool,
    allowed: bool,
) -> Result<()> {
    if !allowed {
        return Err("formalization_review_request_changed".into());
    }
    if existed
        && fs::read_dir(run)
            .map_err(|e| e.to_string())?
            .any(|r| r.is_err() || r.unwrap().file_name() != "run.lock")
    {
        return Err("formalization_review_run_not_empty".into());
    }
    formal_eval::frozen(file, request)
}

pub(super) fn freeze_output(path: &Path, raw: &str, native: bool) -> Result<()> {
    if native {
        formal_eval::frozen(path, raw)
    } else {
        use std::os::unix::fs::PermissionsExt;
        io::canonical(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o400)).map_err(|e| e.to_string())
    }
}
