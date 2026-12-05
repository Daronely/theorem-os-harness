//! Persist candidates and revision links before scheduling the independent Lean check.
use super::{
    INVALID, ReadError, Value,
    annotations::bump,
    digest, id, json, observation,
    participants::valid_target,
    project_file, record, rows,
    view::{Project, Viewer},
    write::{add_contribution, add_event, bounded, list_mut, now, revision},
};
use crate::{record_file::write_record, research_assets::reads, run_list, run_observations};
use theoremos_lean::configuration::canonical_json;

pub(super) const MISSING: ReadError = ReadError::Http(404, "候选证明不存在。");
const BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const SHARE: ReadError = ReadError::Http(403, "请明确确认向项目成员共享这份固定试用证据。");
const TRIAL_CHANGED: ReadError =
    ReadError::Http(409, "只有这份已通过独立检查的固定候选可以转为任务提案。");

fn hash(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn validate(input: &Value) -> Result<&str, ReadError> {
    let request = input["requestId"]
        .as_str()
        .filter(|value| id(value))
        .ok_or(INVALID)?;
    let base = &input["base"];
    if input["kind"] != "proof-submission"
        || !bounded(&input["text"], 4000, true)
        || !valid_target(&input["target"])
        || !bounded(&input["source"], 128 * 1024, true)
        || input["source"].as_str().unwrap().len() > 128 * 1024
        || base.as_object().is_none_or(|fields| fields.len() != 4)
        || !bounded(&base["commit"], 128, true)
        || !bounded(&base["file"], 512, true)
        || !hash(&base["sourceDigest"])
        || !hash(&base["environmentDigest"])
        || input
            .as_object()
            .unwrap()
            .iter()
            .any(|(key, value)| match key.as_str() {
                "requestId" | "kind" | "text" | "target" | "source" | "base" => false,
                "expectedRevision" => revision(value).is_none(),
                "visibility" => !matches!(value.as_str(), Some("members" | "public")),
                "sourceFeedbackId" | "libraryTrialId" => !value.as_str().is_some_and(id),
                "libraryTrialDigest" => !hash(value),
                "shareLibraryTrial" => !value.is_boolean(),
                "revisionOf" => !valid_revision(value),
                _ => true,
            })
    {
        return Err(INVALID);
    }
    if input["libraryTrialId"].is_string() && input["shareLibraryTrial"] != true {
        return Err(SHARE);
    }
    Ok(request)
}

fn valid_revision(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| fields.len() == 3)
        && value["feedbackId"].as_str().is_some_and(id)
        && revision(&value["expectedRevision"]).is_some()
        && value["responses"].as_array().is_some_and(|responses| {
            responses.len() <= 100
                && responses.iter().all(|row| {
                    row.as_object().is_some_and(|fields| fields.len() == 2)
                        && row["commentId"].as_str().is_some_and(id)
                        && bounded(&row["text"], 4000, true)
                })
        })
}

pub(super) fn bound<'a>(
    viewer: &Viewer,
    project: &'a Project,
    target: &Value,
) -> Result<(&'a Value, Value), ReadError> {
    let run_id = target["runId"].as_str().ok_or(BINDING)?;
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(BINDING)?;
    let owner = binding["runOwner"].as_str().ok_or(BINDING)?;
    let access = project.access(viewer);
    let own = owner == viewer.owner;
    if !own && !access.member && binding["exposure"] != "public" {
        return Err(BINDING);
    }
    let run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(BINDING)?;
    if !(own || access.member && access.edit && binding["grants"]["proof"] == true) {
        return Err(ReadError::Http(403, "没有这项运行操作权限。"));
    }
    Ok((binding, run))
}

pub(super) fn current_task(run: &Value, target: &Value) -> bool {
    let task = &target["taskRef"];
    rows(&run["observation"]["inspection"]["tasks"])
        .iter()
        .any(|current| current["id"] == task["id"] && current["version"] == task["version"])
}

