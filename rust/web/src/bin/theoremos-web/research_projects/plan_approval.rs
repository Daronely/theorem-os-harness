//! Project authorization and durable feedback around the native plan approval command.
use super::{
    INVALID, ReadError, Value,
    annotations::{bump, save_project},
    digest, feedback_observation, id, json,
    notifications::{receipt, receipt_key},
    observation, project_file, rows,
    run_evidence::alias_command,
    view::{Project, Viewer},
    write::{add_event, bounded, list_mut, now, revision},
};
use crate::{
    App,
    community_account::writable,
    record_file::write_record,
    run_list,
    run_write::{self, PlanApproval},
};
use std::sync::Arc;

const MISSING_RUN: ReadError = ReadError::Http(404, "运行关联不存在。");
const MISSING_FEEDBACK: ReadError = ReadError::Http(404, "反馈不存在。");
const NO_OBSERVATION: ReadError = ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。");
const RETIRED: ReadError = ReadError::Http(
    409,
    "旧协作任务请使用对应的历史版本继续。新建多人研究使用 Codex 原生团队。",
);

fn resolve<'a>(
    project: &'a Project,
    viewer: &Viewer,
    run_id: &str,
) -> Result<(&'a Value, &'a str, Value), ReadError> {
    let access = project.access(viewer);
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|item| item["runId"] == run_id)
        .ok_or(MISSING_RUN)?;
    let owner = binding["runOwner"].as_str().ok_or(MISSING_RUN)?;
    let own = owner == viewer.owner;
    if !own && !access.member && binding["exposure"] != "public" {
        return Err(MISSING_RUN);
    }
    let run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(MISSING_RUN)?;
    if !(own || access.member && access.edit && binding["grants"]["approve"] == true) {
        return Err(ReadError::Http(403, "没有这项运行操作权限。"));
    }
    if run["nativeTeamCapacity"].as_u64().unwrap_or_default() == 0 {
        return Err(RETIRED);
    }
    Ok((binding, owner, run))
}

