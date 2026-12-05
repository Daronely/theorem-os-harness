//! Continue or close saved human work after a project task has changed.
use super::{
    INVALID, ReadError, Value,
    annotations::bump,
    candidate_submit, digest, id, json,
    participants::valid_target,
    project_file, rows,
    view::{Project, Viewer},
    work_impact,
    write::{add_event, bounded, list_mut, now, random_id, revision},
};
use crate::record_file::write_record;
use theoremos_lean::configuration::canonical_json;

const FORBIDDEN: ReadError = ReadError::Http(403, "没有修改权限。");
const MISSING: ReadError = ReadError::Http(404, "原人工工作不存在。");
const STALE: ReadError = ReadError::Http(409, "资料已经更新，请重新核对当前版本。");

fn validate(input: &Value) -> Result<(), ReadError> {
    let fields = input.as_object().ok_or(INVALID)?;
    let valid_id = |value: &Value| value.as_str().is_some_and(id);
    if !valid_id(&input["requestId"])
        || !valid_id(&input["recordId"])
        || !bounded(&input["text"], 4000, true)
        || !matches!(
            input["kind"].as_str(),
            Some("claim" | "candidate" | "review" | "handoff")
        )
        || !matches!(input["action"].as_str(), Some("continue" | "end"))
        || fields.iter().any(|(key, value)| match key.as_str() {
            "kind" | "action" | "requestId" | "recordId" | "text" => false,
            "expectedRevision" => revision(value).is_none(),
            "target" => !valid_target(value),
            "source" => {
                !bounded(value, 128 * 1024, true) || value.as_str().unwrap().len() > 128 * 1024
            }
            "responses" => !value.as_array().is_some_and(|responses| {
                responses.len() <= 100
                    && responses.iter().all(|response| {
                        response.as_object().is_some_and(|fields| fields.len() == 2)
                            && valid_id(&response["commentId"])
                            && bounded(&response["text"], 4000, true)
                    })
            }),
            _ => true,
        })
    {
        return Err(INVALID);
    }
    Ok(())
}

fn records<'a>(project: &'a Value, kind: &str) -> &'a Value {
    match kind {
        "claim" => &project["assignments"],
        "handoff" => &project["collaboration"]["handoffs"],
        _ => &project["feedback"],
    }
}

fn match_task(row: &Value, target: &Value) -> bool {
    row["target"]["runId"] == target["runId"] && row["target"]["taskRef"] == target["taskRef"]
}

fn advance(
    project: &mut Project,
    index: usize,
    viewer: &Viewer,
    input: &Value,
) -> Result<(), ReadError> {
    let kind = input["kind"].as_str().unwrap();
    let continues = input["action"] == "continue";
    let at = now();
    let mut continuation = json!({
        "action":input["action"],"actor":viewer.author(),"text":input["text"],"createdAt":at,
    });
    if let Some(target) = input.get("target") {
        continuation["target"] = target.clone();
    }
    match kind {
        "claim" => {
            let claims = list_mut(&mut project.0, "assignments")?;
            claims[index]["status"] = "released".into();
            claims[index]["updatedAt"] = at.clone().into();
            if continues {
                let author = claims[index]["author"].clone();
                let existing = claims.iter().find(|claim| {
                    claim["author"]["id"] == author["id"]
                        && claim["status"] == "claimed"
                        && match_task(claim, &input["target"])
                });
                let next = if let Some(claim) = existing {
                    claim["id"].clone()
                } else {
                    let id = random_id()?;
                    claims.push(json!({
                        "id":id,"author":author,"target":input["target"],"status":"claimed",
                        "createdAt":at,"updatedAt":at,
                    }));
                    id.into()
                };
                continuation["recordId"] = next;
            }
            claims[index]["continuation"] = continuation;
        }
        "handoff" => {
            let profile = &project.0["project"];
            let recipient = &project.0["collaboration"]["handoffs"][index]["recipient"]["id"];
            if continues
                && profile["owner"]["id"] != *recipient
                && !rows(&profile["members"]).iter().any(|member| {
                    member["researcherId"] == *recipient && member["role"] == "collaborator"
                })
            {
                return Err(FORBIDDEN);
            }
            let handoffs = list_mut(&mut project.0["collaboration"], "handoffs")?;
            handoffs[index]["status"] = "cancelled".into();
            bump(&mut handoffs[index], &at)?;
            if continues {
                if handoffs.iter().any(|handoff| {
                    handoff["status"] == "pending" && match_task(handoff, &input["target"])
                }) {
                    return Err(STALE);
                }
                let mut next = handoffs[index].clone();
                let id = random_id()?;
                next["id"] = id.clone().into();
                next["target"] = input["target"].clone();
                next["note"] = input["text"].clone();
                next["feedbackIds"] = json!([]);
                next["status"] = "pending".into();
                next["revision"] = 0.into();
                next["createdAt"] = at.clone().into();
                next.as_object_mut().unwrap().shift_remove("continuation");
                handoffs.push(next);
                continuation["recordId"] = id.into();
            }
            handoffs[index]["continuation"] = continuation;
        }
        _ => {
            let feedback = &mut project.0["feedback"][index];
            if kind == "candidate"
                && feedback["candidateDelivery"].is_object()
                && feedback["candidateDelivery"]["status"] != "dispatched"
            {
                feedback["candidateDelivery"]["status"] = "withdrawn".into();
            }
            if kind == "review" && continues {
                if !matches!(
                    feedback["decision"]["status"].as_str(),
                    Some("pending" | "not-recorded")
                ) {
                    let decision = feedback["decision"].clone();
                    if feedback.get("decisionHistory").is_none() {
                        feedback["decisionHistory"] = json!([]);
                    }
                    list_mut(feedback, "decisionHistory")?.push(decision);
                }
                let mut actor = viewer.author();
                actor["kind"] = "human".into();
                feedback["decision"] = json!({
                    "status":"needs-info","actor":actor,"reason":input["text"],"evidenceRefs":[],
                    "decidedAt":at,"sourceTaskRef":feedback["target"]["taskRef"],
                });
                if feedback["candidateDelivery"]["status"] == "approved" {
                    feedback["candidateDelivery"] = json!({
                        "policy":feedback["candidateDelivery"]["policy"],"status":"awaiting-review",
                    });
                }
            }
            let field = if kind == "review" {
                "reviewContinuation"
            } else {
                "continuation"
            };
            feedback[field] = continuation;
            bump(feedback, &at)?;
        }
    }
    Ok(())
}