pub(super) fn validate_target(
    viewer: &Viewer,
    binding: &Value,
    run: &Value,
    target: &Value,
    allow_finished: bool,
) -> Result<(), ReadError> {
    if binding["statementVersionId"] != target["statementVersionId"] {
        return Err(ReadError::Http(409, "陈述版本与运行不一致。"));
    }
    let reference = &target["observationRef"];
    let sequence = revision(&reference["sequence"]).ok_or(INVALID)?;
    let observed = observation(
        viewer.root,
        binding["runOwner"].as_str().ok_or(BINDING)?,
        target["runId"].as_str().ok_or(BINDING)?,
        sequence,
    )?;
    if !observed.is_some_and(|frame| frame["snapshot"]["stateDigest"] == reference["stateDigest"]) {
        return Err(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"));
    }
    if target["taskRef"].is_object() && !current_task(run, target) {
        return Err(ReadError::Http(409, "任务版本已改变，请重新核对。"));
    }
    if run["status"] != "running"
        && !(allow_finished
            && matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "error")
            ))
    {
        return Err(ReadError::Http(409, "只能干预运行中的研究。"));
    }
    Ok(())
}

pub(super) fn baseline(
    viewer: &Viewer,
    binding: &Value,
    target: &Value,
    base: &Value,
) -> Result<Option<Value>, ReadError> {
    let owner = binding["runOwner"].as_str().ok_or(BINDING)?;
    let run = target["runId"]
        .as_str()
        .filter(|value| id(value))
        .ok_or(BINDING)?;
    let dir = viewer
        .root
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(run);
    let task = &target["taskRef"];
    Ok(run_observations::observations(&dir, None)?
        .into_iter()
        .find_map(|mut frame| {
            let sources = frame["sources"].as_array_mut()?;
            let index = sources.iter().position(|row| {
                row["taskId"] == task["id"]
                    && row["taskVersion"] == task["version"]
                    && ["commit", "sourceDigest", "environmentDigest", "file"]
                        .iter()
                        .all(|key| row[*key].is_string() && row[*key] == base[*key])
            })?;
            Some(sources.swap_remove(index))
        }))
}

pub(super) fn installed_pack(run: &Value) -> Result<Value, ReadError> {
    if let Some(pack) = run["researchConfiguration"].get("libraryPack") {
        return Ok(pack.clone());
    }
    let environment = run["environment"].as_str().ok_or(INVALID)?;
    let source = run["source"].as_str().ok_or(INVALID)?;
    let task = run["task"].as_str().unwrap_or_default();
    let configuration =
        crate::research_configuration::with_source(json!({}), environment, source, task)?;
    Ok(configuration["libraryPack"].clone())
}

