//! Resume publication or read the approved explanation under the writer host's run lease.
use super::{Result, build, read_artifact};
use crate::{
    edit::Lease,
    formalize::resume::{environment_digest, profile_descriptor},
};
use serde_json::{Value, json};
use std::{path::Path, time::SystemTime};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{
    formalization::run::{config_digest, observation, resume},
    informalization, io,
};
use theoremos_solver::budget::build_token_budget;

fn terminal(state: &Value) -> bool {
    state["status"] == "approved"
        || state.get("outline").is_some()
            && state["batches"].as_array().is_some_and(|batches| {
                !batches.is_empty() && batches.iter().all(|batch| batch["status"] == "approved")
            })
}

pub(super) fn finish(directory: &Path, root: &Path) -> Result<Option<Value>> {
    let Some(state) = informalization::read_run_state(directory)? else {
        return Ok(None);
    };
    if !terminal(&state) {
        return Ok(None);
    }
    let frozen = informalization::read(directory)?;
    let request = &frozen["request"];
    let request_digest = hash(canonical_json(request));
    let manifest = Path::new(request["buildManifestRef"].as_str().unwrap());
    build::verify_manifest(manifest, root).map_err(|e| e.to_string())?;
    if request["buildDigest"] != hash(io::text(manifest, 8_000_000)?) {
        return Err("informalization_build_changed".into());
    }
    let role_profiles = std::iter::once(&request["writer"])
        .chain(request["auditors"].as_array().unwrap())
        .map(|role| {
            Ok(json!({
                "configurationDigest":config_digest(role),
                "files":profile_descriptor(role, "informalization_model_catalog_must_be_absolute")?,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    let profile_digest = hash(canonical_json(&Value::Array(role_profiles)));
    let environment_digest = environment_digest()?;
    let lease = Lease::acquire(directory, "run.lock").map_err(|e| e.to_string())?;
    let Some(mut state) = informalization::read_run_state(directory)?.filter(terminal) else {
        return Ok(None);
    };
    if state["requestDigest"] != request_digest
        || state["environmentDigest"] != environment_digest
        || state["profileDigest"] != profile_digest
    {
        return Err("informalization_resume_identity_changed".into());
    }
    let artifact = directory.join("artifact");
    if state["status"] == "approved" {
        read_artifact(&artifact, &request_digest)?;
    } else {
        let start = SystemTime::now();
        resume(
            &mut state,
            start
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
        );
        match informalization::evidence::publish_reviewed(directory, request, &state, || {
            lease.held().map_err(|e| e.to_string())
        }) {
            Ok(()) => {
                state["status"] = "approved".into();
                state.as_object_mut().unwrap().shift_remove("error");
            }
            Err(error) => {
                state["status"] = "stopped".into();
                state["error"] = error.into();
            }
        }
        state["elapsedMs"] = (state["elapsedMs"].as_f64().unwrap()
            + start.elapsed().unwrap_or_default().as_millis() as f64)
            .into();
        crate::startup::write(&directory.join("state.json"), &state, 0o600, &lease)
            .map_err(|e| e.to_string())?;
    }
    let batches = state["batches"].as_array().unwrap();
    let sessions = state["sessions"].as_array().unwrap();
    let token_budget = build_token_budget(
        request["maxTotalTokens"].as_f64().unwrap(),
        sessions.iter().map(observation).collect(),
        "provider-observed-dispatch-limit".into(),
    );
    let mut report = json!({
        "status":state["status"],
        "directory":directory,
        "batches":batches.len(),
        "approvedBatches":batches.iter().filter(|batch| batch["status"] == "approved").count(),
        "rounds":batches.iter().map(|batch| batch["rounds"].as_f64().unwrap()).sum::<f64>(),
        "modelInvoked":sessions.iter().any(|session| session["turns"].as_f64().unwrap() > 0.),
        "tokenBudget":token_budget,
    });
    if state["status"] == "approved" {
        report["artifact"] = json!(artifact);
        report["proof"] = json!(artifact.join("proof.md"));
    }
    if let Some(error) = state["error"].as_str().filter(|error| !error.is_empty()) {
        report["error"] = error.into();
    }
    lease.held().map_err(|e| e.to_string())?;
    Ok(Some(report))
}
