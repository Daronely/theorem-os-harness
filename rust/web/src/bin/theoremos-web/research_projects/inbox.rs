use super::{
    INVALID, MISSING, ReadError, Value, id, json, notifications, participants, rows,
    view::{Access, Project, Viewer, all_projects},
};
use url::form_urlencoded::Serializer;

type Result<T> = std::result::Result<T, ReadError>;

fn href(
    project: &Value,
    target: &Value,
    version: &Value,
    extra: Option<(&str, &str)>,
    anchor: &str,
) -> String {
    let mut query = Serializer::new(String::new());
    query.append_pair("id", text(&project["id"]));
    if !target.is_null() {
        query.append_pair("run", text(&target["runId"]));
        query.append_pair("version", text(&target["statementVersionId"]));
        task_query(&mut query, &target["taskRef"]);
    } else if let Some(version) = version.as_str() {
        query.append_pair("version", version);
    }
    if let Some((key, value)) = extra {
        query.append_pair(key, value);
    }
    format!("theorems.html?{}{anchor}", query.finish())
}

fn task_query(query: &mut Serializer<'_, String>, task: &Value) {
    if !task.is_null() {
        query.append_pair("task", text(&task["id"]));
        query.append_pair("taskVersion", text(&task["version"]));
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn revision(item: &Value) -> &Value {
    item["invitation"]
        .get("revision")
        .unwrap_or(&item["handoff"]["revision"])
}

fn add(items: &mut Vec<Value>, state: &Value, project: &Value, mut item: Value) {
    let saved = &state["inbox"][text(&item["id"])];
    let mark = if saved["revision"].is_null() || &saved["revision"] == revision(&item) {
        saved
    } else {
        &Value::Null
    };
    if item["category"].is_null() {
        item["category"] = if item["resolved"] == true
            || matches!(item["kind"].as_str(), Some("update" | "claim"))
        {
            "progress"
        } else if matches!(
            item["kind"].as_str(),
            Some("reply" | "needs-info" | "annotation")
        ) {
            "reply"
        } else {
            "decision"
        }
        .into();
    }
    item["projectId"] = project["id"].clone();
    item["projectTitle"] = project["title"].clone();
    item["read"] = mark["read"]
        .as_bool()
        .or_else(|| item["read"].as_bool())
        .unwrap_or_default()
        .into();
    item["processed"] = mark["processed"].as_bool().unwrap_or_default().into();
    if item["text"].is_null() {
        item.as_object_mut().unwrap().shift_remove("text");
    }
    items.push(item);
}

fn addressed(record: &Value, viewer: &Viewer) -> bool {
    record["recipient"]["id"] == viewer.researcher || record["author"]["id"] == viewer.researcher
}

fn invitation_items(project: &Project, viewer: &Viewer, visible: bool, mut add: impl FnMut(Value)) {
    let stored = &project.0;
    for invitation in rows(&stored["collaboration"]["invitations"])
        .iter()
        .filter(|item| addressed(item, viewer))
    {
        let item = participants::invitation_view(stored, invitation);
        let pending = item["status"] == "pending";
        let recipient = item["recipient"]["id"] == viewer.researcher;
        let destination = if visible {
            href(
                &stored["project"],
                &Value::Null,
                &Value::Null,
                None,
                "#collaboration-members",
            )
        } else {
            String::new()
        };
        add(json!({
            "id":format!("invitation:{}", text(&item["id"])),
            "kind":item["kind"],"title":item["note"],"createdAt":item["updatedAt"],
            "category":if pending && recipient {"decision"} else {"progress"},
            "read":pending && item["author"]["id"] == viewer.researcher,
            "resolved":!pending,"invitation":item,"href":destination,
        }));
    }
}

fn bound<'a>(detail: &'a Value, target: &Value) -> Option<&'a Value> {
    rows(&detail["runs"])
        .iter()
        .find(|run| run["runId"] == target["runId"])
}

