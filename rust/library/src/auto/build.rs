//! Decide the next durable module/round transition and reconstruct its pinned library.
use super::{Result, inspect::validate_request, pack, read_pool, s};
pub use crate::author::pack::{SCHEMA as PACK_SCHEMA, import_name, imports};
use crate::{catalog::hash, knowledge::archive::arr};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use theoremos_lean::configuration::{canonical_json, canonical_library_json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cursor {
    modules: usize,
    max_modules: usize,
    status: Option<String>,
    rounds: usize,
    max_rounds: usize,
    phase: Option<String>,
    outcome: Option<String>,
    published: bool,
}

fn next(input: Value) -> Result<Value> {
    let c: Cursor = serde_json::from_value(input).map_err(|e| e.to_string())?;
    let status = if c.published {
        "built"
    } else if c.status.as_deref() == Some("none") {
        "none"
    } else {
        "exhausted"
    };
    let finish = || json!({"action":"finish","status":status});
    match c.status.as_deref() {
        None | Some("published") => {
            return Ok(if c.modules >= c.max_modules {
                finish()
            } else {
                json!({"action":"module"})
            });
        }
        Some("none" | "exhausted") => return Ok(finish()),
        Some("open") => (),
        _ => return Err("auto_library_module_status_invalid".into()),
    }
    let action = match c.phase.as_deref() {
        None => json!({"action":"round"}),
        Some("done") => match c.outcome.as_deref() {
            Some(outcome @ ("published" | "none")) => json!({"action":"close","status":outcome}),
            _ if c.rounds >= c.max_rounds => json!({"action":"close","status":"exhausted"}),
            _ => json!({"action":"round"}),
        },
        Some(phase @ ("plan" | "check" | "prove" | "extract" | "verify" | "publish")) => {
            json!({"action":"execute","phase":phase})
        }
        _ => return Err("auto_library_round_phase_invalid".into()),
    };
    Ok(action)
}

fn snapshot(directory: &Path, input: &Value) -> Result<Value> {
    let saved = validate_request(directory)?;
    let request = &saved.value;
    if input["requestDigest"] != hash(&canonical_json(request)) {
        return Err("auto_library_resume_identity_changed".into());
    }
    let mut records = read_pool(Path::new(s(&request["pool"])))?;
    let replay = input.get("pool");
    if let Some(pool) = replay {
        let wanted: HashSet<_> = arr(pool).iter().map(s).collect();
        records.retain(|r| wanted.contains(s(&r["name"])));
        if records.len() != wanted.len() {
            return Err("auto_library_pool_changed".into());
        }
    }
    let authority = saved.config.as_deref().map(|config| pack::Authority {
        config,
        workspace: directory,
        binding: &request["libraryBinding"],
    });
    let digests = |records: &[Value], names: Option<&HashSet<&str>>| {
        Value::Object(
            records
                .iter()
                .filter(|r| names.is_none_or(|names| names.contains(s(&r["name"]))))
                .map(|r| {
                    (
                        s(&r["name"]).to_owned(),
                        hash(&canonical_library_json(r)).into(),
                    )
                })
                .collect(),
        )
    };
    if replay.is_some() {
        match input.get("poolDigests") {
            None if authority.is_some() => return Err("auto_library_pool_changed".into()),
            Some(pinned) if *pinned != digests(&records, None) => {
                return Err("auto_library_pool_changed".into());
            }
            _ => (),
        }
    }
    let selection = pack::select_records(
        &records,
        saved.base,
        s(&request["challengeSource"]),
        s(&request["environmentDigest"]),
        authority,
    )?;
    if let Some(pool) = replay {
        let mut expected: Vec<_> = arr(pool).iter().map(s).collect();
        expected.sort_unstable();
        let mut included: Vec<_> = selection.included.iter().map(String::as_str).collect();
        included.sort_unstable();
        if included != expected {
            return Err("auto_library_pool_changed".into());
        }
        return Ok(json!({"pack":selection.pack}));
    }
    let names: HashSet<_> = selection.included.iter().map(String::as_str).collect();
    Ok(json!({"pool":selection.included,"poolDigests":digests(&records,Some(&names))}))
}

/// Limits apply to new planning and proving. A completed proof can still be checked and published.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Budget {
    elapsed_ms: f64,
    used: Option<f64>,
    max_run_seconds: f64,
    max_total_tokens: f64,
    prover_seconds: f64,
    prover_tokens: f64,
}
fn admission(input: Value) -> Result<Value> {
    let b: Budget = serde_json::from_value(input).map_err(|e| e.to_string())?;
    let ms = (b.max_run_seconds > 0.).then_some(b.max_run_seconds * 1000. - b.elapsed_ms);
    let tokens =
        (b.max_total_tokens > 0.).then(|| b.used.map_or(0., |used| b.max_total_tokens - used));
    let reason = if ms.is_some_and(|left| left <= 0.) {
        Some("auto_library_time_limit")
    } else if tokens.is_some_and(|left| left <= 0.) {
        Some(if b.used.is_none() {
            "auto_library_usage_unavailable"
        } else {
            "auto_library_token_limit"
        })
    } else {
        None
    };
    let cap = |global: Option<f64>, local: f64| match (global, local > 0.) {
        (Some(global), true) => Some(global.min(local)),
        (None, true) => Some(local),
        (global, false) => global,
    };
    Ok(
        json!({"reason":reason,"seconds":cap(ms.map(|left|(left / 1000.).floor()), b.prover_seconds),
        "tokens":cap(tokens,b.prover_tokens)}),
    )
}

