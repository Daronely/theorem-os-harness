//! Reviewer changes and candidate comments modify the stored feedback and its project together.
use super::{
    INVALID, ReadError, Value,
    annotations::{bump, save_project},
    digest, feedback_observation, id, json,
    notifications::receipt,
    person, rows, run,
    view::{Project, Viewer},
    write::{add_event, bounded, list_mut, now, random_id, revision},
};
use crate::{run_list, run_observations};

type Result<T> = std::result::Result<T, ReadError>;
const FORBIDDEN: ReadError = ReadError::Http(403, "没有修改权限。");
const MISSING_FEEDBACK: ReadError = ReadError::Http(404, "反馈不存在。");
const MISSING_CANDIDATE: ReadError = ReadError::Http(404, "候选证明不存在。");
const MISSING_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const SELF_REVIEW: ReadError = ReadError::Http(403, "请交由另一位成员评审自己的提交。");

fn validate(input: &Value, review: bool) -> Result<()> {
    let fields = input.as_object().ok_or(INVALID)?;
    if !input["requestId"].as_str().is_some_and(id)
        || (!review && !bounded(&input["text"], 4000, true))
        || (review
            && !matches!(
                input["action"].as_str(),
                Some("claim" | "assign" | "resubmit")
            ))
    {
        return Err(INVALID);
    }
    for (key, value) in fields {
        let valid = match key.as_str() {
            "requestId" => true,
            "expectedRevision" => revision(value).is_some(),
            "text" => bounded(value, 4000, true),
            "reviewerId" if review => value.as_str().is_some_and(id),
            "action" if review => true,
            _ => false,
        };
        if !valid {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn compare(record: &Value, input: &Value) -> Result<()> {
    let expected =
        revision(&input["expectedRevision"]).ok_or(ReadError::Http(400, "请提供预期版本。"))?;
    if revision(&record["revision"]) != Some(expected) {
        return Err(ReadError::Http(409, "资料已经更新，请重新核对当前版本。"));
    }
    Ok(())
}

fn binding<'a>(
    project: &'a Project,
    viewer: &Viewer,
    target: &Value,
) -> Result<Option<(&'a Value, bool)>> {
    let Some(run_id) = target["runId"].as_str() else {
        return Ok(None);
    };
    let Some(binding) = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
    else {
        return Ok(None);
    };
    let access = project.access(viewer);
    if !access.visible {
        return Err(super::MISSING);
    }
    let Some(owner) = binding["runOwner"].as_str() else {
        return Ok(None);
    };
    let own = viewer.owner == owner;
    if (!own && !access.member && binding["exposure"] != "public")
        || run(viewer.root, owner, run_id)?.is_none()
    {
        return Ok(None);
    }
    Ok(Some((binding, own)))
}

fn check_grant(project: &Project, viewer: &Viewer, feedback: &Value) -> Result<()> {
    if feedback["target"].is_null() {
        return Ok(());
    }
    let field = match feedback["kind"].as_str() {
        Some("guidance") => "guidance",
        Some("plan-approval") => "approve",
        Some("proof-submission") => "proof",
        _ => "edit",
    };
    let (binding, owned) = binding(project, viewer, &feedback["target"])?.ok_or(MISSING_BINDING)?;
    let access = project.access(viewer);
    if owned || (access.member && access.edit && binding["grants"][field] == true) {
        Ok(())
    } else {
        Err(ReadError::Http(403, "没有这项运行操作权限。"))
    }
}

fn can_edit(project: &Project, researcher: &str) -> bool {
    let project = &project.0["project"];
    project["owner"]["id"] == researcher
        || rows(&project["members"])
            .iter()
            .any(|member| member["role"] == "collaborator" && member["researcherId"] == researcher)
}

fn feedback_index(project: &Project, viewer: &Viewer, feedback_id: &str) -> Result<usize> {
    let access = project.access(viewer);
    let (index, item) = rows(&project.0["feedback"])
        .iter()
        .enumerate()
        .find(|(_, item)| item["id"] == feedback_id)
        .ok_or(MISSING_FEEDBACK)?;
    let visible = access.member
        || item["visibility"] == "public"
        || (item["kind"] == "discussion"
            && item["authorReadable"] == true
            && item["author"]["id"] == viewer.researcher);
    if !visible
        || (!item["discussionContext"].is_null()
            && binding(project, viewer, &item["discussionContext"])?.is_none())
    {
        return Err(MISSING_FEEDBACK);
    }
    Ok(index)
}

fn ensure_array<'a>(record: &'a mut Value, field: &str) -> Result<&'a mut Vec<Value>> {
    if record[field].is_null() {
        record[field] = json!([]);
    }
    list_mut(record, field)
}

