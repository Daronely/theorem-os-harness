//! Local project membership and human claims share the project's revision and request receipts.
use super::view::{Project, Viewer};
use super::write::{add_event, bounded, list_mut, now, random_id, revision};
use super::{ReadError, Value, current_observation, id, json, observation, rows, run};
use theoremos_lean::configuration::canonical_json;

fn invitation_researcher(invitation: &Value) -> &Value {
    if invitation["kind"] == "application" {
        &invitation["author"]["id"]
    } else {
        &invitation["recipient"]["id"]
    }
}

pub(super) fn invitation_member<'a>(project: &'a Value, invitation: &Value) -> Option<&'a Value> {
    rows(&project["project"]["members"])
        .iter()
        .find(|member| &member["researcherId"] == invitation_researcher(invitation))
}

pub(super) fn invitation_view(project: &Value, invitation: &Value) -> Value {
    let mut item = invitation.clone();
    if let Some(member) = invitation_member(project, invitation) {
        item["currentMemberRole"] = member["role"].clone();
        if item["status"] == "pending" {
            item["status"] = "joined".into();
        }
    }
    item
}

pub(super) fn collaboration(
    project: &Project,
    viewer: &Viewer,
    project_id: &str,
) -> Result<Value, ReadError> {
    let state = &project.0["collaboration"];
    let access = project.access(viewer);
    let invitations = rows(&state["invitations"])
        .iter()
        .filter(|invitation| {
            access.manage
                || invitation["author"]["id"] == viewer.researcher
                || invitation["recipient"]["id"] == viewer.researcher
        })
        .map(|invitation| invitation_view(&project.0, invitation))
        .collect::<Vec<_>>();
    let mut handoffs = Vec::new();
    if access.member {
        for handoff in rows(&state["handoffs"]) {
            let Some(binding) = rows(&project.0["bindings"])
                .iter()
                .find(|binding| binding["runId"] == handoff["target"]["runId"])
            else {
                continue;
            };
            if let (Some(owner), Some(run_id)) =
                (binding["runOwner"].as_str(), binding["runId"].as_str())
                && run(viewer.root, owner, run_id)?.is_some()
            {
                handoffs.push(handoff);
            }
        }
    }
    let issues = if access.member {
        rows(&state["issues"])
    } else {
        &[]
    };
    let mut body = json!({
        "projectId":project_id,"revision":project.0["project"]["revision"],
        "invitations":invitations,"handoffs":handoffs,"issues":issues,
    });
    if access.manage {
        body["invitationLinks"] = json!(rows(&state["invitationLinks"]));
    }
    Ok(body)
}

pub(super) fn close_joined_invitations(project: &mut Value) -> Result<(), ReadError> {
    if project.get("collaboration").is_none() {
        project["collaboration"] = json!({"invitations":[],"handoffs":[],"issues":[]});
    }
    let ids = rows(&project["project"]["members"])
        .iter()
        .map(|member| member["researcherId"].clone())
        .collect::<Vec<_>>();
    for invitation in list_mut(&mut project["collaboration"], "invitations")? {
        let member = invitation_researcher(invitation);
        if invitation["status"] == "pending" && ids.contains(member) {
            let revision = invitation["revision"]
                .as_u64()
                .ok_or_else(|| ReadError::Invalid("invalid research invitation revision".into()))?;
            invitation["status"] = "joined".into();
            invitation["revision"] = (revision + 1).into();
            invitation["updatedAt"] = now().into();
        }
    }
    Ok(())
}

pub(super) fn set_member(
    project: &mut Value,
    viewer: &Viewer,
    researcher: &str,
    input: &Value,
) -> Result<(), ReadError> {
    let role = input["role"].as_str();
    let private = project["project"]["visibility"] == "private";
    if role.is_some() && private && input["confirmMembersVisibility"] != true {
        return Err(ReadError::Http(
            409,
            "添加成员前，请确认将题目改为项目成员可见。",
        ));
    }
    // Once a researcher has joined, removing them must not revive a pending invitation.
    close_joined_invitations(project)?;
    let members = list_mut(&mut project["project"], "members")?;
    members.retain(|member| member["researcherId"] != researcher);
    let summary = if let Some(role) = role {
        members.push(json!({"researcherId":researcher,"role":role}));
        if private {
            project["project"]["visibility"] = "members".into();
        }
        close_joined_invitations(project)?;
        "更新研究成员"
    } else {
        "撤销研究成员"
    };
    add_event(
        project,
        viewer,
        ("membership-updated", summary),
        None,
        &json!({}),
    )
}

