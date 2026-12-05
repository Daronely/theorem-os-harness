//! Human task handoffs and issue discussions stored in the research project record.
use super::view::{Project, Viewer};
use super::write::{add_event, bounded, list_mut, now, random_id, revision};
use super::{
    INVALID, MISSING, ReadError, Value, current_observation, digest, id, json, observation,
    participants::valid_target, person, project_file, rows, run,
};
use crate::record_file::write_record;
use theoremos_lean::configuration::canonical_json;

const FORBIDDEN: ReadError = ReadError::Http(403, "没有修改权限。");
const STALE: ReadError = ReadError::Http(409, "资料已经更新，请重新核对当前版本。");
const WRONG_STATEMENT: ReadError = ReadError::Http(409, "陈述版本与运行不一致。");
const WRONG_FEEDBACK: ReadError = ReadError::Http(400, "提交物与认领任务不一致。");

pub(crate) enum Route {
    CreateHandoff,
    RespondHandoff(String),
    CreateIssue,
    ReplyIssue(String),
    ResolveIssue(String),
}

pub(super) fn route(method: &str, path: &str) -> Option<(String, Route)> {
    if method != "POST" {
        return None;
    }
    let mut parts = path.strip_prefix("/api/research/theorems/")?.split('/');
    let project = parts.next()?.to_owned();
    let tail: Vec<_> = parts.collect();
    let action = match tail.as_slice() {
        ["handoffs"] => Route::CreateHandoff,
        ["handoffs", id, "respond"] => Route::RespondHandoff((*id).into()),
        ["issues"] => Route::CreateIssue,
        ["issues", id, "replies"] => Route::ReplyIssue((*id).into()),
        ["issues", id, "resolution"] => Route::ResolveIssue((*id).into()),
        _ => return None,
    };
    Some((project, action))
}

fn validate(route: &Route, input: &mut Value) -> Result<(), ReadError> {
    let allowed: &[&str] = match route {
        Route::CreateHandoff => &["recipientId", "target", "note", "feedbackIds"],
        Route::RespondHandoff(_) => &["action"],
        Route::CreateIssue => &[
            "title",
            "text",
            "target",
            "statementVersionId",
            "sourceFeedbackId",
        ],
        Route::ReplyIssue(_) => &["text", "kind", "replyTo", "feedbackIds"],
        Route::ResolveIssue(_) => &["text", "action", "proposalId", "feedbackIds"],
    };
    let fields = input.as_object().ok_or(INVALID)?;
    let valid_id = |value: &Value| value.as_str().is_some_and(id);
    if !valid_id(&input["requestId"])
        || fields.iter().any(|(key, value)| match key.as_str() {
            "requestId" => false,
            "expectedRevision" => revision(value).is_none(),
            "recipientId" | "statementVersionId" | "sourceFeedbackId" | "replyTo"
            | "proposalId" => !allowed.contains(&key.as_str()) || !valid_id(value),
            "feedbackIds" => {
                !allowed.contains(&key.as_str())
                    || !value
                        .as_array()
                        .is_some_and(|ids| ids.len() <= 20 && ids.iter().all(valid_id))
            }
            "target" => !allowed.contains(&"target") || !valid_target(value),
            "title" => !allowed.contains(&"title") || !bounded(value, 200, true),
            "text" | "note" => !allowed.contains(&key.as_str()) || !bounded(value, 4000, true),
            key => !allowed.contains(&key),
        })
    {
        return Err(INVALID);
    }
    let required: &[&str] = match route {
        Route::CreateHandoff => &["recipientId", "target", "note"],
        Route::RespondHandoff(_) => &["action"],
        Route::CreateIssue => &["title", "text"],
        Route::ReplyIssue(_) => &["text", "kind"],
        Route::ResolveIssue(_) => &["text", "action"],
    };
    if !required.iter().all(|key| fields.contains_key(*key)) {
        return Err(INVALID);
    }
    match route {
        Route::RespondHandoff(_)
            if !matches!(
                input["action"].as_str(),
                Some("accept" | "decline" | "cancel")
            ) =>
        {
            return Err(INVALID);
        }
        Route::ReplyIssue(_) if !matches!(input["kind"].as_str(), Some("comment" | "proposal")) => {
            return Err(INVALID);
        }
        Route::ResolveIssue(_)
            if !matches!(input["action"].as_str(), Some("resolve" | "reopen")) =>
        {
            return Err(INVALID);
        }
        _ => {}
    }
    if allowed.contains(&"feedbackIds") && input.get("feedbackIds").is_none() {
        input["feedbackIds"] = json!([]);
    }
    if let Some(expected) = revision(&input["expectedRevision"]) {
        input["expectedRevision"] = expected.into();
    }
    Ok(())
}

