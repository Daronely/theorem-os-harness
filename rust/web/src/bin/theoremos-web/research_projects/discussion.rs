//! Save project discussions and their references to frozen research steps.
use super::{
    INVALID, ReadError, Value,
    annotations::bump,
    digest, id, json, observation,
    participants::valid_target,
    project_file, rows, run,
    view::{Project, Viewer},
    write::{add_contribution, add_event, bounded, list_mut, now, revision},
};
use crate::record_file::write_record;
use theoremos_lean::configuration::canonical_json;

fn valid_context(value: &Value) -> bool {
    let Some(mut target) = value.as_object().cloned() else {
        return false;
    };
    target
        .shift_remove("commit")
        .is_none_or(|value| bounded(&value, 128, true))
        && target
            .shift_remove("taskTitle")
            .is_none_or(|value| bounded(&value, 1000, true))
        && target.contains_key("taskRef")
        && valid_target(&Value::Object(target))
}

fn valid_issue(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| {
        value["issueId"].as_str().is_some_and(id)
            && revision(&value["issueRevision"]).is_some()
            && bounded(&value["resolutionAt"], 64, true)
            && fields.iter().all(|(key, value)| match key.as_str() {
                "issueId" | "issueRevision" | "resolutionAt" => true,
                "proposalId" => value.as_str().is_some_and(id),
                "reviewedTaskRef" => value.as_object().is_some_and(|task| {
                    task.len() == 2
                        && value["id"].as_str().is_some_and(id)
                        && bounded(&value["version"], 128, true)
                }),
                _ => false,
            })
    })
}

fn validate(input: &Value) -> Result<&str, ReadError> {
    let request = input["requestId"]
        .as_str()
        .filter(|value| id(value))
        .ok_or(INVALID)?;
    let fields = input.as_object().ok_or(INVALID)?;
    if !bounded(&input["text"], 4000, true)
        || input["kind"] != "discussion"
        || fields.iter().any(|(key, value)| match key.as_str() {
            "requestId" | "kind" | "text" => false,
            "expectedRevision" => revision(value).is_none(),
            "visibility" => !matches!(value.as_str(), Some("public" | "members")),
            "statementVersionId" | "sourceFeedbackId" => !value.as_str().is_some_and(id),
            "context" => !valid_context(value),
            "issueSource" => !valid_issue(value),
            _ => true,
        })
    {
        return Err(INVALID);
    }
    Ok(request)
}

