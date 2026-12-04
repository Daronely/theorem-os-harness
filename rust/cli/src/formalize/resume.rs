//! Reopen approved or unsupported authoring jobs under their original lease and runtime identities.
use super::Result;
use crate::{build, edit::Lease};
use serde_json::{Value, json};
use std::{fs, io::Write, path::Path, time::SystemTime};
use theoremos_lean::{configuration::canonical_json, environment, image::hash};
use theoremos_library::{
    auto,
    formalization::{self, request, run},
    io,
};

enum Finish {
    Publication,
    Artifact,
    Missing,
    Unsupported,
    Rounds,
    Timeout,
}
fn limit(request: &Value, state: &Value, at: u64) -> Option<Finish> {
    // Non-standard direct/task-preserving runs prepare their private image before entering the loop.
    if request["environment"] != "standard"
        && (request["reviewMode"] == "direct"
            || request.get("workflow").is_some() && request.get("fidelityPolicy").is_some())
    {
        return None;
    }
    let max_rounds = request["maxRounds"].as_f64()?;
    if state.get("activeRound").is_none()
        && max_rounds > 0.
        && state["rounds"].as_f64()? >= max_rounds
    {
        return Some(Finish::Rounds);
    }
    let seconds = request["maxRunSeconds"].as_f64()?;
    let elapsed = state["elapsedMs"].as_f64()?
        + state["activeSince"]
            .as_f64()
            .map_or(0., |start| (at as f64 - start).max(0.));
    (seconds > 0. && elapsed >= seconds * 1000.).then_some(Finish::Timeout)
}
fn finish(
    has_artifact: bool,
    state: &Value,
    request: impl FnOnce() -> Option<Value>,
    at: u64,
) -> Option<Finish> {
    if state.get("unsupportedTaskKind").is_some() {
        return Some(Finish::Unsupported);
    }
    if state["activeRound"].get("publication").is_some() {
        return Some(Finish::Publication);
    }
    if has_artifact {
        return Some(Finish::Artifact);
    }
    if state["status"] == "approved" {
        return Some(Finish::Missing);
    }
    if state.is_null() {
        return None;
    }
    limit(&request()?, state, at)
}
pub(super) fn available(dir: &Path) -> bool {
    let has_artifact = dir.join("artifact").exists();
    has_artifact
        || run::read(dir)
            .ok()
            .flatten()
            .is_some_and(|state| finish(false, &state, || request::read(dir).ok(), now()).is_some())
}
fn files(profile: &Path, catalog_error: &'static str) -> Result<Value> {
    let mut entries = Vec::new();
    let mut config = None;
    for name in ["config.toml", "models.json"] {
        let path = profile.join(name);
        let raw = path
            .try_exists()
            .map_err(|e| e.to_string())?
            .then(|| io::text(&path, 2_000_000))
            .transpose()?;
        entries.push(json!({"name":name,"digest":raw.as_deref().map(hash)}));
        if name == "config.toml" {
            config = raw;
        }
    }
    if let Some(config) = config {
        let table: toml::Table = toml::from_str(&config).map_err(|e| e.to_string())?;
        if let Some(path) = table
            .get("model_catalog_json")
            .and_then(toml::Value::as_str)
        {
            if !Path::new(path).is_absolute() {
                return Err(catalog_error.into());
            }
            let path = io::resolve(Path::new(path))?;
            let digest = path
                .try_exists()
                .map_err(|e| e.to_string())?
                .then(|| io::text(&path, 2_000_000))
                .transpose()?
                .map(hash);
            entries.push(
                json!({"name":format!("model_catalog_json:{}",path.display()),"digest":digest}),
            );
        }
    }
    Ok(Value::Array(entries))
}
pub(crate) fn profile_descriptor(role: &Value, catalog_error: &'static str) -> Result<Value> {
    let path = Path::new(role["profile"].as_str().unwrap());
    if let Some(binding) = role.get("agentHarness") {
        auto::verify_sealed_role(role)?;
        let mut data = json!({"agentHarness":binding});
        if binding["id"] == "codex" {
            data["files"] = files(path, catalog_error)?
        }
        Ok(data)
    } else {
        files(path, catalog_error)
    }
}
pub(super) fn profile_digest(request: &Value) -> Result<String> {
    let descriptor =
        |role: &Value| profile_descriptor(role, "formalization_model_catalog_must_be_absolute");
    let data = if request.get("workflow").is_some() {
        let mut roles = Vec::new();
        for role in run::configurations(request) {
            roles.push(
                json!({"configurationDigest":run::config_digest(role),"files":descriptor(role)?}),
            );
        }
        Value::Array(roles)
    } else {
        descriptor(request)?
    };
    Ok(hash(canonical_json(&data)))
}
pub(crate) fn environment() -> Result<environment::Env> {
    let home = std::env::home_dir().unwrap_or_default();
    let homes = [
        std::env::var("HOME").unwrap_or_default(),
        home.to_string_lossy().into(),
    ];
    let file = std::env::var("DEEPSCIENTIST_MATH_ENV_FILE").unwrap_or_default();
    let file = file.trim().to_owned();
    let file = if file.is_empty() {
        home.join(".config/deepscientist-math/math.env")
            .to_string_lossy()
            .into_owned()
    } else {
        file
    };
    let env = std::env::vars()
        .map(|(k, v)| (k, Value::String(v)))
        .collect();
    environment::resolve(env, &file, &homes)
}
pub(crate) fn environment_digest() -> Result<String> {
    Ok(hash(canonical_json(&Value::Object(
        environment::projected(&environment()?),
    ))))
}
pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub(super) fn save(dir: &Path, state: &Value) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(canonical_json(state).as_bytes())
        .and_then(|()| file.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    file.persist(dir.join("state.json"))
        .map_err(|e| e.to_string())?;
    fs::File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
pub(super) fn terminal(dir: &Path, root: &Path) -> Result<(Value, u8)> {
    let request = request::read(dir)?;
    let request_digest = hash(canonical_json(&request));
    if request["execution"] != "model" {
        return Err("formalization_run_requires_model_request".into());
    }
    let manifest = Path::new(request["buildManifestRef"].as_str().unwrap());
    build::verify_solver_manifest(manifest, root).map_err(|e| e.to_string())?;
    if request["buildDigest"] != hash(io::text(manifest, 8_000_000)?) {
        return Err("formalization_build_changed".into());
    }
    let environment_digest = environment_digest()?;
    let profile_digest = profile_digest(&request)?;
    let lease = Lease::acquire(dir, "run.lock").map_err(|e| e.to_string())?;
    let artifact = dir.join("artifact");
    let saved = run::read(dir)?;
    let has_artifact = artifact.try_exists().map_err(|e| e.to_string())?;
    let started = now();
    let action = finish(
        has_artifact,
        saved.as_ref().unwrap_or(&Value::Null),
        || Some(request.clone()),
        started,
    )
    .ok_or("formalization_run_no_longer_terminal")?;
    let mut state = saved.unwrap_or_else(|| {
        json!({
            "schema": "theorem-os.formalization-state.v1",
            "requestDigest": request_digest,
            "status": "running",
            "rounds": 0,
            "elapsedMs": 0,
            "environmentDigest": environment_digest,
            "profileDigest": profile_digest,
            "sessions": []
        })
    });
    if state["requestDigest"] != request_digest
        || state["environmentDigest"] != environment_digest
        || state["profileDigest"] != profile_digest
    {
        return Err("formalization_resume_identity_changed".into());
    }
    run::resume(&mut state, started);
    let outcome: Result<(&str, Value)> = (|| {
        match action {
            Finish::Unsupported => {
                return Err(if has_artifact {
                    "formalization_unsupported_task_artifact_conflict"
                } else {
                    "formalization_plan_task_kind_unsupported"
                }
                .into());
            }
            Finish::Missing => return Err("formalization_approved_artifact_missing".into()),
            Finish::Rounds => return Ok(("exhausted", json!({}))),
            Finish::Timeout => return Err("formalization_time_limit".into()),
            Finish::Publication => {
                let active = &state["activeRound"];
                let publication = &active["publication"];
                let staging = dir
                    .join(active["directory"].as_str().unwrap())
                    .join(publication["directory"].as_str().unwrap());
                lease.held().map_err(|e| e.to_string())?;
                formalization::publish_round(
                    dir,
                    &staging,
                    &request_digest,
                    state["rounds"].as_f64().unwrap() as u64,
                    publication["evidenceSha256"].as_str().unwrap(),
                )?;
            }
            Finish::Artifact => (),
        }
        let evidence = formalization::read_artifact(&artifact)?;
        if evidence["requestDigest"] != request_digest {
            return Err("formalization_artifact_request_changed".into());
        }
        let result = if request["statementOnly"] == true {
            json!({"artifact":artifact,"statementFile":artifact.join("Statement.lean")})
        } else {
            formalization::seed::bootstrap(dir, None, &std::env::vars().collect())?
        };
        Ok(("approved", result))
    })();
    let (fields, code) = match outcome {
        Ok((status, fields)) => {
            state["status"] = status.into();
            state.as_object_mut().unwrap().shift_remove("error");
            if matches!(action, Finish::Publication) {
                let state = state.as_object_mut().unwrap();
                state.shift_remove("feedback");
                state.shift_remove("activeRound");
                if request["reviewMode"] != "direct" {
                    state.shift_remove("unknownRounds");
                }
            }
            (fields, if status == "approved" { 0 } else { 2 })
        }
        Err(error) => {
            state["status"] = "stopped".into();
            state["error"] = error.into();
            (json!({}), 2)
        }
    };
    state["elapsedMs"] =
        (state["elapsedMs"].as_f64().unwrap_or(0.) + now().saturating_sub(started) as f64).into();
    lease.held().map_err(|e| e.to_string())?;
    save(dir, &state)?;
    lease.held().map_err(|e| e.to_string())?;
    let mut result = run::summarize(dir, &request, &state);
    result
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    Ok((result, code))
}