pub(super) fn apply(viewer: &Viewer, project_id: &str, input: Value) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    if !project.access(viewer).edit {
        return Err(FORBIDDEN);
    }
    validate(&input)?;
    let kind = input["kind"].as_str().unwrap();
    let id = input["recordId"].as_str().unwrap();
    let request = input["requestId"].as_str().unwrap();
    let key = digest(&format!("{}:{request}", viewer.researcher));
    let operation = format!("continue-work:{kind}:{id}");
    let request_digest = digest(&canonical_json(&json!({"kind":operation,"input":input})));
    let receipt = project.0["requests"].get(&key);
    if receipt.is_some_and(|receipt| receipt["digest"] != request_digest) {
        return Err(ReadError::Http(409, "请求 ID 已用于另一份内容。"));
    }
    let (index, record) = rows(records(&project.0, kind))
        .iter()
        .enumerate()
        .find(|(_, record)| record["id"] == id)
        .ok_or(MISSING)?;
    let run_id = record["target"]["runId"]
        .as_str()
        .ok_or(MISSING)?
        .to_owned();
    let impact = work_impact::impact(viewer, &project, &run_id, "", true)?;
    if let Some(receipt) = receipt {
        let mut response = json!({"impact":impact});
        if let Some(id) = receipt.get("resultId") {
            let detail = project.detail(viewer)?;
            let feedback = rows(&detail["feedback"])
                .iter()
                .find(|feedback| feedback["id"] == *id)
                .ok_or(ReadError::Http(404, "反馈不存在。"))?;
            response["feedback"] = feedback.clone();
        }
        return Ok(response);
    }
    let continues = input["action"] == "continue";
    let item = rows(&impact["items"])
        .iter()
        .find(|item| item["id"] == format!("{kind}:{id}"))
        .filter(|item| item[if continues { "canContinue" } else { "canEnd" }] == true)
        .ok_or(ReadError::Http(403, "这项工作当前不能由你接续或结束。"))?;
    let expected =
        revision(&input["expectedRevision"]).ok_or(ReadError::Http(400, "请提供预期版本。"))?;
    if revision(&item["revision"]) != Some(expected) {
        return Err(STALE);
    }
    if continues {
        if canonical_json(&input["target"]) != canonical_json(&item["currentTarget"]) {
            return Err(ReadError::Http(409, "当前任务又有变化，请重新核对后接续。"));
        }
        let binding = rows(&project.0["bindings"])
            .iter()
            .find(|binding| binding["runId"] == run_id)
            .ok_or(MISSING)?;
        let owner = binding["runOwner"].as_str().ok_or(MISSING)?;
        let observed = &input["target"]["observationRef"];
        let sequence = revision(&observed["sequence"]).ok_or(INVALID)?;
        if !super::observation(viewer.root, owner, &run_id, sequence)?
            .is_some_and(|frame| frame["snapshot"]["stateDigest"] == observed["stateDigest"])
        {
            return Err(ReadError::Http(409, "原观测已不存在或不匹配，请重新核对。"));
        }
    }
    if continues && kind == "candidate" {
        let source = &item["currentSource"];
        if !source.is_object() || !input["source"].is_string() {
            return Err(ReadError::Http(400, "请核对当前基准并填写接续的候选源码。"));
        }
        let candidate = json!({
            "requestId":format!("continuation-{}", &digest(request)[..40]),
            "kind":"proof-submission","text":input["text"],"visibility":record["visibility"],
            "target":input["target"],"source":input["source"],
            "base":{"commit":source["commit"],"sourceDigest":source["sourceDigest"],
                "environmentDigest":source["environmentDigest"],"file":source["file"]},
            "revisionOf":{"feedbackId":id,"expectedRevision":expected,
                "responses":input.get("responses").cloned().unwrap_or_else(|| json!([]))},
        });
        let feedback = candidate_submit::insert(viewer, &mut project, project_id, &candidate)?;
        project.0["requests"][key] = json!({"digest":request_digest,"resultId":feedback["id"]});
        bump(&mut project.0["project"], &now())?;
        write_record(&project_file(viewer.root, project_id)?, &project.0)?;
        return Ok(
            json!({"impact":work_impact::impact(viewer,&project,&run_id,"",true)?,"feedback":feedback}),
        );
    }
    advance(&mut project, index, viewer, &input)?;
    let summary = match (continues, kind) {
        (false, _) => "结束旧版本人工工作",
        (true, "review") => "请求作者为当前任务提交新候选",
        _ => "接续当前任务版本的人工工作",
    };
    let mut refs = json!({"runId":run_id});
    if matches!(kind, "candidate" | "review") {
        refs["feedbackId"] = id.into();
    }
    add_event(
        &mut project.0,
        viewer,
        ("work-continued", summary),
        None,
        &refs,
    )?;
    project.0["requests"][key] = json!({"digest":request_digest});
    bump(&mut project.0["project"], &now())?;
    write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    Ok(json!({"impact":work_impact::impact(viewer, &project, &run_id, "", true)?}))
}