pub(in crate::research_projects) fn resolve_trial(
    viewer: &Viewer,
    project: &Project,
    project_id: &str,
    input: &Value,
    run: &Value,
) -> Result<Option<Value>, ReadError> {
    let Some(trial_id) = input["libraryTrialId"].as_str() else {
        return Ok(None);
    };
    if !hash(&input["libraryTrialDigest"]) {
        return Err(INVALID);
    }
    let frozen = record(
        &viewer
            .root
            .join("owners")
            .join(digest(viewer.owner))
            .join("library-trials")
            .join(format!("{trial_id}.json")),
    )?
    .ok_or(ReadError::Http(404, "试用候选不存在或不属于当前账号。"))?;
    let trial = &frozen["draft"];
    let check = &trial["check"];
    let receipt = &check["receipt"];
    let pack = &frozen["libraryPack"];
    let source = trial["source"].as_str().ok_or(TRIAL_CHANGED)?;
    if trial["id"] != trial_id
        || trial["digest"] != input["libraryTrialDigest"]
        || trial["status"] != "passed"
        || receipt["passed"] != true
        || check["receiptId"] != digest(&canonical_json(receipt))
        || receipt["draftDigest"] != trial["digest"]
        || receipt["sourceDigest"] != digest(source)
        || !pack.is_object()
        || receipt["libraryPackDigest"] != digest(&canonical_json(pack))
    {
        return Err(TRIAL_CHANGED);
    }
    let reference = &trial["release"];
    let asset = reference["assetId"].as_str().ok_or(TRIAL_CHANGED)?;
    let version = reference["version"].as_str().ok_or(TRIAL_CHANGED)?;
    let release = reads::detail_release(viewer.root, asset, version, viewer.owner)?;
    if rows(&reads::stored(viewer.root, asset)?["withdrawn"])
        .iter()
        .any(|item| item == version)
        || release["digest"] != reference["digest"]
        || !release["mathematics"].is_object()
    {
        return Err(TRIAL_CHANGED);
    }
    let target = &trial["target"]["ref"];
    if target.get("projectId").is_some_and(|id| id != project_id) {
        // A trial can be shared to another project only through a fresh binding to the same run.
        let old = Project::read(viewer, target["projectId"].as_str().ok_or(TRIAL_CHANGED)?)?;
        let _ = bound(viewer, &old, target)?;
    }
    super::library_proposal::check_target(viewer, project, project_id, target, &release)?;
    let installed = installed_pack(run)?;
    let missing = rows(&pack["modules"]).iter().any(|module| {
        !rows(&installed["modules"])
            .iter()
            .any(|saved| saved["file"] == module["file"] && saved["source"] == module["source"])
    });
    Ok(Some(json!({
        "schema":"theorem-os.research-library-candidate.v1","trial":trial,
        "projectId":project_id,"imports":trial["imports"],"libraryPack":pack,
        "dependencySources":frozen["dependencySources"],"candidateTarget":frozen["candidateTarget"],
        "requiresNewAttempt":run["status"] != "running" || missing,
    })))
}

fn parent_snapshot(viewer: &Viewer, parent: &Value, input: &Value) -> Result<Value, ReadError> {
    let old = &parent["target"];
    let new = &input["target"];
    if parent["kind"] != "proof-submission"
        || !old.is_object()
        || !parent["payload"]["source"].is_string()
    {
        return Err(ReadError::Http(404, "原候选证明不存在。"));
    }
    if parent["author"]["id"] != viewer.researcher {
        return Err(ReadError::Http(403, "只有原提交人能创建候选的新修订。"));
    }
    if parent["revision"] != input["revisionOf"]["expectedRevision"] {
        return Err(ReadError::Http(409, "资料已经更新，请重新核对当前版本。"));
    }
    if !parent["supersededBy"].is_null() || parent["continuation"]["action"] == "end" {
        return Err(ReadError::Http(
            409,
            "原候选已有后续修订或已结束，请打开最新候选。",
        ));
    }
    if old["runId"] != new["runId"]
        || old["statementVersionId"] != new["statementVersionId"]
        || old["taskRef"]["id"] != new["taskRef"]["id"]
    {
        return Err(ReadError::Http(409, "新修订必须属于同一运行、陈述和任务。"));
    }
    if parent["visibility"] == "members" && input["visibility"] == "public" {
        return Err(ReadError::Http(403, "成员候选的新修订不能直接公开。"));
    }
    let comments = rows(&parent["reviewComments"]);
    let responses = rows(&input["revisionOf"]["responses"]);
    let unique = responses
        .iter()
        .filter_map(|row| row["commentId"].as_str())
        .collect::<std::collections::HashSet<_>>();
    if responses.len() != unique.len()
        || comments.len() != responses.len()
        || !comments
            .iter()
            .all(|comment| comment["id"].as_str().is_some_and(|id| unique.contains(id)))
    {
        return Err(ReadError::Http(400, "请逐条回应上一版的评审意见。"));
    }
    let prior = &parent["candidateRevision"];
    let mut snapshot = json!({
        "source":parent["payload"]["source"],"base":parent["payload"]["base"],"target":old,
        "decision":parent["decision"],"comments":comments,
    });
    if let Some(check) = parent.get("proofCheck") {
        snapshot["proofCheck"] = check.clone();
    }
    Ok(json!({
        "parentFeedbackId":parent["id"],"parentRevision":parent["revision"],
        "rootFeedbackId":prior.get("rootFeedbackId").unwrap_or(&parent["id"]),
        "number":prior["number"].as_u64().unwrap_or(1) + 1,"responses":responses,
        "parentSnapshot":snapshot,
    }))
}