fn compare(current: &Value, input: &Value) -> Result<(), ReadError> {
    let expected =
        revision(&input["expectedRevision"]).ok_or(ReadError::Http(400, "请提供预期版本。"))?;
    if revision(current) != Some(expected) {
        return Err(STALE);
    }
    Ok(())
}

fn bump(record: &mut Value) -> Result<(), ReadError> {
    let version = revision(&record["revision"])
        .ok_or_else(|| ReadError::Invalid("invalid research revision".into()))?;
    record["revision"] = (version + 1).into();
    record["updatedAt"] = now().into();
    Ok(())
}

fn validate_bound_task(
    viewer: &Viewer,
    project: &Project,
    target: &Value,
    active_task: bool,
) -> Result<(), ReadError> {
    const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
    let run_id = target["runId"].as_str().ok_or(INVALID)?;
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(BINDING_MISSING)?;
    let owner = binding["runOwner"].as_str().ok_or(BINDING_MISSING)?;
    let stored = run(viewer.root, owner, run_id)?.ok_or(BINDING_MISSING)?;
    if binding["statementVersionId"] != target["statementVersionId"] {
        return Err(WRONG_STATEMENT);
    }
    let sequence = revision(&target["observationRef"]["sequence"]).ok_or(INVALID)?;
    let frame = observation(viewer.root, owner, run_id, sequence)?
        .filter(|frame| frame["snapshot"]["stateDigest"] == target["observationRef"]["stateDigest"])
        .ok_or(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"))?;
    if let Some(task) = target.get("taskRef") {
        let frame = if active_task {
            current_observation(viewer.root, owner, run_id, &stored)?
        } else {
            frame
        };
        let history = if active_task {
            &[]
        } else {
            rows(&frame["history"])
        };
        if !rows(&frame["inspection"]["tasks"])
            .iter()
            .chain(history)
            .any(|row| row["id"] == task["id"] && row["version"] == task["version"])
        {
            return Err(ReadError::Http(409, "任务版本已改变，请重新核对。"));
        }
    }
    Ok(())
}

fn feedback_references(
    viewer: &Viewer,
    project: &Project,
    ids: &[Value],
    target: &Value,
    exact_task: bool,
) -> Result<Vec<Value>, ReadError> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let detail = project.detail(viewer)?;
    ids.iter()
        .map(|id| {
            let feedback = rows(&detail["feedback"])
                .iter()
                .find(|feedback| &feedback["id"] == id)
                .ok_or(WRONG_FEEDBACK)?;
            let bound = &feedback["target"];
            if !target.is_null()
                && (bound["runId"] != target["runId"]
                    || bound["statementVersionId"] != target["statementVersionId"]
                    || (exact_task
                        && target.get("taskRef").is_some()
                        && bound["taskRef"] != target["taskRef"]))
            {
                return Err(WRONG_FEEDBACK);
            }
            Ok(feedback.clone())
        })
        .collect()
}

fn collaboration_list<'a>(
    project: &'a mut Project,
    field: &str,
) -> Result<&'a mut Vec<Value>, ReadError> {
    if project.0.get("collaboration").is_none() {
        project.0["collaboration"] = json!({"invitations":[], "handoffs":[], "issues":[]});
    }
    list_mut(&mut project.0["collaboration"], field)
}

