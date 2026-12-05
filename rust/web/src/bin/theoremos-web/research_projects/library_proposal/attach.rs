//! Associate a user's private attempt with its source proposal after confirmation.
use super::super::{
    INVALID, ReadError, Value, current_observation, digest, id, json, rows, run,
    view::{Project, Viewer},
    write,
};
use crate::proof_input::uuid;

pub(in super::super) fn attach(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
    input: Value,
) -> Result<Value, ReadError> {
    let request_id = input["requestId"]
        .as_str()
        .filter(|value| id(value))
        .ok_or(INVALID)?;
    let expected_revision = write::revision(&input["expectedRevision"]).ok_or(INVALID)?;
    let run_id = input["runId"]
        .as_str()
        .filter(|value| uuid(value))
        .ok_or(INVALID)?;
    let trial_digest = input["trialDigest"]
        .as_str()
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or(INVALID)?;
    let create_version = input["createStatementVersion"].as_bool().ok_or(INVALID)?;
    if input.as_object().is_none_or(|fields| fields.len() != 6) || input["confirmed"] != true {
        return Err(INVALID);
    }

    let stored = run(viewer.root, viewer.owner, run_id)?
        .ok_or(ReadError::Http(404, "运行不存在或不属于本人。"))?;
    let attempt = &stored["run"];
    let origin = &attempt["libraryProposalOrigin"];
    if origin["projectId"] != project_id
        || origin["feedbackId"] != feedback_id
        || origin["trialDigest"] != trial_digest
    {
        return Err(ReadError::Http(409, "这次运行未记录此提案的固定来源。"));
    }
    let project = Project::read(viewer, project_id)?.detail(viewer)?;
    let target = rows(&project["feedback"])
        .iter()
        .find(|item| item["id"] == feedback_id)
        .filter(|item| item["payload"]["libraryTrial"]["trial"]["digest"] == trial_digest)
        .and_then(|item| item["target"].as_object())
        .ok_or(ReadError::Http(404, "原提案或其固定来源当前不可访问。"))?;
    if rows(&project["runs"])
        .iter()
        .any(|item| item["runId"] == run_id)
    {
        return Ok(project);
    }
    if project["permissions"]["edit"] != true {
        return Err(ReadError::Http(403, "只有协作者可绑定研究运行。"));
    }
    let versions = rows(&project["versions"]);
    let source_version = target
        .get("statementVersionId")
        .and_then(Value::as_str)
        .and_then(|version_id| versions.iter().find(|item| item["id"] == version_id))
        .ok_or(ReadError::Http(404, "来源陈述版本不存在。"))?;
    let observation = current_observation(viewer.root, viewer.owner, run_id, &stored)?;
    let environment = &observation["inspection"]["configuration"]["environmentDigest"];
    let version = versions.iter().find(|item| {
        item["source"] == attempt["source"]
            && item["environment"] == attempt["environment"]
            && (item["environmentDigest"].is_null() || item["environmentDigest"] == *environment)
    });
    if version.is_none() && !create_version {
        return Err(ReadError::Http(
            409,
            "本次源码与现有陈述不同，请确认创建新的陈述版本后再关联。",
        ));
    }
    if project["revision"].as_u64() != Some(expected_revision) {
        return Err(ReadError::Http(409, "研究项目已经更新，请刷新后重新核对。"));
    }
    let mut binding = json!({
        "requestId":format!("library-attach-{}", &digest(request_id)[..48]),
        "expectedRevision":expected_revision,"runId":run_id,"exposure":"members",
        "grants":{"guidance":false,"edit":false,"approve":false,"proof":false},
    });
    let statement = if let Some(version) = version {
        binding["statementVersionId"] = version["id"].clone();
        None
    } else {
        let mut statement = json!({"statement":source_version["statement"]});
        if let Some(assumptions) = source_version.get("assumptions") {
            statement["assumptions"] = assumptions.clone();
        }
        Some(statement)
    };
    write::bind_with_statement(viewer, project_id, binding, statement)
}