fn feedback_input(input: &Value) -> Result<(), ReadError> {
    let fields = input.as_object().ok_or(INVALID)?;
    let target = &input["target"];
    let reference = &target["observationRef"];
    let valid_id = |value: &Value| value.as_str().is_some_and(id);
    let task = |value: &Value| {
        value.as_object().is_some_and(|fields| fields.len() == 2)
            && valid_id(&value["id"])
            && bounded(&value["version"], 128, true)
    };
    if input["kind"] != "plan-approval"
        || !valid_id(&input["requestId"])
        || !bounded(&input["text"], 4000, true)
        || !bounded(&input["planVersion"], 128, true)
        || target
            .as_object()
            .is_none_or(|fields| fields.len() != 3 + usize::from(fields.contains_key("taskRef")))
        || !valid_id(&target["runId"])
        || !valid_id(&target["statementVersionId"])
        || target.get("taskRef").is_some_and(|value| !task(value))
        || reference.as_object().is_none_or(|fields| fields.len() != 2)
        || revision(&reference["sequence"]).unwrap_or_default() == 0
        || !reference["stateDigest"].as_str().is_some_and(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
    {
        return Err(INVALID);
    }
    for (key, value) in fields {
        let valid = match key.as_str() {
            "kind" | "requestId" | "text" | "target" | "planVersion" => true,
            "visibility" => matches!(value.as_str(), Some("members" | "public")),
            "expectedRevision" => revision(value).is_some(),
            "sourceFeedbackId" => valid_id(value),
            "issueSource" => {
                value.as_object().is_some_and(|fields| {
                    fields.keys().all(|key| {
                        matches!(
                            key.as_str(),
                            "issueId"
                                | "issueRevision"
                                | "resolutionAt"
                                | "proposalId"
                                | "reviewedTaskRef"
                        )
                    })
                }) && valid_id(&value["issueId"])
                    && revision(&value["issueRevision"]).is_some()
                    && bounded(&value["resolutionAt"], 64, true)
                    && value.get("proposalId").is_none_or(valid_id)
                    && value.get("reviewedTaskRef").is_none_or(task)
            }
            _ => false,
        };
        if !valid {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn validate_target(
    viewer: &Viewer,
    binding: &Value,
    owner: &str,
    run: &Value,
    target: &Value,
    check_observation: bool,
) -> Result<(), ReadError> {
    if binding["statementVersionId"] != target["statementVersionId"] {
        return Err(ReadError::Http(409, "陈述版本与运行不一致。"));
    }
    if !check_observation {
        return Ok(());
    }
    let sequence = revision(&target["observationRef"]["sequence"]).ok_or(NO_OBSERVATION)?;
    let stored = observation(viewer.root, owner, run["id"].as_str().unwrap(), sequence)?
        .ok_or(NO_OBSERVATION)?;
    if stored["snapshot"]["stateDigest"] != target["observationRef"]["stateDigest"] {
        return Err(NO_OBSERVATION);
    }
    if let Some(task) = target.get("taskRef")
        && !rows(&run["observation"]["inspection"]["tasks"])
            .iter()
            .any(|item| item["id"] == task["id"] && item["version"] == task["version"])
    {
        return Err(ReadError::Http(409, "任务版本已改变，请重新核对。"));
    }
    if run["status"] != "running" {
        return Err(ReadError::Http(409, "只能干预运行中的研究。"));
    }
    Ok(())
}

fn visible_feedback<'a>(detail: &'a Value, feedback_id: &Value) -> Result<&'a Value, ReadError> {
    rows(&detail["feedback"])
        .iter()
        .find(|saved| saved["id"] == *feedback_id)
        .ok_or(MISSING_FEEDBACK)
}

fn enqueue_feedback(
    viewer: &Viewer,
    project_id: &str,
    run_path: Option<&str>,
    mut input: Value,
) -> Result<(String, String, PlanApproval), ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let detail = project.detail(viewer)?;
    if let Some(run_id) = run_path {
        let (binding, _, run) = resolve(&project, viewer, run_id)?;
        let approval =
            PlanApproval::parse(input).ok_or(ReadError::Http(400, "研究请求格式无效。"))?;
        let previous = rows(&detail["feedback"]).iter().find(|saved| {
            saved["requestId"] == approval.id && saved["author"]["id"] == viewer.researcher
        });
        let target = if let Some(target) = previous.and_then(|saved| saved.get("target")) {
            if target["runId"]
                .as_str()
                .is_some_and(|saved| saved != run_id)
            {
                return Err(ReadError::Http(409, "同一命令标识不能用于另一运行。"));
            }
            target.clone()
        } else {
            let observed = &run["observation"];
            if observed.is_null() {
                return Err(ReadError::Http(409, "运行尚无可操作观测。"));
            }
            json!({"runId":run_id,"statementVersionId":binding["statementVersionId"],
                "observationRef":{"sequence":observed["sequence"],"stateDigest":observed["snapshot"]["stateDigest"]}})
        };
        input = json!({"requestId":approval.id,"kind":"plan-approval","text":"批准当前研究计划","target":target,"planVersion":approval.plan_version});
    } else if let Some(run_id) = input["target"]["runId"].as_str() {
        resolve(&project, viewer, run_id)?;
    }
    feedback_input(&input)?;
    let run_id = input["target"]["runId"].as_str().unwrap();
    let (binding, owner, run) = resolve(&project, viewer, run_id)?;
    let owner = owner.to_owned();
    let key = receipt_key(viewer, &input);
    let feedback_id = format!("feedback-{}", &key[..32]);
    let approval = PlanApproval {
        id: feedback_id.clone(),
        plan_version: input["planVersion"].as_str().unwrap().to_owned(),
    };
    if let Some(previous) = receipt(viewer, &project.0, "feedback", &input)? {
        visible_feedback(&detail, &previous["resultId"])?;
    } else {
        if let Some(source) = input.get("sourceFeedbackId") {
            let source = visible_feedback(&detail, source)
                .map_err(|_| ReadError::Http(404, "原始讨论不存在。"))?;
            if source["visibility"] == "members" && input["visibility"] == "public" {
                return Err(ReadError::Http(403, "不能将成员讨论作为公开反馈发布。"));
            }
        }
        if input.get("issueSource").is_some() {
            return Err(
                if !project.access(viewer).member || input["visibility"] == "public" {
                    ReadError::Http(403, "议题与执行记录仅向项目成员开放。")
                } else {
                    ReadError::Http(400, "议题决议可转为运行指导或计划调整。")
                },
            );
        }
        validate_target(viewer, binding, &owner, &run, &input["target"], true)?;
        if input["visibility"] == "public"
            && (detail["visibility"] != "public" || binding["exposure"] != "public")
        {
            return Err(ReadError::Http(403, "此运行尚未允许公开反馈内容。"));
        }
        if input["planVersion"] != run["observation"]["inspection"]["planVersion"] {
            return Err(ReadError::Http(409, "计划版本已改变，请重新核对。"));
        }
        let at = now();
        let mut feedback = json!({
            "id":feedback_id,"requestId":input["requestId"],"projectId":project_id,"author":viewer.author(),
            "kind":"plan-approval","text":input["text"],"visibility":input["visibility"].as_str().unwrap_or("members"),
            "target":input["target"],"payload":{"planVersion":input["planVersion"]},
            "delivery":{"status":"not-sent","commandId":feedback_id},"decision":{"status":"pending","evidenceRefs":[]},
            "execution":{"status":"not-started","taskRefs":[],"resultRefs":[]},"revision":1,"createdAt":at,"updatedAt":at,
        });
        if let Some(source) = input.get("sourceFeedbackId") {
            feedback["sourceFeedbackId"] = source.clone();
        }
        list_mut(&mut project.0, "feedback")?.push(feedback);
        add_event(
            &mut project.0,
            viewer,
            ("feedback-created", "提交研究反馈"),
            Some(("plan-approval", "提出研究建议或候选成果")),
            &json!({"feedbackId":feedback_id}),
        )?;
        save_project(
            viewer,
            project_id,
            &mut project.0,
            "feedback",
            &input,
            &feedback_id,
        )?;
    }
    Ok((run_id.to_owned(), owner, approval))
}

fn authorize_command(
    viewer: &Viewer,
    project_id: &str,
    run_id: &str,
    run_owner: &str,
    command_id: &str,
) -> Result<(), ReadError> {
    if !writable(viewer.root)? {
        return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
    }
    let project = Project::read(viewer, project_id)?;
    let detail = project.detail(viewer)?;
    let feedback = visible_feedback(&detail, &json!(command_id))?;
    let (binding, owner, run) = resolve(&project, viewer, run_id)?;
    if run_owner != owner {
        return Err(MISSING_RUN);
    }
    if run["planApproval"] != true {
        return Err(ReadError::Http(409, "此研究安排不支持计划审批。"));
    }
    let directory = viewer
        .root
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(run_id);
    validate_target(
        viewer,
        binding,
        owner,
        &run,
        &feedback["target"],
        !run_write::command_path(&directory, command_id).is_file(),
    )
}

fn project_receipt(
    viewer: &Viewer,
    project_id: &str,
    run_id: &str,
    owner: &str,
    command_id: &str,
    receipt: &mut Value,
    from_run: bool,
) -> Result<(u16, Value), ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let (_, bound_owner, run) = resolve(&project, viewer, run_id)?;
    if owner != bound_owner {
        return Err(MISSING_RUN);
    }
    let index = rows(&project.0["feedback"])
        .iter()
        .position(|feedback| feedback["id"] == command_id)
        .ok_or(MISSING_FEEDBACK)?;
    let feedback = &mut project.0["feedback"][index];
    let before = feedback.clone();
    let delivery = &feedback["delivery"]["status"];
    let status = receipt["status"].as_str().unwrap_or_default();
    let keep = matches!(delivery.as_str(), Some("delivered" | "failed"))
        || (status == "unknown" && !matches!(delivery.as_str(), Some("unknown" | "not-sent")));
    if !keep {
        let status = match status {
            "queued" | "delivered" | "deferred" | "failed" | "unknown" => status,
            "rejected" => "failed",
            _ => "delivered",
        };
        feedback["delivery"] = json!({"status":status,"commandId":command_id});
        if let Some(reason) = receipt.get("reason") {
            feedback["delivery"]["reason"] = reason.clone();
        }
    }
    feedback_observation::execution(
        feedback,
        receipt.get("observation").unwrap_or(&run["observation"]),
        &run["initialPlanApproval"]["receipt"],
    );
    let changed = *feedback != before;
    if changed {
        bump(feedback, &now())?;
    }
    let feedback = feedback.clone();
    if changed {
        add_event(
            &mut project.0,
            viewer,
            ("feedback-updated", "更新反馈投递与执行回执"),
            None,
            &json!({"feedbackId":command_id}),
        )?;
        bump(&mut project.0["project"], &now())?;
        write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    }
    if !from_run {
        return Ok((201, json!({"item":feedback})));
    }
    let detail = project.detail(viewer)?;
    let aliases = rows(&detail["feedback"])
        .iter()
        .filter(|item| item["author"]["id"] == viewer.researcher)
        .filter_map(|item| Some((item["id"].as_str()?, item["requestId"].as_str()?)))
        .collect();
    alias_command(receipt, &aliases);
    Ok((200, json!({"receipt":receipt,"feedback":feedback})))
}