fn assignment_items(
    project: &Project,
    detail: &Value,
    viewer: &Viewer,
    mut add: impl FnMut(Value),
) {
    let stored = &project.0;
    for handoff in rows(&stored["collaboration"]["handoffs"])
        .iter()
        .filter(|item| addressed(item, viewer))
    {
        if bound(detail, &handoff["target"]).is_none() {
            continue;
        }
        let pending = handoff["status"] == "pending";
        add(json!({
            "id":format!("handoff:{}", text(&handoff["id"])),"kind":"handoff",
            "title":handoff["note"],"createdAt":handoff["updatedAt"],
            "category":if pending && handoff["recipient"]["id"] == viewer.researcher {"decision"} else {"progress"},
            "read":pending && handoff["author"]["id"] == viewer.researcher,
            "handoff":handoff,"resolved":!pending,
            "href":href(&stored["project"], &handoff["target"], &Value::Null, None, "#collaboration-task-workspace"),
        }));
    }
    for claim in rows(&stored["assignments"]) {
        if claim["author"]["id"] != viewer.researcher
            || claim["status"] == "released"
            || bound(detail, &claim["target"]).is_none()
        {
            continue;
        }
        add(json!({
            "id":format!("claim:{}", text(&claim["id"])),"kind":"claim",
            "title":text(&claim["target"]["taskRef"]["id"]),"text":claim["status"],"createdAt":claim["updatedAt"],
            "resolved":claim["status"] == "submitted",
            "href":href(&stored["project"], &claim["target"], &Value::Null, None, "#collaboration-task-workspace"),
        }));
    }
}

fn feedback_items(
    project: &Project,
    detail: &Value,
    viewer: &Viewer,
    access: &Access,
    mut add: impl FnMut(Value),
) {
    let project = &project.0["project"];
    for feedback in rows(&detail["feedback"]) {
        let decision = &feedback["decision"];
        let status = decision["status"].as_str();
        let authored = feedback["author"]["id"] == viewer.researcher;
        let active = feedback["supersededBy"].is_null()
            && feedback["candidateDelivery"]["status"] != "withdrawn";
        let reviewable = active
            && feedback["continuation"].is_null()
            && feedback["reviewContinuation"].is_null();
        let needs_info = active
            && feedback["continuation"]["action"] != "end"
            && authored
            && status == Some("needs-info");
        let reviewer = &feedback["review"]["reviewer"]["id"];
        let permission = match feedback["kind"].as_str() {
            Some("guidance") => "guidance",
            Some("plan-approval") => "approve",
            Some("proof-submission") => "proof",
            _ => "edit",
        };
        let target = &feedback["target"];
        let reviewing = access.edit
            && reviewable
            && !authored
            && if feedback["review"].is_null() {
                access.manage
            } else {
                reviewer == &viewer.researcher
            }
            && matches!(status, Some("pending" | "not-recorded"))
            && (feedback["kind"] != "proof-submission"
                || feedback["proofCheck"]["status"] == "checked")
            && (target.is_null()
                || bound(detail, target).is_some_and(|run| run["permissions"][permission] == true));
        let feedback_id = text(&feedback["id"]);
        let anchor = format!("#feedback-{feedback_id}");
        let destination = || {
            href(
                project,
                target,
                &feedback["statementVersionId"],
                None,
                &anchor,
            )
        };
        if needs_info || reviewing {
            let revision = rows(&feedback["reviewHistory"]).len();
            let (kind, id) = if needs_info {
                (
                    "needs-info",
                    format!(
                        "needs-info:{feedback_id}:{revision}:{}",
                        text(&decision["decidedAt"])
                    ),
                )
            } else {
                ("review", format!("review:{feedback_id}:{revision}"))
            };
            add(json!({
                "id":id,"kind":kind,"feedbackId":feedback_id,"title":feedback["text"],"text":decision["reason"],
                "createdAt":feedback["updatedAt"],"resolved":false,"href":destination(),
            }));
        }
        let reviewer_active = !reviewer.is_null()
            && reviewer != &feedback["author"]["id"]
            && (reviewer == &project["owner"]["id"]
                || rows(&project["members"]).iter().any(|member| {
                    &member["researcherId"] == reviewer && member["role"] == "collaborator"
                }));
        if access.manage
            && !feedback["review"].is_null()
            && !reviewer_active
            && reviewable
            && matches!(status, Some("pending" | "not-recorded" | "needs-info"))
        {
            add(json!({
                "id":format!("review-reassign:{feedback_id}:{}", text(&feedback["review"]["assignedAt"])),
                "kind":"review","feedbackId":feedback_id,"title":feedback["text"],"reviewReassignment":true,
                "createdAt":project["updatedAt"],"resolved":false,"href":destination(),
            }));
        }
        if authored {
            for comment in rows(&feedback["reviewComments"]) {
                if !comment["anchor"].is_null() || comment["author"]["id"] == viewer.researcher {
                    continue;
                }
                let comment_id = text(&comment["id"]);
                add(json!({
                    "id":format!("review-comment:{comment_id}"),"kind":"update",
                    "title":format!("{} · {}", text(&comment["author"]["displayName"]), text(&feedback["text"])),
                    "text":comment["text"],"createdAt":comment["createdAt"],"resolved":false,
                    "href":href(project, target, &feedback["statementVersionId"], Some(("reviewComment", comment_id)), &anchor),
                }));
            }
        }
    }
}

