//! Reopen the checked evidence for a reviewed library proposal.
mod attach;
pub(super) mod configuration;

use super::{
    ReadError, Value, id, json, rows,
    view::{Project, Viewer},
};
use crate::{identity::digest, research_assets::reads, run_list, run_observations};
pub(super) use attach::attach;
use std::path::Path;
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{Mode, scan, scoped_names},
};

const MISSING_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const MISSING_CANDIDATE: ReadError = ReadError::Http(404, "此任务提案没有固定的 Library 候选。");
const CHANGED_TARGET: ReadError = ReadError::Http(
    409,
    "任务版本或源码提交已经改变，请刷新目标并重新准备候选。",
);

fn bound_run(
    viewer: &Viewer,
    project: &Project,
    run_id: &str,
) -> Result<(String, Value), ReadError> {
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(MISSING_BINDING)?;
    let owner = binding["runOwner"].as_str().ok_or(MISSING_BINDING)?;
    let access = project.access(viewer);
    let own = owner == viewer.owner;
    if !own && !access.member && binding["exposure"] != "public" {
        return Err(MISSING_BINDING);
    }
    let run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(MISSING_BINDING)?;
    if !(own || (access.member && access.edit && binding["grants"]["proof"] == true)) {
        return Err(ReadError::Http(403, "没有这项运行操作权限。"));
    }
    Ok((owner.to_owned(), run))
}

pub(super) fn check_target(
    viewer: &Viewer,
    project: &Project,
    project_id: &str,
    target: &Value,
    release: &Value,
) -> Result<(), ReadError> {
    let run_id = target["runId"]
        .as_str()
        .filter(|id_value| id(id_value))
        .ok_or(CHANGED_TARGET)?;
    let (owner, run) = bound_run(viewer, project, run_id)?;
    let observation = &run["observation"];
    let task_id = target["taskId"].as_str().ok_or(CHANGED_TARGET)?;
    let task = rows(&observation["inspection"]["tasks"])
        .iter()
        .find(|task| {
            task["id"] == task_id && matches!(task["kind"].as_str(), Some("goal" | "lemma"))
        })
        .ok_or(ReadError::Http(409, "目标任务已改变，请重新选择当前任务。"))?;
    let version = task["version"].as_str().ok_or(CHANGED_TARGET)?;
    let dir = viewer
        .root
        .join("owners")
        .join(digest(&owner))
        .join("runs")
        .join(run_id);
    let frames = run_observations::observations(&dir, None)?;
    let source = run_observations::task_source(&frames, task_id, Some(version), None).ok_or(
        ReadError::Http(409, "当前任务尚未保存可试用的精确源码，请稍后刷新。"),
    )?;
    if source["environmentDigest"]
        != observation["inspection"]["configuration"]["environmentDigest"]
    {
        return Err(ReadError::Http(
            409,
            "任务源码与当前证明环境记录不一致，请刷新目标后重新准备。",
        ));
    }
    let planned = rows(&observation["plan"]["tasks"])
        .iter()
        .find(|item| item["id"] == task_id)
        .unwrap_or(&Value::Null);
    let lean = source["source"].as_str().ok_or(CHANGED_TARGET)?;
    let name = task["theorem"]
        .as_str()
        .or_else(|| planned["theoremName"].as_str());
    let name = name.map(|name| name.strip_prefix("_root_.").unwrap_or(name));
    let declarations = scan(lean, Mode::Named);
    let mut matches = declarations
        .iter()
        .zip(scoped_names(lean, &declarations))
        .filter(|(region, (_, qualified))| {
            name.is_some_and(|name| {
                qualified == name || (!name.contains('.') && region.name == name)
            })
        });
    if matches
        .next()
        .is_none_or(|(region, _)| region.kind != "theorem")
        || matches.next().is_some()
        || planned["declaration"] == "definition"
        || planned["proofPath"]
            .as_str()
            .is_some_and(|path| source["file"] != path)
    {
        return Err(ReadError::Http(
            409,
            "任务的精确目标声明不可用；请选择保存了目标定理源码的任务。",
        ));
    }
    let expected = json!({
        "projectId":project_id,"runId":run_id,"taskId":task_id,"taskVersion":version,
        "commit":source["commit"],"sourceDigest":source["sourceDigest"],
        "environmentDigest":source["environmentDigest"],"file":source["file"],
    });
    let mut stated = target.clone();
    stated["projectId"] = project_id.into();
    if stated != expected || source["sourceDigest"] != digest(lean) {
        return Err(CHANGED_TARGET);
    }
    if release["mathematics"]["environment"] != run["environment"] {
        return Err(ReadError::Http(409, "任务与成果的证明环境不一致。"));
    }
    Ok(())
}