fn same_task(left: &Value, right: &Value) -> bool {
    left["runId"] == right["runId"] && left["taskRef"] == right["taskRef"]
}

fn create_handoff(viewer: &Viewer, project: &Project, input: &Value) -> Result<Value, ReadError> {
    compare(&project.0["project"]["revision"], input)?;
    let target = &input["target"];
    let recipient = input["recipientId"].as_str().unwrap();
    if target.get("taskRef").is_none() || recipient == viewer.researcher {
        return Err(ReadError::Http(400, "认领必须绑定精确任务版本。"));
    }
    validate_bound_task(viewer, project, target, true)?;
    let summary = &project.0["project"];
    if summary["owner"]["id"] != recipient
        && !rows(&summary["members"])
            .iter()
            .any(|member| member["researcherId"] == recipient && member["role"] == "collaborator")
    {
        return Err(FORBIDDEN);
    }
    if !project.access(viewer).manage
        && !rows(&project.0["assignments"]).iter().any(|claim| {
            claim["author"]["id"] == viewer.researcher
                && claim["status"] == "claimed"
                && same_task(&claim["target"], target)
        })
    {
        return Err(FORBIDDEN);
    }
    if rows(&project.0["collaboration"]["handoffs"])
        .iter()
        .any(|item| item["status"] == "pending" && same_task(&item["target"], target))
    {
        return Err(STALE);
    }
    feedback_references(viewer, project, rows(&input["feedbackIds"]), target, true)?;
    let profile = person(viewer.root, recipient)?;
    let name = profile
        .as_ref()
        .and_then(|person| person["profile"]["displayName"].as_str())
        .unwrap_or("Researcher");
    let at = now();
    Ok(json!({
        "id":random_id()?, "projectId":summary["id"], "author":viewer.author(),
        "recipient":{"id":recipient, "displayName":name}, "target":target, "note":input["note"],
        "feedbackIds":input["feedbackIds"], "status":"pending", "revision":0, "createdAt":at, "updatedAt":at,
    }))
}

fn respond_handoff(
    viewer: &Viewer,
    project: &mut Project,
    record: &mut Value,
    input: &Value,
) -> Result<(), ReadError> {
    compare(&record["revision"], input)?;
    if record["status"] != "pending" {
        return Err(STALE);
    }
    let status = match input["action"].as_str().unwrap() {
        "accept" => {
            let target = &record["target"];
            validate_bound_task(viewer, project, target, true)?;
            if project.0.get("assignments").is_none() {
                project.0["assignments"] = json!([]);
            }
            let assignments = list_mut(&mut project.0, "assignments")?;
            if let Some(previous) = assignments.iter_mut().find(|item| {
                item["author"]["id"] == record["author"]["id"]
                    && item["status"] == "claimed"
                    && same_task(&item["target"], target)
            }) {
                previous["status"] = "released".into();
                previous["updatedAt"] = now().into();
            }
            if let Some(claimed) = assignments.iter_mut().find(|item| {
                item["author"]["id"] == viewer.researcher && same_task(&item["target"], target)
            }) {
                claimed["status"] = "claimed".into();
                claimed["updatedAt"] = now().into();
            } else {
                let at = now();
                assignments.push(json!({
                    "id":random_id()?, "author":viewer.author(), "target":target,
                    "status":"claimed", "createdAt":at, "updatedAt":at,
                }));
            }
            add_event(
                &mut project.0,
                viewer,
                ("assignment-updated", "更新人类参与者的任务认领"),
                None,
                &json!({"runId":target["runId"]}),
            )?;
            "accepted"
        }
        "decline" => "declined",
        _ => "cancelled",
    };
    record["status"] = status.into();
    bump(record)
}