fn issue_items(project: &Value, viewer: &Viewer, mut add: impl FnMut(Value)) {
    for issue in rows(&project["collaboration"]["issues"]) {
        let resolutions = rows(&issue["resolutionHistory"])
            .iter()
            .chain(issue.get("resolution").filter(|item| !item.is_null()))
            .collect::<Vec<_>>();
        let replies = rows(&issue["replies"]);
        if issue["author"]["id"] != viewer.researcher
            && !replies
                .iter()
                .any(|reply| reply["author"]["id"] == viewer.researcher)
            && !resolutions
                .iter()
                .any(|item| item["author"]["id"] == viewer.researcher)
        {
            continue;
        }
        let issue_id = text(&issue["id"]);
        let anchor = format!("#issue-{issue_id}");
        let destination = |version| {
            href(
                &project["project"],
                &issue["target"],
                version,
                None,
                &anchor,
            )
        };
        if let Some(last) = replies
            .last()
            .filter(|last| last["author"]["id"] != viewer.researcher)
        {
            add(json!({
                "id":format!("reply:{}", text(&last["id"])),"kind":"reply","title":issue["title"],
                "text":last["text"],"createdAt":last["createdAt"],"resolved":issue["status"] == "resolved",
                "href":destination(&Value::Null),
            }));
        }
        for (index, resolution) in resolutions.iter().enumerate() {
            if resolution["author"]["id"] == viewer.researcher {
                continue;
            }
            let action = resolution["action"].as_str().unwrap_or("resolve");
            add(json!({
                "id":format!("issue-resolution:{issue_id}:{index}"),"kind":"reply","issueAction":action,
                "category":if action == "resolve" {"progress"} else {"reply"},
                "title":issue["title"],"text":resolution["text"],"createdAt":resolution["createdAt"],
                "resolved":action == "resolve" || issue["status"] == "resolved" || index + 1 < resolutions.len(),
                "href":destination(&issue["statementVersionId"]),
            }));
        }
    }
}

fn annotation_items(
    project: &Value,
    detail: &Value,
    viewer: &Viewer,
    manage: bool,
    mut add: impl FnMut(Value),
) {
    for annotation in rows(&project["annotations"]) {
        let target = &annotation["target"];
        if bound(detail, target).is_none() {
            continue;
        }
        let feedback_id = annotation["feedbackId"].as_str();
        let feedback = feedback_id.and_then(|id| {
            rows(&detail["feedback"])
                .iter()
                .find(|item| item["id"] == id)
        });
        if feedback_id.is_some() && feedback.is_none() {
            continue;
        }
        let feedback = feedback.unwrap_or(&Value::Null);
        let replies = rows(&annotation["replies"]);
        let last_reply = replies.last().unwrap_or(&Value::Null);
        let resolution = &annotation["resolution"];
        let last = &annotation["lastAction"];
        let (action, actor, date) = if !last.is_null() {
            (text(&last["action"]), &last["actor"], &last["createdAt"])
        } else if !resolution.is_null() {
            ("resolve", &resolution["actor"], &resolution["createdAt"])
        } else if !last_reply.is_null() {
            ("reply", &last_reply["author"], &last_reply["createdAt"])
        } else {
            ("create", &annotation["author"], &annotation["createdAt"])
        };
        if actor["id"] == viewer.researcher {
            continue;
        }
        let involved = manage
            || annotation["author"]["id"] == viewer.researcher
            || replies
                .iter()
                .any(|reply| reply["author"]["id"] == viewer.researcher)
            || feedback["author"]["id"] == viewer.researcher
            || feedback["review"]["reviewer"]["id"] == viewer.researcher
            || rows(&project["assignments"]).iter().any(|claim| {
                claim["author"]["id"] == viewer.researcher
                    && claim["status"] == "claimed"
                    && claim["target"]["runId"] == target["runId"]
                    && claim["target"]["taskRef"] == target["taskRef"]
            });
        if !involved {
            continue;
        }
        let id = text(&annotation["id"]);
        let mut query = Serializer::new(String::new());
        query.append_pair("project", text(&project["project"]["id"]));
        query.append_pair("run", text(&target["runId"]));
        query.append_pair("tab", "route");
        query.append_pair("annotation", id);
        task_query(&mut query, &target["taskRef"]);
        if let Some(feedback_id) = feedback_id {
            query.append_pair("feedback", feedback_id);
        }
        add(json!({
            "id":format!("annotation:{id}:{}", annotation["revision"]),
            "kind":"annotation","annotationAction":action,"title":annotation["text"],
            "text":match action {"resolve" => &resolution["text"], "reopen" => &Value::Null, _ => &last_reply["text"]},
            "createdAt":date,"resolved":annotation["status"] == "resolved",
            "href":format!("problem.html?{}#{id}", query.finish()),
        }));
    }
}