pub fn operation(command: &str, directory: &Path, input: Value) -> Result<Value> {
    match command {
        "planner-input" => {
            super::planner::input(input.as_str().ok_or("auto_library_planner_input_invalid")?)
        }
        "next" => next(input),
        "admit" => admission(input),
        "snapshot" => snapshot(directory, &input),
        _ => Err("auto_library_unknown_operation".into()),
    }
}

/// A saved terminal build needs no model or effect host. Call while holding its run lock.
pub fn terminal(
    directory: &Path,
    verify: &impl Fn(&Path) -> Result<Vec<u8>>,
) -> Result<Option<Value>> {
    let file = directory.join("state.json");
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let mut state = super::inspect::saved(&file, "autoState", 64 << 20)?;
    if !matches!(
        state["status"].as_str(),
        Some("built" | "none" | "exhausted")
    ) {
        return Ok(None);
    }
    let saved = validate_request(directory)?;
    let request = &saved.value;
    let bytes = verify(Path::new(s(&request["buildManifestRef"])))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 8_000_000
        || request["buildDigest"] != hash(text.trim_start_matches('\u{feff}'))
    {
        return Err("auto_library_build_changed".into());
    }
    let home = std::env::home_dir().unwrap_or_default();
    let default = home.join(".config/deepscientist-math/math.env");
    let projection = std::env::var("DEEPSCIENTIST_MATH_ENV_FILE").unwrap_or_default();
    let projection = match crate::trim(&projection) {
        "" => default.to_str().ok_or("math_path_invalid")?,
        file => file,
    };
    theoremos_lean::environment::resolve(
        std::env::vars_os()
            .filter_map(|(key, value)| {
                Some((
                    key.into_string().ok()?,
                    Value::String(value.into_string().ok()?),
                ))
            })
            .collect(),
        projection,
        &[home.to_string_lossy().into_owned()],
    )?;
    super::harness::current(request)?;
    if request["planner"]["agentHarness"]["id"] == "cli"
        && super::cli_profile::config(Path::new(s(&request["planner"]["profile"])))?
            .get("sealedRole")
            .is_none()
    {
        return Err("math_cli_sealed_role_configuration_required".into());
    }
    let digest = hash(&canonical_json(request));
    if state["requestDigest"] != digest {
        return Err("auto_library_resume_identity_changed".into());
    }
    for module in arr(&state["modules"]) {
        for round in arr(&module["rounds"]) {
            let mut pinned = json!({"requestDigest":digest,"pool":round["pool"]});
            if let Some(digests) = round.get("poolDigests") {
                pinned["poolDigests"] = digests.clone()
            }
            snapshot(directory, &pinned)?;
        }
    }
    if let Some(started) = state["activeSince"].as_f64() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis() as f64;
        state["elapsedMs"] =
            json!(state["elapsedMs"].as_f64().unwrap_or_default() + (now - started).max(0.));
    }
    state.as_object_mut().unwrap().shift_remove("error");
    for session in state["sessions"].as_array_mut().unwrap() {
        if session["usageAccounting"]["pending"] == true {
            session["usageAccounting"]["incomplete"] = true.into()
        }
    }
    Ok(Some(super::inspect::summarize(directory, &state)))
}