fn valid_id(value: &Value) -> bool {
    value.as_str().is_some_and(id)
}

fn valid_digest(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(super) fn valid_target(value: &Value) -> bool {
    let Some(fields) = value.as_object() else {
        return false;
    };
    let observed = &value["observationRef"];
    fields.keys().all(|key| {
        matches!(
            key.as_str(),
            "runId" | "statementVersionId" | "observationRef" | "taskRef"
        )
    }) && valid_id(&value["runId"])
        && valid_id(&value["statementVersionId"])
        && observed.as_object().is_some_and(|fields| fields.len() == 2)
        && revision(&observed["sequence"]).is_some_and(|sequence| sequence > 0)
        && valid_digest(&observed["stateDigest"])
        && fields.get("taskRef").is_none_or(|task| {
            task.as_object().is_some_and(|fields| fields.len() == 2)
                && valid_id(&task["id"])
                && bounded(&task["version"], 128, true)
        })
}

pub(super) fn assign(
    project: &mut Value,
    viewer: &Viewer,
    input: &Value,
) -> Result<String, ReadError> {
    const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
    let target = &input["target"];
    let task = target
        .get("taskRef")
        .ok_or(ReadError::Http(400, "认领必须绑定精确任务版本。"))?;
    let previous = rows(&project["assignments"]).iter().position(|assignment| {
        assignment["author"]["id"] == viewer.researcher
            && assignment["target"]["runId"] == target["runId"]
            && assignment["target"]["taskRef"] == *task
    });
    // The author can release their exact saved claim even after the solver changes its task version.
    let historical_release = input["status"] == "released"
        && previous.is_some_and(|index| {
            canonical_json(&project["assignments"][index]["target"]) == canonical_json(target)
        });

    // All callers have already checked project edit access. Only bound runs may supply task versions.
    let run_id = target["runId"].as_str().unwrap();
    let binding = rows(&project["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(BINDING_MISSING)?;
    let owner = binding["runOwner"].as_str().ok_or(BINDING_MISSING)?;
    let stored = run(viewer.root, owner, run_id)?.ok_or(BINDING_MISSING)?;
    if binding["statementVersionId"] != target["statementVersionId"] {
        return Err(ReadError::Http(409, "陈述版本与运行不一致。"));
    }
    if !historical_release {
        let observed = &target["observationRef"];
        let sequence = revision(&observed["sequence"]).unwrap();
        let frame = observation(viewer.root, owner, run_id, sequence)?;
        if !frame.is_some_and(|frame| frame["snapshot"]["stateDigest"] == observed["stateDigest"]) {
            return Err(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"));
        }
        let current = current_observation(viewer.root, owner, run_id, &stored)?;
        if !rows(&current["inspection"]["tasks"])
            .iter()
            .any(|row| row["id"] == task["id"] && row["version"] == task["version"])
        {
            return Err(ReadError::Http(409, "任务版本已改变，请重新核对。"));
        }
    }
    if let Some(feedback_id) = input.get("feedbackId")
        && !rows(&project["feedback"]).iter().any(|feedback| {
            feedback["id"] == *feedback_id
                && feedback["author"]["id"] == viewer.researcher
                && feedback["target"]["runId"] == run_id
                && feedback["target"]["taskRef"] == *task
        })
    {
        return Err(ReadError::Http(400, "提交物与认领任务不一致。"));
    }

    if project.get("assignments").is_none() {
        project["assignments"] = json!([]);
    }
    let assignments = list_mut(project, "assignments")?;
    let at = now();
    let (claim_id, created) = match previous {
        Some(index) => {
            let record = &assignments[index];
            let claim_id = record["id"]
                .as_str()
                .ok_or_else(|| ReadError::Invalid("invalid research assignment ID".into()))?;
            (claim_id.to_owned(), record["createdAt"].clone())
        }
        None => (random_id()?, json!(at)),
    };
    let mut record = json!({
        "id":claim_id,"author":viewer.author(),"target":target,"status":input["status"],
        "createdAt":created,"updatedAt":at,
    });
    if let Some(feedback_id) = input.get("feedbackId") {
        record["feedbackId"] = feedback_id.clone();
    }
    match previous {
        Some(index) => assignments[index] = record,
        None => assignments.push(record),
    }
    add_event(
        project,
        viewer,
        ("assignment-updated", "更新人类参与者的任务认领"),
        None,
        &json!({"runId":run_id}),
    )?;
    Ok(claim_id)
}