fn project_items(project: &Project, viewer: &Viewer, mut add: impl FnMut(Value)) -> Result<()> {
    let access = project.access(viewer);
    invitation_items(project, viewer, access.visible, &mut add);
    if access.visible {
        let detail = project.detail(viewer)?;
        if access.member {
            assignment_items(project, &detail, viewer, &mut add);
        }
        feedback_items(project, &detail, viewer, &access, &mut add);
        if access.member {
            issue_items(&project.0, viewer, &mut add);
            annotation_items(&project.0, &detail, viewer, access.manage, &mut add);
        }
    }
    Ok(())
}

fn project_notification(project: &Value, notification: &Value) -> Value {
    let id = notification["feedbackId"].as_str();
    let feedback = id
        .and_then(|id| {
            rows(&project["feedback"])
                .iter()
                .find(|item| item["id"] == id)
        })
        .unwrap_or(&Value::Null);
    let reason = if notification["type"] == "feedback-decided" {
        &feedback["decision"]["reason"]
    } else {
        &Value::Null
    };
    let anchor = id.map(|id| format!("#feedback-{id}")).unwrap_or_default();
    json!({
        "id":format!("update:{}", text(&notification["id"])),"kind":"update",
        "title":feedback.get("text").unwrap_or(&notification["summary"]),"text":reason,
        "createdAt":notification["createdAt"],"resolved":false,"read":notification["read"],
        "href":href(&project["project"], &feedback["target"],
            feedback.get("statementVersionId").unwrap_or(&notification["statementVersionId"]), None, &anchor),
    })
}

pub(super) fn inbox_items(viewer: &Viewer, state: &Value, recent: &[Value]) -> Result<Vec<Value>> {
    let projects = all_projects(viewer)?;
    let mut items = Vec::new();
    for project in &projects {
        project_items(project, viewer, |item| {
            add(&mut items, state, &project.0["project"], item)
        })?;
    }
    for notification in recent {
        if let Some(project) = projects
            .iter()
            .find(|project| project.0["project"]["id"] == notification["projectId"])
        {
            add(
                &mut items,
                state,
                &project.0["project"],
                project_notification(&project.0, notification),
            );
        }
    }
    items.sort_by(|a, b| text(&b["createdAt"]).cmp(text(&a["createdAt"])));
    Ok(items)
}

pub(super) fn list(viewer: &Viewer) -> Result<Value> {
    let state = notifications::owner_state(viewer)?;
    let items = inbox_items(viewer, &state, &notifications::recent(viewer, &state)?)?;
    let mut unread = 0;
    let mut decision = 0;
    let mut reply = 0;
    let mut progress = 0;
    for item in &items {
        let new = item["read"] == false;
        let actionable = item["processed"] == false && item["resolved"] == false;
        unread += usize::from(new);
        match item["category"].as_str() {
            Some("decision") if actionable => decision += 1,
            Some("reply") if actionable => reply += 1,
            Some("progress") if new => progress += 1,
            _ => {}
        }
    }
    Ok(
        json!({"items":items,"unread":unread,"pending":decision+reply,
        "counts":{"decision":decision,"reply":reply,"progress":progress}}),
    )
}

fn mark_item(state: &mut Value, item: &Value, action: &str) -> Result<()> {
    let mark = &mut state["inbox"][text(&item["id"])];
    if mark.is_null() {
        *mark = json!({});
    }
    if !mark.is_object() {
        return Err(ReadError::Invalid("invalid research inbox mark".into()));
    }
    let revision = revision(item);
    if !mark["revision"].is_null() && &mark["revision"] != revision {
        mark["read"] = false.into();
        mark["processed"] = false.into();
    }
    if revision.is_null() {
        mark.as_object_mut().unwrap().shift_remove("revision");
    } else {
        mark["revision"] = revision.clone();
    }
    match action {
        "read" | "unread" => mark["read"] = (action == "read").into(),
        _ => mark["processed"] = (action == "done").into(),
    }
    Ok(())
}