fn resubmit(
    project: &mut Project,
    index: usize,
    viewer: &Viewer,
    input: &Value,
    at: &str,
) -> Result<()> {
    let record = &project.0["feedback"][index];
    if record["author"]["id"] != viewer.researcher {
        return Err(ReadError::Http(403, "只有提交人能补充后重新送审。"));
    }
    if record["decision"]["status"] != "needs-info" || input["text"].is_null() {
        return Err(ReadError::Http(409, "请在待补充状态填写补充内容后送审。"));
    }
    if !record["reviewContinuation"].is_null() {
        return Err(ReadError::Http(
            409,
            "旧版本评审已经接续或结束，请修订当前任务的候选并重新检查后送审。",
        ));
    }
    let decision = record["decision"].clone();
    let actor = &decision["actor"];
    let previous_reviewer = record["review"].is_null()
        && actor["kind"] == "human"
        && actor["id"]
            .as_str()
            .is_some_and(|actor| can_edit(project, actor) && person(viewer.root, actor).is_ok());
    let record = &mut project.0["feedback"][index];
    ensure_array(record, "decisionHistory")?.push(decision.clone());
    if previous_reviewer {
        let mut reviewer = json!({"id":actor["id"]});
        if let Some(name) = actor.get("displayName") {
            reviewer["displayName"] = name.clone();
        }
        record["review"] =
            json!({"reviewer":reviewer,"assignedBy":viewer.author(),"assignedAt":at});
    }
    record["decision"] = json!({"status":"pending","evidenceRefs":[]});
    Ok(())
}

fn assign(
    project: &mut Project,
    index: usize,
    viewer: &Viewer,
    input: &Value,
    at: &str,
) -> Result<()> {
    let access = project.access(viewer);
    if !access.edit {
        return Err(ReadError::Http(403, "没有评审分配权限。"));
    }
    let record = &project.0["feedback"][index];
    check_grant(project, viewer, record)?;
    let claim = input["action"] == "claim";
    let current = &record["review"]["reviewer"]["id"];
    let author = &record["author"]["id"];
    let current_active = current != author
        && current
            .as_str()
            .is_some_and(|person| can_edit(project, person));
    let needs_current_reviewer = if claim {
        current_active
    } else {
        !access.manage
    };
    if needs_current_reviewer && current != &viewer.researcher {
        return Err(ReadError::Http(
            403,
            "只有项目发起者或当前评审可以移交评审。",
        ));
    }
    let reviewer_id = if claim {
        &viewer.researcher
    } else {
        input["reviewerId"]
            .as_str()
            .ok_or(ReadError::Http(400, "请选择评审人。"))?
    };
    if author == reviewer_id {
        return Err(SELF_REVIEW);
    }
    if !can_edit(project, reviewer_id) {
        return Err(FORBIDDEN);
    }
    let saved = person(viewer.root, reviewer_id)?.unwrap_or(Value::Null);
    let owner = if project.0["project"]["owner"]["id"] == reviewer_id {
        &project.0["owner"]
    } else {
        &saved["owner"]
    };
    let owner = owner
        .as_str()
        .filter(|owner| !owner.is_empty())
        .ok_or(ReadError::Http(403, "无法确认评审人的操作权限。"))?;
    if !record["target"].is_null() {
        check_grant(project, &Viewer::new(viewer.root, owner)?, record)?;
    }
    let display_name = saved["profile"]["displayName"]
        .as_str()
        .unwrap_or("Researcher");
    project.0["feedback"][index]["review"] = json!({
        "reviewer":{"id":reviewer_id,"displayName":display_name},
        "assignedBy":viewer.author(),"assignedAt":at,
    });
    Ok(())
}