/// Load and validate the frozen inputs using the same rules on entry and resume.
pub fn request(directory: &Path, verify: &impl Fn(&Path) -> Result<Vec<u8>>) -> Result<Value> {
    let request = validate_request(directory)?.value;
    let bytes = verify(Path::new(s(&request["buildManifestRef"])))?;
    let text = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
    if bytes.len() > 8_000_000
        || request["buildDigest"] != hash(text.trim_start_matches('\u{feff}'))
    {
        return Err("auto_library_build_changed".into());
    }
    super::harness::current(&request)?;
    super::check_sealed_role(&request["planner"])?;
    Ok(request)
}

pub fn state(directory: &Path) -> Result<Option<Value>> {
    let file = directory.join("state.json");
    file.try_exists()
        .map_err(|e| e.to_string())?
        .then(|| super::inspect::saved(&file, "autoState", 64 << 20))
        .transpose()
}

pub fn summary(directory: &Path, state: &Value) -> Value {
    super::inspect::summarize(directory, state)
}

/// Use the same task mapping and authorization registry as the regular Lean task bootstrap.
pub fn bootstrap(
    directory: &Path,
    workspace: &Path,
    task: &Value,
    pinned: &Value,
) -> Result<Value> {
    use crate::{host_release, lean_task};
    let saved = validate_request(directory)?;
    let mut task = task.clone();
    if let Some(config) = saved.config {
        let request = &saved.value;
        let binding = &request["libraryBinding"];
        let env = lean_task::current_environment(s(&request["environment"]))
            .ok_or("lean_task_environment_unavailable")?;
        let files = lean_task::bytes_for(env)?;
        let target = host_release::Target {
            toolchain: s(&env["toolchain"]),
            lake_manifest: s(&files["lake-manifest.json"]).as_bytes(),
            runtime_digest: s(&env["dependencyDigest"]),
        };
        let entry = json!({
            "schema":"theorem-os.auto-library-authorization.v1",
            "taskId":lean_task::task_id(s(&task["source"])),
            "workspace":workspace,
            "parent":{"taskId":binding["taskId"]},
            "parentBinding":binding,
            "pack":task["libraryPack"],
            "provenanceSha256":hash(&canonical_library_json(pinned))
        });
        host_release::authorize_task(&config, workspace, target, &canonical_library_json(&entry))?;
        task.as_object_mut()
            .ok_or("lean_task_input_invalid")?
            .remove("libraryPack");
    }
    lean_task::bootstrap(workspace, &task, &std::env::vars().collect(), None)
}

pub fn checked_record(directory: &Path, raw: &str) -> Result<Value> {
    let record = super::parse_record(raw)?;
    let saved = validate_request(directory)?;
    if let Some(config) = saved.config {
        if record["provenance"]["binding"] != saved.value["libraryBinding"] {
            return Err("auto_library_record_provenance_changed".into());
        }
        let text = canonical_library_json(&record);
        crate::host_release::registry::evidence(
            &config,
            directory,
            "records",
            &hash(&text),
            &text,
            true,
        )?;
    }
    Ok(record)
}

pub fn merge_pack(base: Value, own: Value) -> Result<Value> {
    use crate::{author::pack::Pack, packing};
    let parse = |value| serde_json::from_value::<Pack>(value).map_err(|e| e.to_string());
    let base = if base.is_null() {
        None
    } else {
        Some(parse(base)?)
    };
    let pack = packing::merge(base.into_iter().chain([parse(own)?]))?;
    Ok(json!(pack))
}
