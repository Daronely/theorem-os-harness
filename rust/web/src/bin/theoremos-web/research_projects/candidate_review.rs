//! Reopen the evidence attached to a submitted project candidate.
use super::{
    ReadError, Value, digest, json, record, rows,
    view::{Project, Viewer},
};
use crate::run_observations;
use theoremos_lean::configuration::canonical_json;

const MISSING_FEEDBACK: ReadError = ReadError::Http(404, "反馈不存在。");
const MISSING_CANDIDATE: ReadError = ReadError::Http(404, "候选证明不存在。");
const MISSING_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const PRIVATE_EVIDENCE: ReadError =
    ReadError::Http(403, "候选证明的基准与检查详情仅向有权查看运行的成员提供。");

pub(super) fn read(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
) -> Result<Value, ReadError> {
    let project = Project::read(viewer, project_id)?;
    let detail = project.detail(viewer)?;
    let feedback = rows(&detail["feedback"])
        .iter()
        .find(|item| item["id"] == feedback_id)
        .ok_or(MISSING_FEEDBACK)?;
    let target = &feedback["target"];
    let payload = &feedback["payload"];
    let source = payload["source"]
        .as_str()
        .filter(|_| feedback["kind"] == "proof-submission" && target.is_object())
        .ok_or(MISSING_CANDIDATE)?;
    let run_id = target["runId"].as_str().ok_or(MISSING_BINDING)?;
    let binding = rows(&detail["runs"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(MISSING_BINDING)?;
    if detail["permissions"]["member"] != true && binding["permissions"]["manage"] != true {
        return Err(PRIVATE_EVIDENCE);
    }
    let owner = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .and_then(|binding| binding["runOwner"].as_str())
        .ok_or(MISSING_BINDING)?;
    let base = &payload["base"];
    let directory = viewer
        .root
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(run_id);
    let frames = run_observations::observations(&directory, None)?;
    let baseline = frames
        .iter()
        .flat_map(|frame| rows(&frame["sources"]))
        .find(|source| {
            let task = &target["taskRef"];
            task["id"].is_string()
                && task["version"].is_string()
                && source["taskId"] == task["id"]
                && source["taskVersion"] == task["version"]
                && ["commit", "sourceDigest", "environmentDigest", "file"]
                    .iter()
                    .all(|key| source[*key] == base[*key])
        });
    let source_digest = digest(source);
    let receipt_id = feedback["proofCheck"]["receiptId"].as_str().filter(|id| {
        id.len() == 64
            && id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    });
    let check = if let Some(receipt_id) = receipt_id {
        record(
            &viewer
                .root
                .join("research/checks")
                .join(format!("{receipt_id}.json")),
        )?
        .filter(|receipt| {
            digest(&canonical_json(receipt)) == receipt_id
                && receipt["sourceDigest"] == source_digest
                && canonical_json(&receipt["base"]) == canonical_json(base)
                && canonical_json(&receipt["target"]) == canonical_json(target)
        })
        .map(|receipt| json!({"receiptId":receipt_id,"receipt":receipt}))
    } else {
        None
    };
    Ok(json!({
        "feedbackId":feedback_id,"source":source,"sourceDigest":source_digest,
        "target":target,"base":base,"baseline":baseline,"check":check,
    }))
}