fn approved(feedback: &Value) -> bool {
    let delivery = &feedback["candidateDelivery"];
    let decision = &feedback["decision"];
    let human = (delivery["approvedAt"]
        .as_str()
        .is_some_and(|value| !value.is_empty())
        && !delivery["approvedBy"].is_null()
        && matches!(delivery["status"].as_str(), Some("approved" | "dispatched")))
        || (decision["status"] == "accepted" && decision["actor"]["kind"] == "human");
    human
        && feedback["proofCheck"]["status"] == "checked"
        && feedback["supersededBy"].is_null()
        && feedback["continuation"]["action"] != "end"
        && delivery["status"] != "withdrawn"
        && !matches!(decision["status"].as_str(), Some("declined" | "needs-info"))
}

pub(super) fn prepare(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
) -> Result<Value, ReadError> {
    let project = Project::read(viewer, project_id)?;
    let detail = project.detail(viewer)?;
    let feedback = rows(&detail["feedback"])
        .iter()
        .find(|item| item["id"] == feedback_id)
        .ok_or(ReadError::Http(404, "反馈不存在。"))?;
    let payload = &feedback["payload"];
    let attachment = &payload["libraryTrial"];
    if attachment["projectId"] != project_id || feedback["kind"] != "proof-submission" {
        return Err(MISSING_CANDIDATE);
    }
    let run_id = feedback["target"]["runId"]
        .as_str()
        .ok_or(MISSING_CANDIDATE)?;
    if !approved(feedback) {
        return Err(ReadError::Http(
            409,
            "请先完成这份任务候选的独立检查与评审采纳，再准备新尝试。",
        ));
    }
    let (_, run) = bound_run(viewer, &project, run_id)?;
    let source = payload["source"]
        .as_str()
        .filter(|source| !source.is_empty())
        .filter(|source| feedback["proofCheck"]["sourceDigest"] == digest(source))
        .ok_or(ReadError::Http(
            409,
            "任务提案的最新源码尚未通过独立候选检查。",
        ))?;
    let trial = &attachment["trial"];
    let check = &trial["check"];
    let receipt = &check["receipt"];
    if receipt["passed"] != true
        || trial["source"]
            .as_str()
            .is_none_or(|source| trial["sourceDigest"] != digest(source))
        || check["receiptId"] != digest(&canonical_json(receipt))
    {
        return Err(ReadError::Http(409, "提案的候选源码与固定检查回执不一致。"));
    }
    let reference = &trial["release"];
    let asset_id = reference["assetId"].as_str().ok_or(MISSING_CANDIDATE)?;
    let version = reference["version"].as_str().ok_or(MISSING_CANDIDATE)?;
    let release = reads::detail_release(viewer.root, asset_id, version, viewer.owner)?;
    let asset = reads::stored(viewer.root, asset_id)?;
    if rows(&asset["withdrawn"])
        .iter()
        .any(|withdrawn| withdrawn == version)
    {
        return Err(ReadError::Http(
            409,
            "这个成果版本已经撤回，请选择其他版本。",
        ));
    }
    if release["type"] != "mathematics" || release["mathematics"].is_null() {
        return Err(ReadError::Http(
            400,
            "只有已发布的数学成果可以在目标中试用。",
        ));
    }
    if release["digest"] != reference["digest"] {
        return Err(ReadError::Http(
            409,
            "成果版本的固定身份已改变，请重新选择。",
        ));
    }
    check_target(
        viewer,
        &project,
        project_id,
        &trial["target"]["ref"],
        &release,
    )?;
    let mut result = configuration::prepare(viewer.root, viewer.owner, &run, attachment, source)?;
    result["projectId"] = project_id.into();
    result["feedbackId"] = feedback_id.into();
    Ok(result)
}

pub(in crate::research_projects) fn validate_origin(
    data: &Path,
    owner: &str,
    origin: &Value,
) -> Result<(), ReadError> {
    let project_id = origin["projectId"].as_str().ok_or(super::INVALID)?;
    let feedback_id = origin["feedbackId"].as_str().ok_or(super::INVALID)?;
    let prepared = prepare(&Viewer::new(data, owner)?, project_id, feedback_id)?;
    if prepared["trialDigest"] != origin["trialDigest"] {
        return Err(ReadError::Http(
            409,
            "提案来源与固定试用候选不一致，请重新打开已评审提案。",
        ));
    }
    Ok(())
}