pub(super) async fn handle(
    app: Arc<App>,
    cookies: String,
    session: String,
    owner: String,
    project: String,
    run: Option<String>,
    input: Value,
) -> Result<(u16, Value), ReadError> {
    let from_run = run.is_some();
    let state = app.clone();
    let actor = owner.clone();
    let project_id = project.clone();
    let gate_cookies = cookies.clone();
    let gate_session = session.clone();
    let (run_id, run_owner, approval) = tokio::task::spawn_blocking(move || {
        let mut sessions = state.sessions.lock().unwrap();
        if !sessions.admission_current(
            &state.data,
            &gate_cookies,
            &gate_session,
            chrono::Utc::now().timestamp_millis(),
        )? {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        if !writable(&state.data)? {
            return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
        }
        enqueue_feedback(
            &Viewer::new(&state.data, &actor)?,
            &project_id,
            run.as_deref(),
            input,
        )
    })
    .await
    .map_err(std::io::Error::other)??;

    let id = approval.id.clone();
    let authorize = {
        let (owner, project, run_id, run_owner, id) = (
            owner.clone(),
            project.clone(),
            run_id.clone(),
            run_owner.clone(),
            id.clone(),
        );
        move |state: &App| {
            authorize_command(
                &Viewer::new(&state.data, &owner)?,
                &project,
                &run_id,
                &run_owner,
                &id,
            )
        }
    };
    // Keep the native command and the project receipt together if the response is disconnected.
    tokio::spawn(async move {
        let (status, mut reply) = run_write::submit_approval(
            app.clone(),
            cookies,
            session,
            digest(&run_owner),
            run_id.clone(),
            approval,
            authorize,
        )
        .await?;
        if status != 200 {
            return Ok((status, reply));
        }
        tokio::task::spawn_blocking(move || {
            let _sessions = app.sessions.lock().unwrap();
            project_receipt(
                &Viewer::new(&app.data, &owner)?,
                &project,
                &run_id,
                &run_owner,
                &id,
                &mut reply["receipt"],
                from_run,
            )
        })
        .await
        .map_err(std::io::Error::other)?
    })
    .await
    .map_err(std::io::Error::other)?
}