pub(super) fn context(
    viewer: &Viewer,
    project: &Project,
    context: &Value,
) -> Result<(Value, bool), ReadError> {
    const MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
    let run_id = context["runId"].as_str().ok_or(INVALID)?;
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(MISSING)?;
    let owner = binding["runOwner"].as_str().ok_or(MISSING)?;
    let members_only = binding["exposure"] != "public";
    if owner != viewer.owner && members_only && !project.access(viewer).member {
        return Err(MISSING);
    }
    let stored = run(viewer.root, owner, run_id)?.ok_or(MISSING)?;
    if binding["statementVersionId"] != context["statementVersionId"] {
        return Err(ReadError::Http(409, "陈述版本与运行不一致。"));
    }
    let sequence = revision(&context["observationRef"]["sequence"]).ok_or(INVALID)?;
    let frame = observation(viewer.root, owner, run_id, sequence)?
        .or_else(|| {
            let embedded = &stored["run"]["observation"];
            (embedded["sequence"].as_u64() == Some(sequence)).then(|| embedded.clone())
        })
        .filter(|frame| {
            frame["snapshot"]["stateDigest"] == context["observationRef"]["stateDigest"]
        })
        .ok_or(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"))?;
    let task_ref = &context["taskRef"];
    let task = rows(&frame["inspection"]["tasks"])
        .iter()
        .find(|task| {
            task["id"] == task_ref["id"]
                && task["version"] == task_ref["version"]
                && context
                    .get("commit")
                    .is_none_or(|commit| task["proof"]["commit"] == *commit)
        })
        .ok_or(ReadError::Http(
            409,
            "讨论引用的任务或源码版本与保存时点不一致。",
        ))?;
    let title = ["objective", "theorem", "id"]
        .into_iter()
        .filter_map(|key| task[key].as_str())
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    let title = String::from_utf16_lossy(&title.encode_utf16().take(1000).collect::<Vec<_>>());
    let mut context = context.clone();
    context["taskTitle"] = title.into();
    Ok((context, members_only))
}

pub(super) fn submit(viewer: &Viewer, project_id: &str, input: Value) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let request_id = validate(&input)?;
    let key = digest(&format!("{}:{request_id}", viewer.researcher));
    let request_digest = digest(&canonical_json(&json!({"kind":"feedback","input":input})));
    let access = project.access(viewer);
    if let Some(receipt) = project.0["requests"].get(&key) {
        if receipt["digest"] != request_digest {
            return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
        }
        let detail = project.detail(viewer)?;
        return rows(&detail["feedback"])
            .iter()
            .find(|item| item["id"] == receipt["resultId"])
            .cloned()
            .ok_or(ReadError::Http(404, "反馈不存在。"));
    }

    let mut members_only = false;
    if let Some(source) = input.get("sourceFeedbackId") {
        let detail = project.detail(viewer)?;
        let feedback = rows(&detail["feedback"])
            .iter()
            .find(|item| item["id"] == *source)
            .ok_or(ReadError::Http(404, "原始讨论不存在。"))?;
        members_only = feedback["visibility"] == "members";
        if members_only && input["visibility"] == "public" {
            return Err(ReadError::Http(403, "不能将成员讨论作为公开反馈发布。"));
        }
    }
    if input.get("issueSource").is_some() {
        return Err(if !access.member || input["visibility"] == "public" {
            ReadError::Http(403, "议题与执行记录仅向项目成员开放。")
        } else {
            ReadError::Http(400, "议题决议可转为运行指导或计划调整。")
        });
    }
    let statement = input.get("statementVersionId");
    if let Some(statement) = statement
        && !rows(&project.0["versions"])
            .iter()
            .any(|version| version["id"] == *statement)
    {
        return Err(ReadError::Http(404, "陈述版本不存在。"));
    }
    let bound = if let Some(requested) = input.get("context") {
        let (context, private) = context(viewer, &project, requested)?;
        if statement.is_some_and(|statement| *statement != context["statementVersionId"]) {
            return Err(ReadError::Http(409, "讨论与引用步骤的陈述版本不一致。"));
        }
        if private && input["visibility"] == "public" {
            return Err(ReadError::Http(
                403,
                "这份运行记录仅向成员开放，不能公开对应步骤讨论。",
            ));
        }
        members_only |= private;
        Some(context)
    } else {
        None
    };
    let at = now();
    let feedback_id = format!("feedback-{}", &key[..32]);
    let visibility = input["visibility"].as_str().unwrap_or_else(|| {
        if !members_only && project.0["project"]["visibility"] == "public" {
            "public"
        } else {
            "members"
        }
    });
    let mut feedback = json!({
        "id":feedback_id,"requestId":request_id,"projectId":project_id,"author":viewer.author(),
        "kind":"discussion","text":input["text"],"visibility":visibility,
        "delivery":{"status":"not-sent"},
        "decision":{"status":"pending","evidenceRefs":[]},
        "execution":{"status":"not-started","taskRefs":[],"resultRefs":[]},
        "revision":1,"createdAt":at,"updatedAt":at,
    });
    if !access.member {
        feedback["authorReadable"] = true.into();
    }
    if let Some(source) = input.get("sourceFeedbackId") {
        feedback["sourceFeedbackId"] = source.clone();
    }
    let mut event = json!({"feedbackId":feedback_id});
    if let Some(statement) = bound
        .as_ref()
        .map(|context| &context["statementVersionId"])
        .or(statement)
    {
        feedback["statementVersionId"] = statement.clone();
        event["statementVersionId"] = statement.clone();
    }
    if let Some(bound) = bound {
        event["runId"] = bound["runId"].clone();
        feedback["discussionContext"] = bound;
    }
    list_mut(&mut project.0, "feedback")?.push(feedback.clone());
    add_event(
        &mut project.0,
        viewer,
        ("feedback-created", "提出讨论建议"),
        None,
        &event,
    )?;
    add_contribution(
        &mut project.0,
        viewer,
        "discussion",
        "提出研究建议或候选成果",
        &json!({"feedbackId":feedback_id}),
    )?;
    project.0["requests"][key] = json!({"digest":request_digest,"resultId":feedback_id});
    bump(&mut project.0["project"], &now())?;
    write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    Ok(feedback)
}