pub(super) fn review_feedback(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
    input: Value,
) -> Result<Value> {
    if viewer.owner == "public" || viewer.owner.is_empty() {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let mut project = Project::read(viewer, project_id)?;
    validate(&input, true)?;
    let index = feedback_index(&project, viewer, feedback_id)?;
    let operation = format!("review:{feedback_id}");
    if receipt(viewer, &project.0, &operation, &input)?.is_some() {
        return Ok(project.0["feedback"][index].clone());
    }
    compare(&project.0["feedback"][index], &input)?;
    let at = now();
    let event = if input["action"] == "resubmit" {
        resubmit(&mut project, index, viewer, &input, &at)?;
        ("feedback-resubmitted", "补充材料并重新送审")
    } else {
        assign(&mut project, index, viewer, &input, &at)?;
        ("review-assigned", "指定反馈评审人")
    };
    let record = &mut project.0["feedback"][index];
    let mut history = json!({"action":input["action"],"actor":viewer.author(),"createdAt":at});
    if let Some(reviewer) = record["review"].get("reviewer") {
        history["reviewer"] = reviewer.clone();
    }
    if let Some(text) = input.get("text") {
        history["text"] = text.clone();
    }
    ensure_array(record, "reviewHistory")?.push(history);
    finish(&mut project, viewer, index, &input, &operation, event, &at)
}

pub(super) fn add_comment(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
    input: Value,
) -> Result<Value> {
    if viewer.owner == "public" || viewer.owner.is_empty() {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let mut project = Project::read(viewer, project_id)?;
    let access = project.access(viewer);
    if !access.edit {
        return Err(FORBIDDEN);
    }
    validate(&input, false)?;
    let index = rows(&project.0["feedback"])
        .iter()
        .position(|record| record["id"] == feedback_id && record["kind"] == "proof-submission")
        .ok_or(MISSING_CANDIDATE)?;
    let record = &project.0["feedback"][index];
    let operation = format!("review-comment:{feedback_id}");
    if receipt(viewer, &project.0, &operation, &input)?.is_some() {
        return Ok(record.clone());
    }
    compare(record, &input)?;
    if !record["review"].is_null()
        && record["review"]["reviewer"]["id"] != viewer.researcher
        && !access.manage
    {
        return Err(ReadError::Http(
            403,
            "此反馈由指定评审负责，请先办理评审移交。",
        ));
    }
    check_grant(&project, viewer, record)?;
    if record["author"]["id"] == viewer.researcher {
        return Err(SELF_REVIEW);
    }
    if !record["supersededBy"].is_null() {
        return Err(ReadError::Http(409, "请在最新候选上添加评审意见。"));
    }
    let at = now();
    ensure_array(&mut project.0["feedback"][index], "reviewComments")?.push(json!({
        "id":random_id()?,"author":viewer.author(),"text":input["text"],"createdAt":at,
    }));
    finish(
        &mut project,
        viewer,
        index,
        &input,
        &operation,
        ("candidate-review-comment", "补充候选评审意见"),
        &at,
    )
}

fn decision_input(input: &mut Value) -> Result<()> {
    let fields = input.as_object().ok_or(INVALID)?;
    let array = |value: &Value, valid: fn(&Value) -> bool| {
        value
            .as_array()
            .is_some_and(|items| items.len() <= 100 && items.iter().all(valid))
    };
    if !input["requestId"].as_str().is_some_and(id)
        || !matches!(
            input["status"].as_str(),
            Some("accepted" | "declined" | "needs-info")
        )
        || !bounded(&input["reason"], 4000, true)
        || fields.iter().any(|(name, value)| !match name.as_str() {
            "requestId" | "status" | "reason" => true,
            "expectedRevision" => revision(value).is_some(),
            "evidenceRefs" => array(value, |item| bounded(item, 512, true)),
            "planVersion" => bounded(value, 128, true),
            "taskRefs" => array(value, |item| {
                item.as_object().is_some_and(|fields| fields.len() == 2)
                    && item["id"].as_str().is_some_and(id)
                    && bounded(&item["version"], 128, true)
            }),
            _ => false,
        })
    {
        return Err(INVALID);
    }
    if let Some(expected) = revision(&input["expectedRevision"]) {
        input["expectedRevision"] = expected.into();
    }
    Ok(())
}

fn candidate_baseline(
    record: &Value,
    binding: &Value,
    run: &Value,
    original: &Value,
) -> Result<()> {
    let payload = &record["payload"];
    if !payload["source"].is_string() {
        return Err(MISSING_CANDIDATE);
    }
    let target = &record["target"];
    if binding["statementVersionId"] != target["statementVersionId"] {
        return Err(ReadError::Http(409, "陈述版本与运行不一致。"));
    }
    if original.is_null()
        || original["snapshot"]["stateDigest"] != target["observationRef"]["stateDigest"]
    {
        return Err(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"));
    }
    let observation = &run["observation"];
    let task = &target["taskRef"];
    if task.is_object()
        && !rows(&observation["inspection"]["tasks"])
            .iter()
            .any(|current| current["id"] == task["id"] && current["version"] == task["version"])
    {
        return Err(ReadError::Http(409, "任务版本已改变，请重新核对。"));
    }
    if run["status"] != "running"
        && !(payload["libraryTrial"]["requiresNewAttempt"] == true
            && matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "error")
            ))
    {
        return Err(ReadError::Http(409, "只能干预运行中的研究。"));
    }
    let base = &payload["base"];
    if !rows(&observation["sources"]).iter().any(|source| {
        task.is_object()
            && source["taskId"] == task["id"]
            && source["taskVersion"] == task["version"]
            && ["commit", "sourceDigest", "environmentDigest", "file"]
                .iter()
                .all(|key| source[*key].is_string() && source[*key] == base[*key])
    }) {
        return Err(ReadError::Http(
            409,
            "候选源码基准已变化，请先接续新版并重新检查。",
        ));
    }
    Ok(())
}

fn decision_evidence(input: &Value, frames: &[Value], observation: &Value) -> Result<Vec<String>> {
    let mut evidence = rows(&input["evidenceRefs"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if let Some(plan) = input["planVersion"].as_str() {
        evidence.push(format!("plan:{plan}"));
    }
    for task in rows(&input["taskRefs"]) {
        evidence.push(format!(
            "task:{}@{}",
            task["id"].as_str().unwrap(),
            task["version"].as_str().unwrap()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    evidence.retain(|reference| seen.insert(reference.clone()));
    let frames = || {
        frames
            .iter()
            .chain(observation.is_object().then_some(observation))
    };
    let edits = || {
        frames()
            .flat_map(|frame| rows(&frame["inspection"]["edits"]))
            .filter(|edit| edit["status"] == "applied")
    };
    for reference in &evidence {
        if let Some(edit) = reference.strip_prefix("edit:")
            && !edits().any(|saved| saved["id"] == edit)
        {
            return Err(ReadError::Http(409, "引用的计划修改尚无已应用证据。"));
        }
        if let Some(plan) = reference.strip_prefix("plan:")
            && !frames().any(|frame| frame["inspection"]["planVersion"] == plan)
            && !edits().any(|edit| edit["planVersion"] == plan)
        {
            return Err(ReadError::Http(409, "引用的计划版本尚无运行证据。"));
        }
        if reference.starts_with("task:")
            && !frames()
                .flat_map(|frame| {
                    rows(&frame["inspection"]["tasks"])
                        .iter()
                        .chain(rows(&frame["history"]))
                })
                .any(|task| {
                    if let (Some(id), Some(version)) =
                        (task["id"].as_str(), task["version"].as_str())
                    {
                        reference == &format!("task:{id}@{version}")
                    } else {
                        false
                    }
                })
        {
            return Err(ReadError::Http(409, "引用的任务版本尚无运行证据。"));
        }
    }
    Ok(evidence)
}

pub(super) fn decide_feedback(
    viewer: &Viewer,
    project_id: &str,
    feedback_id: &str,
    mut input: Value,
) -> Result<Value> {
    let mut project = Project::read(viewer, project_id)?;
    let access = project.access(viewer);
    if !access.edit {
        return Err(FORBIDDEN);
    }
    decision_input(&mut input)?;
    let index = rows(&project.0["feedback"])
        .iter()
        .position(|record| record["id"] == feedback_id)
        .ok_or(MISSING_FEEDBACK)?;
    let record = &project.0["feedback"][index];
    let operation = format!("decision:{feedback_id}");
    if receipt(viewer, &project.0, &operation, &input)?.is_some() {
        return Ok(record.clone());
    }
    compare(record, &input)?;
    if !record["review"].is_null()
        && record["review"]["reviewer"]["id"] != viewer.researcher
        && !access.manage
    {
        return Err(ReadError::Http(
            403,
            "此反馈由指定评审负责，请先办理评审移交。",
        ));
    }
    let accepts_candidate = input["status"] == "accepted"
        && record["kind"] == "proof-submission"
        && record["candidateDelivery"]["policy"] == "reviewed";
    if accepts_candidate {
        if record["author"]["id"] == viewer.researcher {
            return Err(SELF_REVIEW);
        }
        if record["proofCheck"]["status"] != "checked"
            || record["candidateDelivery"]["status"] == "withdrawn"
            || !record["supersededBy"].is_null()
            || record["continuation"]["action"] == "end"
            || matches!(
                record["decision"]["status"].as_str(),
                Some("needs-info" | "declined")
            )
        {
            return Err(ReadError::Http(
                409,
                "只有当前已检查且等待评审的候选可以批准投递。",
            ));
        }
    }
    check_grant(&project, viewer, record)?;
    let mut run = Value::Null;
    let mut frames = Vec::new();
    let mut bound = &Value::Null;
    if let Some(run_id) = record["target"]["runId"].as_str() {
        bound = binding(&project, viewer, &record["target"])?
            .ok_or(MISSING_BINDING)?
            .0;
        let owner = bound["runOwner"].as_str().ok_or(MISSING_BINDING)?;
        run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(MISSING_BINDING)?;
        let directory = viewer
            .root
            .join("owners")
            .join(digest(owner))
            .join("runs")
            .join(run_id);
        frames = run_observations::observations(&directory, None)?;
    }
    let original = record["target"]["observationRef"]["sequence"]
        .as_u64()
        .and_then(|sequence| {
            frames
                .iter()
                .find(|frame| frame["sequence"].as_u64() == Some(sequence))
        })
        .unwrap_or(&Value::Null);
    if accepts_candidate && record["candidateDelivery"]["status"] != "dispatched" {
        candidate_baseline(record, bound, &run, original)?;
    }
    let evidence = decision_evidence(&input, &frames, &run["observation"])?;
    let at = now();
    let mut actor = viewer.author();
    actor["kind"] = "human".into();
    let mut decision = json!({
        "status":input["status"],"actor":actor,"reason":input["reason"],"evidenceRefs":evidence,"decidedAt":at,
    });
    if let Some(task) = record["target"].get("taskRef") {
        decision["sourceTaskRef"] = task.clone();
    }
    if let Some(plan) = original["inspection"]["planVersion"]
        .as_str()
        .filter(|plan| !plan.is_empty())
    {
        decision["sourcePlanVersion"] = plan.into();
    }
    let record = &mut project.0["feedback"][index];
    if !matches!(
        record["decision"]["status"].as_str(),
        Some("pending" | "not-recorded")
    ) {
        let previous = record["decision"].clone();
        ensure_array(record, "decisionHistory")?.push(previous);
    }
    record["decision"] = decision;
    if input["status"] == "accepted"
        && record["candidateDelivery"].is_object()
        && record["payload"]["libraryTrial"]["requiresNewAttempt"] == true
    {
        record["candidateDelivery"]["status"] = "approved".into();
        record["candidateDelivery"]["approvedBy"] = viewer.author();
        record["candidateDelivery"]["approvedAt"] = at.clone().into();
    }
    if input["status"] != "accepted"
        && record["candidateDelivery"]["policy"] == "reviewed"
        && record["candidateDelivery"]["status"] == "approved"
    {
        record["candidateDelivery"] = json!({"policy":"reviewed","status":"awaiting-review"});
    }
    feedback_observation::execution(record, &run["observation"], &Value::Null);
    finish(
        &mut project,
        viewer,
        index,
        &input,
        &operation,
        ("feedback-decided", "记录研究反馈处理决定"),
        &at,
    )
}

fn finish(
    project: &mut Project,
    viewer: &Viewer,
    index: usize,
    input: &Value,
    operation: &str,
    event: (&str, &str),
    at: &str,
) -> Result<Value> {
    bump(&mut project.0["feedback"][index], at)?;
    let feedback = project.0["feedback"][index].clone();
    let feedback_id = feedback["id"].as_str().ok_or(MISSING_FEEDBACK)?;
    let project_id = project.0["project"]["id"]
        .as_str()
        .ok_or(super::MISSING)?
        .to_owned();
    add_event(
        &mut project.0,
        viewer,
        event,
        None,
        &json!({"feedbackId":feedback_id}),
    )?;
    save_project(
        viewer,
        &project_id,
        &mut project.0,
        operation,
        input,
        feedback_id,
    )?;
    Ok(feedback)
}

#[cfg(test)]
mod tests {
    use super::super::{digest, notifications::test_directory, project_file};
    use super::*;
    use crate::record_file::{read_record, write_record};

    #[test]
    fn reviewed_candidate_requires_current_source_and_frozen_observation() {
        let original = json!({"snapshot":{"stateDigest":"old-state"}});
        let binding = json!({"statementVersionId":"statement"});
        let record = json!({
            "target":{"statementVersionId":"statement","observationRef":{"stateDigest":"old-state"},
                "taskRef":{"id":"lemma","version":"original"}},
            "payload":{"source":"candidate","base":{"commit":"saved","sourceDigest":"old-source",
                "environmentDigest":"environment","file":"Submission.lean"}}
        });
        let mut run = json!({"status":"running","observation":{
            "inspection":{"tasks":[{"id":"lemma","version":"original"}]},
            "sources":[{"taskId":"lemma","taskVersion":"original","commit":"saved",
                "sourceDigest":"old-source","environmentDigest":"environment","file":"Submission.lean"}]
        }});
        candidate_baseline(&record, &binding, &run, &original).unwrap();
        assert!(matches!(
            candidate_baseline(&record, &binding, &run, &Value::Null),
            Err(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"))
        ));
        run["observation"]["sources"][0]["sourceDigest"] = "new-source".into();
        assert!(matches!(
            candidate_baseline(&record, &binding, &run, &original),
            Err(ReadError::Http(
                409,
                "候选源码基准已变化，请先接续新版并重新检查。"
            ))
        ));
    }

    #[test]
    fn review_keeps_the_assigned_reviewer_and_checks_live_grants_before_new_comments() {
        let temp = test_directory();
        let author = Viewer::new(temp.path(), "account:author").unwrap();
        let reviewer = Viewer::new(temp.path(), "account:reviewer").unwrap();
        let other = Viewer::new(temp.path(), "account:other").unwrap();
        let project_id = "sample-project";
        let feedback_id = "candidate";
        let project_path = project_file(temp.path(), project_id).unwrap();
        let run_path = temp
            .path()
            .join("owners")
            .join(digest(author.owner))
            .join("runs/run-a/run.json");
        write_record(
            &run_path,
            &json!({"owner":author.owner,"run":{"id":"run-a"}}),
        )
        .unwrap();
        for viewer in [&reviewer, &other] {
            let path = temp
                .path()
                .join("research/people")
                .join(format!("{}.json", viewer.researcher));
            write_record(
                &path,
                &json!({"owner":viewer.owner,"profile":{"displayName":"Reviewer from disk"}}),
            )
            .unwrap();
        }
        let initial = json!({
            "owner":author.owner,"requests":{},"activity":[],"contributions":[],
            "project":{"id":project_id,"owner":author.author(),"revision":7,"visibility":"members","members":[
                {"researcherId":reviewer.researcher,"role":"collaborator"},
                {"researcherId":other.researcher,"role":"collaborator"},
            ]},
            "bindings":[{"runId":"run-a","runOwner":author.owner,"grants":{"proof":false}}],
            "feedback":[{"id":feedback_id,"author":author.author(),"kind":"proof-submission","revision":2,
                "target":{"runId":"run-a"},"decision":{"status":"needs-info","reason":"Show the premise."}}],
        });
        write_record(&project_path, &initial).unwrap();
        let assign = json!({"requestId":"assign","action":"assign","reviewerId":reviewer.researcher,"expectedRevision":2});
        assert!(matches!(
            review_feedback(&author, project_id, feedback_id, assign.clone()),
            Err(ReadError::Http(403, _))
        ));
        let mut saved = initial.clone();
        saved["bindings"][0]["grants"]["proof"] = true.into();
        write_record(&project_path, &saved).unwrap();
        let review = review_feedback(&author, project_id, feedback_id, assign.clone()).unwrap();
        assert_eq!(
            review["review"]["reviewer"]["displayName"],
            "Reviewer from disk"
        );
        assert!(matches!(
            review_feedback(
                &other,
                project_id,
                feedback_id,
                json!({"requestId":"steal","action":"claim","expectedRevision":3})
            ),
            Err(ReadError::Http(403, _))
        ));
        let supplemented = review_feedback(&author, project_id, feedback_id, json!({
            "requestId":"supplement","action":"resubmit","expectedRevision":3,"text":"The premise is already stated.",
        })).unwrap();
        assert_eq!(supplemented["decision"]["status"], "pending");
        assert_eq!(
            supplemented["review"]["reviewer"]["id"],
            reviewer.researcher
        );
        assert_eq!(
            supplemented["decisionHistory"][0]["reason"],
            "Show the premise."
        );
        assert_eq!(
            review_feedback(&author, project_id, feedback_id, assign).unwrap(),
            supplemented
        );
        let comment =
            json!({"requestId":"comment","expectedRevision":4,"text":"The premise is clear."});
        assert!(matches!(
            add_comment(&other, project_id, feedback_id, comment.clone()),
            Err(ReadError::Http(403, _))
        ));
        assert!(matches!(
            add_comment(&author, project_id, feedback_id, comment.clone()),
            Err(ReadError::Http(403, _))
        ));
        let commented = add_comment(&reviewer, project_id, feedback_id, comment.clone()).unwrap();
        assert_eq!(commented["reviewComments"][0]["text"], comment["text"]);
        let mut saved = read_record(&project_path).unwrap().unwrap();
        assert_eq!(saved["project"]["revision"], 10);
        assert_eq!(saved["activity"][2]["type"], "candidate-review-comment");
        saved["bindings"][0]["grants"]["proof"] = false.into();
        write_record(&project_path, &saved).unwrap();
        assert_eq!(
            add_comment(&reviewer, project_id, feedback_id, comment).unwrap(),
            commented
        );
        assert!(matches!(
            add_comment(
                &reviewer,
                project_id,
                feedback_id,
                json!({
                    "requestId":"grant-revoked","expectedRevision":5,"text":"Another comment.",
                })
            ),
            Err(ReadError::Http(403, _))
        ));
    }
}