fn create_issue(viewer: &Viewer, project: &Project, input: &Value) -> Result<Value, ReadError> {
    compare(&project.0["project"]["revision"], input)?;
    let target = &input["target"];
    if !target.is_null() {
        validate_bound_task(viewer, project, target, false)?;
    }
    if let Some(statement) = input.get("statementVersionId") {
        if !rows(&project.0["versions"])
            .iter()
            .any(|version| &version["id"] == statement)
        {
            return Err(MISSING);
        }
        if !target.is_null() && &target["statementVersionId"] != statement {
            return Err(WRONG_STATEMENT);
        }
    }
    let statement = input
        .get("statementVersionId")
        .or_else(|| target.get("statementVersionId"));
    if let Some(source_id) = input.get("sourceFeedbackId") {
        let sources = feedback_references(
            viewer,
            project,
            std::slice::from_ref(source_id),
            target,
            true,
        )?;
        let source = &sources[0];
        if let (Some(statement), Some(source_statement)) = (
            statement,
            source["target"]
                .get("statementVersionId")
                .or_else(|| source.get("statementVersionId")),
        ) && statement != source_statement
        {
            return Err(WRONG_STATEMENT);
        }
    }
    let at = now();
    let mut issue = json!({
        "id":random_id()?, "projectId":project.0["project"]["id"], "author":viewer.author(),
        "title":input["title"], "text":input["text"], "status":"open", "replies":[],
        "revision":0, "createdAt":at, "updatedAt":at,
    });
    for (field, value) in [
        ("target", input.get("target")),
        ("statementVersionId", statement),
        ("sourceFeedbackId", input.get("sourceFeedbackId")),
    ] {
        if let Some(value) = value {
            issue[field] = value.clone();
        }
    }
    Ok(issue)
}

fn reply_issue(
    viewer: &Viewer,
    project: &Project,
    issue: &mut Value,
    input: &Value,
) -> Result<(), ReadError> {
    compare(&issue["revision"], input)?;
    if issue["status"] != "open"
        || input
            .get("replyTo")
            .is_some_and(|id| !rows(&issue["replies"]).iter().any(|item| &item["id"] == id))
    {
        return Err(STALE);
    }
    feedback_references(
        viewer,
        project,
        rows(&input["feedbackIds"]),
        &issue["target"],
        false,
    )?;
    let mut reply = json!({
        "id":random_id()?, "author":viewer.author(), "kind":input["kind"],
        "text":input["text"], "feedbackIds":input["feedbackIds"], "createdAt":now(),
    });
    if let Some(reply_to) = input.get("replyTo") {
        reply["replyTo"] = reply_to.clone();
    }
    list_mut(issue, "replies")?.push(reply);
    bump(issue)
}

fn resolve_issue(
    viewer: &Viewer,
    project: &Project,
    issue: &mut Value,
    input: &Value,
) -> Result<(), ReadError> {
    compare(&issue["revision"], input)?;
    if input.get("proposalId").is_some_and(|id| {
        !rows(&issue["replies"])
            .iter()
            .any(|item| &item["id"] == id && item["kind"] == "proposal")
    }) {
        return Err(INVALID);
    }
    feedback_references(
        viewer,
        project,
        rows(&input["feedbackIds"]),
        &issue["target"],
        false,
    )?;
    if let Some(previous) = issue
        .as_object_mut()
        .and_then(|issue| issue.shift_remove("resolution"))
    {
        if issue.get("resolutionHistory").is_none() {
            issue["resolutionHistory"] = json!([]);
        }
        list_mut(issue, "resolutionHistory")?.push(previous);
    }
    issue["status"] = if input["action"] == "resolve" {
        "resolved"
    } else {
        "open"
    }
    .into();
    let mut resolution = json!({
        "author":viewer.author(), "text":input["text"], "feedbackIds":input["feedbackIds"],
        "createdAt":now(), "action":input["action"],
    });
    if let Some(proposal) = input.get("proposalId") {
        resolution["proposalId"] = proposal.clone();
    }
    issue["resolution"] = resolution;
    bump(issue)
}

pub(super) fn handle(
    viewer: &Viewer,
    project_id: &str,
    route: Route,
    input: Value,
) -> Result<(u16, Value), ReadError> {
    write(viewer, project_id, route, input, None)
}