pub(super) fn mark(viewer: &Viewer, item_id: &str, input: Value) -> Result<Value> {
    let Some(action @ ("read" | "unread" | "done" | "reopen")) = input["action"].as_str() else {
        return Err(INVALID);
    };
    if !input["requestId"].as_str().is_some_and(id)
        || input.as_object().is_none_or(|fields| fields.len() != 2)
    {
        return Err(INVALID);
    }
    let mut state = notifications::owner_state(viewer)?;
    notifications::mutate(
        viewer,
        &mut state,
        &format!("inbox:{item_id}"),
        &input,
        |state| {
            let items = inbox_items(viewer, state, &notifications::recent(viewer, state)?)?;
            let item = items
                .iter()
                .find(|item| item["id"] == item_id)
                .ok_or(MISSING)?;
            mark_item(state, item, action)
        },
    )?;
    list(viewer)
}

pub(super) fn read_all(viewer: &Viewer, input: Value) -> Result<Value> {
    if !input["requestId"].as_str().is_some_and(id)
        || input.as_object().is_none_or(|fields| fields.len() != 1)
    {
        return Err(INVALID);
    }
    let mut state = notifications::owner_state(viewer)?;
    notifications::mutate(viewer, &mut state, "inbox-read-all", &input, |state| {
        for item in inbox_items(viewer, state, &notifications::recent(viewer, state)?)? {
            mark_item(state, &item, "read")?;
        }
        Ok(())
    })?;
    list(viewer)
}

#[cfg(test)]
mod tests {
    use super::super::notifications::test_directory;
    use super::*;
    use crate::record_file::{read_record, write_record};

    #[test]
    fn invitation_marks_follow_the_revision_and_replay_returns_current_inbox() {
        let temp = test_directory();
        let viewer = Viewer::new(temp.path(), "account:invitee").unwrap();
        let owner = Viewer::new(temp.path(), "account:owner").unwrap();
        let unseen = Viewer::new(temp.path(), "account:unseen").unwrap();
        let project_path = temp.path().join("research/projects/hidden.json");
        let mut project = json!({
            "owner":owner.owner,"project":{"id":"hidden","title":"A private theorem","visibility":"private","members":[]},
            "collaboration":{
                "invitations":[{
                    "author":owner.author(),"recipient":viewer.author(),"id":"invite","kind":"invitation",
                    "status":"pending","note":"Could you help?","revision":1,"updatedAt":"2020-02-03T00:00:00.000Z",
                }],
                "issues":[{"author":viewer.author(),"id":"hidden-issue","replies":[
                    {"author":owner.author(),"id":"hidden-reply","text":"A private response"}
                ]}],
            },
        });
        write_record(&project_path, &project).unwrap();
        assert_eq!(list(&unseen).unwrap()["items"], json!([]));
        let initial = list(&viewer).unwrap();
        assert_eq!(
            initial["counts"],
            json!({"decision":1,"reply":0,"progress":0})
        );
        assert_eq!(initial["items"].as_array().unwrap().len(), 1);
        assert_eq!(initial["items"][0]["href"], "");
        let mark_id = "invitation:invite";
        let done = json!({"requestId":"done-before-update","action":"done"});
        assert_eq!(mark(&viewer, mark_id, done.clone()).unwrap()["pending"], 0);
        let read = json!({"requestId":"read-before-update"});
        assert_eq!(read_all(&viewer, read.clone()).unwrap()["unread"], 0);
        project["collaboration"]["invitations"][0]["revision"] = 2.into();
        write_record(&project_path, &project).unwrap();
        let changed = list(&viewer).unwrap();
        assert_eq!(changed["pending"], 1);
        assert_eq!(changed["unread"], 1);
        assert_eq!(mark(&viewer, mark_id, done.clone()).unwrap(), changed);
        assert_eq!(read_all(&viewer, read).unwrap(), changed);
        assert!(matches!(
            mark(
                &viewer,
                mark_id,
                json!({
                    "requestId":done["requestId"],"action":"reopen",
                })
            ),
            Err(ReadError::Http(409, _))
        ));
        let marked = read_all(&viewer, json!({"requestId":"read-current"})).unwrap();
        assert_eq!(marked["pending"], 1);
        assert_eq!(marked["unread"], 0);
        let state_path = temp
            .path()
            .join("research/people")
            .join(format!("{}.json", viewer.researcher));
        let mark = read_record(&state_path).unwrap().unwrap()["inbox"][mark_id].clone();
        assert_eq!(mark, json!({"revision":2,"processed":false,"read":true}));
    }
}