pub(super) fn visible_feedback(
    project: &Project,
    viewer: &Viewer,
    feedback_id: &Value,
) -> Result<Value, ReadError> {
    rows(&project.detail(viewer)?["feedback"])
        .iter()
        .find(|row| row["id"] == *feedback_id)
        .cloned()
        .ok_or(ReadError::Http(404, "反馈不存在。"))
}

pub(super) fn insert(
    viewer: &Viewer,
    project: &mut Project,
    project_id: &str,
    input: &Value,
) -> Result<Value, ReadError> {
    let request_id = validate(input)?;
    let key = digest(&format!("{}:{request_id}", viewer.researcher));
    let request_digest = digest(&canonical_json(&json!({"kind":"feedback","input":input})));
    if let Some(receipt) = project.0["requests"].get(&key) {
        if receipt["digest"] != request_digest {
            return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
        }
        return visible_feedback(project, viewer, &receipt["resultId"]);
    }
    if let Some(source) = input.get("sourceFeedbackId") {
        let feedback = visible_feedback(project, viewer, source).map_err(|error| match error {
            ReadError::Http(404, _) => ReadError::Http(404, "原始讨论不存在。"),
            _ => error,
        })?;
        if feedback["visibility"] == "members" && input["visibility"] == "public" {
            return Err(ReadError::Http(403, "不能将成员讨论作为公开反馈发布。"));
        }
    }
    let target = &input["target"];
    let (binding, run) = bound(viewer, project, target)?;
    let parent = input
        .get("revisionOf")
        .map(|revision| {
            rows(&project.0["feedback"])
                .iter()
                .position(|row| row["id"] == revision["feedbackId"])
                .ok_or(ReadError::Http(404, "原候选证明不存在。"))
        })
        .transpose()?;
    let parent_row = parent.map(|index| &project.0["feedback"][index]);
    let inherited = parent_row.and_then(|row| row["payload"].get("libraryTrial"));
    let fresh = resolve_trial(viewer, project, project_id, input, &run)?;
    let attachment = fresh.as_ref().or(inherited);
    validate_target(
        viewer,
        binding,
        &run,
        target,
        attachment.is_some_and(|value| value["requiresNewAttempt"] == true),
    )?;
    if input["visibility"] == "public"
        && (project.0["project"]["visibility"] != "public" || binding["exposure"] != "public")
    {
        return Err(ReadError::Http(403, "此运行尚未允许公开反馈内容。"));
    }
    let task = target
        .get("taskRef")
        .ok_or(ReadError::Http(400, "候选证明必须绑定精确任务版本。"))?;
    if baseline(viewer, binding, target, &input["base"])?.is_none() {
        return Err(ReadError::Http(409, "候选证明基线不匹配，请重新核对。"));
    }
    let candidate_revision = parent_row
        .map(|row| parent_snapshot(viewer, row, input))
        .transpose()?;
    if let Some(attachment) = attachment {
        let trial = &attachment["trial"];
        let fixed = &trial["target"]["ref"];
        if attachment["projectId"] != project_id
            || (inherited.is_none()
                && (trial["source"] != input["source"]
                    || fixed["runId"] != target["runId"]
                    || fixed["taskId"] != task["id"]
                    || fixed["taskVersion"] != task["version"]
                    || ["commit", "sourceDigest", "environmentDigest", "file"]
                        .iter()
                        .any(|key| fixed[*key] != input["base"][*key])))
        {
            return Err(ReadError::Http(
                409,
                "候选与固定试用的源码、基准或目标不一致。",
            ));
        }
        if input["visibility"] == "public" {
            return Err(ReadError::Http(403, "试用证据候选仅向项目成员开放。"));
        }
    } else if input.get("libraryTrialDigest").is_some() || input["shareLibraryTrial"] == true {
        return Err(SHARE);
    }
    let at = now();
    let author = viewer.author();
    let feedback_id = format!("feedback-{}", &key[..32]);
    let policy = if attachment.is_some() {
        "reviewed"
    } else {
        project.0["project"]["candidateDeliveryPolicy"]
            .as_str()
            .unwrap_or("direct")
    };
    let mut feedback = json!({
        "id":feedback_id,"requestId":request_id,"projectId":project_id,"author":author,
        "kind":"proof-submission","text":input["text"],
        "visibility":input["visibility"].as_str().unwrap_or("members"),
        "target":target,"payload":{"source":input["source"],"base":input["base"]},
        "candidateDelivery":{"policy":policy,"status":"checking"},
        "delivery":{"status":"not-sent","commandId":feedback_id},
        "decision":{"status":"pending","evidenceRefs":[]},
        "execution":{"status":"not-started","taskRefs":[],"resultRefs":[]},
        "revision":1,"createdAt":at,"updatedAt":at,
    });
    if let Some(attachment) = attachment {
        feedback["payload"]["libraryTrial"] = attachment.clone();
    }
    if let Some(source) = input.get("sourceFeedbackId") {
        feedback["sourceFeedbackId"] = source.clone();
    }
    if let Some(candidate_revision) = candidate_revision {
        feedback["candidateRevision"] = candidate_revision;
    }
    if let Some(parent) = parent {
        let parent = &mut project.0["feedback"][parent];
        if let Some(review) = parent.get("review") {
            feedback["review"] = review.clone();
        }
        parent["supersededBy"] = feedback_id.clone().into();
        if parent["candidateDelivery"].is_object()
            && parent["candidateDelivery"]["status"] != "dispatched"
        {
            parent["candidateDelivery"]["status"] = "withdrawn".into();
        }
        parent["continuation"] = json!({
            "action":"continue","actor":author,"text":input["text"],"createdAt":at,
            "target":target,"feedbackId":feedback_id,
        });
        if parent["review"].is_object() && parent["reviewContinuation"].is_null() {
            parent["reviewContinuation"] = parent["continuation"].clone();
        }
        bump(parent, &at)?;
    }
    if let Some(claim) = project.0["assignments"].as_array_mut().and_then(|claims| {
        claims.iter_mut().find(|claim| {
            claim["status"] == "claimed"
                && claim["author"]["id"] == author["id"]
                && ["runId", "statementVersionId", "taskRef"]
                    .iter()
                    .all(|key| claim["target"][*key] == target[*key])
        })
    }) {
        claim["status"] = "submitted".into();
        claim["feedbackId"] = feedback_id.clone().into();
        claim["updatedAt"] = at.clone().into();
    }
    list_mut(&mut project.0, "feedback")?.push(feedback.clone());
    let refs = json!({"feedbackId":feedback_id});
    add_event(
        &mut project.0,
        viewer,
        ("feedback-created", "提交研究反馈"),
        None,
        &refs,
    )?;
    add_contribution(
        &mut project.0,
        viewer,
        "proof-submission",
        "提出研究建议或候选成果",
        &refs,
    )?;
    project.0["requests"][key] = json!({"digest":request_digest,"resultId":feedback_id});
    Ok(feedback)
}

pub(super) fn submit(viewer: &Viewer, project_id: &str, input: &Value) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let requests = project.0["requests"]
        .as_object()
        .map_or(0, |items| items.len());
    let feedback = insert(viewer, &mut project, project_id, input)?;
    if project.0["requests"]
        .as_object()
        .map_or(0, |items| items.len())
        != requests
    {
        bump(&mut project.0["project"], &now())?;
        write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    }
    Ok(feedback)
}
