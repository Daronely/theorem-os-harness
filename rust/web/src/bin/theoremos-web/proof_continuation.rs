//! Freeze a hosted proof request against an owned source revision.
use super::{ReadError, proof_explanations::owned_run, run_observations, trajectory::Trajectories};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const MISSING: ReadError = ReadError::Http(404, "这个版本的代码没有记录或已超出保留范围。");
const DIFFERENT: ReadError =
    ReadError::Http(409, "续跑来源的固定版本与保存记录不一致，请重新选择。");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Selection {
    run_id: String,
    task_id: String,
    commit: String,
    label: String,
    task_version: Option<String>,
    source_digest: Option<String>,
    environment_digest: Option<String>,
    file: Option<String>,
}

pub(super) fn freeze(
    root: &Path,
    owner: &str,
    trajectories: &Trajectories,
    selection: Selection,
) -> Result<Value, ReadError> {
    let id = &selection.run_id;
    if id.len() != 36
        || !id
            .bytes()
            .all(|c| matches!(c, b'a'..=b'f' | b'0'..=b'9' | b'-'))
    {
        return Err(MISSING);
    }
    let previous = match owned_run(root, owner, id) {
        Err(ReadError::Http(404, _)) => return Err(MISSING),
        result => result?,
    };
    let directory = root.join("owners").join(owner).join("runs").join(id);
    let checked = || trajectories.checked_source(&directory, &selection.task_id, &selection.commit);
    let source = if let Some(version) = &selection.task_version {
        let frames = run_observations::observations(&directory, None)?;
        match run_observations::task_source(
            &frames,
            &selection.task_id,
            Some(version),
            Some(&selection.commit),
        ) {
            Some(source) => source.clone(),
            None => {
                return Err(if checked()?.is_some() {
                    DIFFERENT
                } else {
                    MISSING
                });
            }
        }
    } else {
        checked()?.ok_or(MISSING)?
    };
    for (key, supplied) in [
        ("sourceDigest", selection.source_digest.as_deref()),
        ("environmentDigest", selection.environment_digest.as_deref()),
        ("file", selection.file.as_deref()),
    ] {
        if supplied.is_some_and(|value| source[key].as_str() != Some(value)) {
            return Err(DIFFERENT);
        }
    }
    let mut continuation = json!({
        "runId":id, "taskId":selection.task_id, "commit":selection.commit, "label":selection.label,
    });
    for field in [
        "taskVersion",
        "sourceDigest",
        "environmentDigest",
        "file",
        "source",
    ] {
        if let Some(value) = source.get(field) {
            continuation[field] = value.clone();
        }
    }
    let mut response = json!({"continuation":continuation});
    if let Some(id) = previous["run"].get("formalizationId") {
        response["formalizationId"] = id.clone();
    }
    Ok(response)
}