pub(super) fn create_stage_issue(
    viewer: &Viewer,
    project_id: &str,
    input: Value,
    reference: Value,
) -> Result<(u16, Value), ReadError> {
    write(
        viewer,
        project_id,
        Route::CreateIssue,
        input,
        Some(reference),
    )
}

fn write(
    viewer: &Viewer,
    project_id: &str,
    route: Route,
    mut input: Value,
    stage_reference: Option<Value>,
) -> Result<(u16, Value), ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let access = project.access(viewer);
    let reply = matches!(route, Route::ReplyIssue(_));
    if !reply && !access.edit {
        return Err(FORBIDDEN);
    }
    validate(&route, &mut input)?;
    if reply && !access.member {
        return Err(FORBIDDEN);
    }
    let (kind, field, id) = match &route {
        Route::CreateHandoff => ("handoff".into(), "handoffs", None),
        Route::RespondHandoff(id) => (format!("handoff:{id}"), "handoffs", Some(id)),
        Route::CreateIssue => ("issue".into(), "issues", None),
        Route::ReplyIssue(id) => (format!("issue-reply:{id}"), "issues", Some(id)),
        Route::ResolveIssue(id) => (format!("issue-resolve:{id}"), "issues", Some(id)),
    };
    let entries = rows(&project.0["collaboration"][field]);
    let index = id
        .map(|id| {
            entries
                .iter()
                .position(|item| item["id"] == *id)
                .ok_or(MISSING)
        })
        .transpose()?;
    if matches!(route, Route::RespondHandoff(_)) {
        let entry = &entries[index.unwrap()];
        let actor = if input["action"] == "cancel" {
            "author"
        } else {
            "recipient"
        };
        if entry[actor]["id"] != viewer.researcher {
            return Err(FORBIDDEN);
        }
    }
    let status = if index.is_some() { 200 } else { 201 };
    let request_key = digest(&format!(
        "{}:{}",
        viewer.researcher,
        input["requestId"].as_str().unwrap()
    ));
    let request_digest = if let Some(reference) = &stage_reference {
        // Retries still refer to the same frozen stage after the project revision advances.
        let mut receipt_input = input.clone();
        if let Some(fields) = receipt_input.as_object_mut() {
            fields.shift_remove("expectedRevision");
            fields.insert("stageReference".into(), reference.clone());
        }
        digest(&canonical_json(
            &json!({"kind":kind, "input":receipt_input}),
        ))
    } else {
        digest(&canonical_json(&json!({"kind":kind, "input":input})))
    };
    if let Some(receipt) = project.0["requests"].get(&request_key) {
        if receipt["digest"] != request_digest {
            return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
        }
        let result = entries
            .iter()
            .find(|item| item["id"] == receipt["resultId"])
            .ok_or_else(|| ReadError::Invalid("missing collaboration receipt target".into()))?;
        return Ok((status, json!({"item":result})));
    }
    let mut record = index
        .map(|index| entries[index].clone())
        .unwrap_or_default();
    match route {
        Route::CreateHandoff => record = create_handoff(viewer, &project, &input)?,
        Route::RespondHandoff(_) => respond_handoff(viewer, &mut project, &mut record, &input)?,
        Route::CreateIssue => record = create_issue(viewer, &project, &input)?,
        Route::ReplyIssue(_) => reply_issue(viewer, &project, &mut record, &input)?,
        Route::ResolveIssue(_) => resolve_issue(viewer, &project, &mut record, &input)?,
    }
    if let Some(reference) = stage_reference {
        record["stageReference"] = reference;
    }
    let entries = collaboration_list(&mut project, field)?;
    match index {
        Some(index) => entries[index] = record.clone(),
        None => entries.push(record.clone()),
    }
    project.0["requests"][request_key] = json!({"digest":request_digest, "resultId":record["id"]});
    bump(&mut project.0["project"])?;
    write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    Ok((status, json!({"item":record})))
}
