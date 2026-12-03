//! Finalize recorded model reviews under the original build, profile and writer lease.
use super::*;
use crate::build;
use std::path::PathBuf;
use theoremos_library::{auto, lean_task::current_environment};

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
    let manifest = build::verify_manifest(Path::new(s(&config["buildManifestRef"])), root)
        .map_err(|e| e.to_string())?;
    let build: Value = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
    let profile = Path::new(s(&config["profile"]));
    io::canonical(profile)?;
    let raw = io::text(&profile.join("config.toml"), 2_000_000)?;
    let table: toml::Table = toml::from_str(&raw).map_err(|e| e.to_string())?;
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
    let mut identity = json!({"build":build, "profileSha256":hash(raw), "catalog":catalog});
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
        },
        attempt.get("isolationReceipt"),
    )
}

pub(super) fn terminal(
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
    let lease = Lease::acquire(run, "run.lock").map_err(|e| e.to_string())?;
    let saved = previous(run)?.ok_or("formalization_review_request_changed")?;
    let config = configuration(flags, &saved, env)?;
    let (execution_binding, native_output) = binding(&config, root)?;
    let adapter = config["agentHarness"]["id"].as_str().unwrap_or("codex");
    let base = s(&legacy::CONTRACT["instructions"]);
    let instructions = role_instructions(
        base,
        native_output && saved["outputDelivery"] == "native-schema",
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
    match saved.get("outputDelivery") {
        Some(v) if v == "file" || v == "native-schema" => request["outputDelivery"] = v.clone(),
        None => {
            request
                .as_object_mut()
                .unwrap()
                .shift_remove("outputDelivery");
        }
        _ => return Err("formalization_review_request_changed".into()),
    }
    let request_text = canonical_json(&request);
    let request_digest = hash(&request_text);
    let request_file = run.join("request.json");
    if review_state::read_frozen(&request_file, 32_000_000)? != request_text {
        return Err("formalization_review_request_changed".into());
    }
    let state_file = run.join("state.json");
    let mut state =
        review_state::recover(1, &read(&state_file, 64_000_000)?, &request_digest, &cases)?;
    let completed = legacy::recover(
        run,
        &prepared,
        &mut state,
        &request_digest,
        &instructions,
        current_environment(env),
    )?;
    if completed.len() != cases.len() {
        return Err("formalization_review_receipt_missing".into());
    }
    lease.held().map_err(|e| e.to_string())?;
    if review_state::read_frozen(&request_file, 32_000_000)? != request_text
        || binding(&config, root)?.0 != execution_binding
        || formal_eval::read(directory, root)?.digest != prepared.digest
    {
        return Err("formalization_review_request_changed".into());
    }
    state["status"] = "complete".into();
    durable(&state_file, &state)?;
    let decisions_file = run.join("decisions.json");
    durable(
        &decisions_file,
        &legacy::decisions(&prepared, &cases, &completed, config["model"].as_str()),
    )?;
    let attempts = state["attempts"].as_array().unwrap();
    Ok((
        json!({
            "schema":"theorem-os.formalization-review-run-result.v1", "status":"complete",
            "directory":run, "bundleDigest":prepared.digest, "requestDigest":request_digest, "execution":"model", "adapter":adapter,
            "modelInvoked":attempts.iter().any(|a| !s(&a["turnId"]).is_empty()),
            "interpretation":"direct-semantic-review-against-supplied-labels", "totalCases":cases.len(),
            "completedCases":completed.len(), "failedOrPendingCases":0,
            "unknownCases":completed.values().filter(|v| v["verdict"]=="unknown").count(),
            "attempts":attempts.len(), "decisionsFile":decisions_file, "compilationObserved":false, "timeoutMs":0,
        }),
        0,
    ))
}
