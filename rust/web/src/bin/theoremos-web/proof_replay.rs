//! Replay a submitted request from the on-disk run or deletion receipt.
use super::{
    App, ReadError,
    identity::{digest, record},
    proof_input::Submission,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs, io, path::Path};
use theoremos_lean::configuration::canonical_json;

const CONFLICT: ReadError = ReadError::Http(409, "同一提交请求不能使用不同的题目或配置。");
const DELETED: ReadError = ReadError::Http(410, "这次提交对应的运行已删除，请发起新研究。");

type Result<T> = std::result::Result<T, ReadError>;

pub(super) fn identity(submission: &Submission, provider: &Value) -> Result<Option<Value>> {
    let mut input = submission.input.clone();
    if let Some(preferences) = input
        .as_object_mut()
        .unwrap()
        .shift_remove("nativeTeamPreferredProfiles")
        && let Some(names) = preferences.as_array().filter(|names| !names.is_empty())
    {
        let index = super::workspace_catalog::team_profiles()?;
        let profiles = index["profiles"].as_array().unwrap();
        let mut selected = BTreeSet::new();
        for name in names {
            let Some(profile) = profiles
                .iter()
                .find(|profile| &profile["id"] == name || &profile["alias"] == name)
            else {
                // The dispatcher still returns the existing diagnostic containing the unknown name.
                return Ok(None);
            };
            selected.insert(profile["id"].as_str().unwrap());
        }
        input["nativeTeamPreferredProfiles"] = json!(selected);
    }
    let mut binding = json!({"id": provider["id"], "baseUrl": provider["baseUrl"]});
    if let Some(execution) = execution_digest(provider) {
        binding["executionDigest"] = execution.into();
    }
    input.as_object_mut().unwrap().shift_remove("apiKey");
    Ok(Some(json!({"input": input, "provider": binding})))
}

pub(super) fn execution_digest(provider: &Value) -> Option<String> {
    (provider.get("harness").is_some() || provider.get("execution").is_some()).then(|| {
        digest(&canonical_json(&json!({
            "harness":provider["harness"].as_str().unwrap_or("codex"),
            "execution":provider["execution"],
            "baseUrl":provider["baseUrl"]
        })))
    })
}

fn match_identity(submission: &Submission, provider: &Value, saved: &Value) -> Result<bool> {
    let Some(mut identity) = identity(submission, provider)? else {
        return Ok(false);
    };
    if saved["digest"] == digest(&canonical_json(&identity)) {
        return Ok(true);
    }
    if submission.legacy_environment_omitted {
        identity["input"]["environment"] = "standard".into();
        if saved["digest"] == digest(&canonical_json(&identity)) {
            return Ok(true);
        }
    }
    Err(CONFLICT)
}

fn saved_run(
    root: &Path,
    owner: &str,
    request: &str,
) -> Result<Option<(std::path::PathBuf, Value)>> {
    let runs = root.join("owners").join(owner).join("runs");
    let entries = match fs::read_dir(runs) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let directory = entry?.path();
        if let Some(saved) = record(&directory.join("run.json"))?
            && saved["creation"]["requestId"] == request
            && saved["owner"]
                .as_str()
                .is_some_and(|id| digest(id) == owner)
            && directory.file_name().and_then(|v| v.to_str()) == saved["run"]["id"].as_str()
        {
            return Ok(Some((directory, saved)));
        }
    }
    Ok(None)
}

pub(super) fn saved(
    root: &Path,
    owner: &str,
    submission: &Submission,
    provider: &Value,
) -> Result<Option<Value>> {
    let Some(request_id) = &submission.request_id else {
        return Ok(None);
    };
    if let Some((directory, saved)) = saved_run(root, owner, request_id)? {
        if !match_identity(submission, provider, &saved["creation"])? {
            return Ok(None);
        }
        return super::run_write::hydrate_run(&directory, &saved).map(Some);
    }
    let tombstone = root
        .join("owners")
        .join(owner)
        .join("deleted-requests")
        .join(format!("{}.json", digest(request_id)));
    match record(&tombstone)? {
        Some(saved) if match_identity(submission, provider, &saved)? => Err(DELETED),
        _ => Ok(None),
    }
}

pub(super) fn read(
    app: &App,
    owner: &str,
    cookies: &str,
    session: &str,
    submission: &Submission,
    provider: &Value,
) -> Result<Option<Value>> {
    let run = {
        let _lock = super::run_share_lock::lock(&app.data)?;
        saved(&app.data, owner, submission, provider)?
    };
    let Some(run) = run else { return Ok(None) };
    app.sessions
        .lock()
        .unwrap()
        .proof_replay_view(&app.data, cookies, session, submission, provider, run)
        .map(Some)
}
