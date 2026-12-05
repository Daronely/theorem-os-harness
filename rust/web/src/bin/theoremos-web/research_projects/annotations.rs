use super::{
    INVALID, ReadError, Value, digest, id, json,
    notifications::{owner_state, receipt, receipt_key, save_mutation},
    project_file, rows,
    view::{Project, Viewer, query_param},
    write::{add_event, bounded, now, random_id, revision},
};
use crate::{record_file, run_list, run_observations};
use theoremos_lean::configuration::canonical_json;
use url::Url;

type Result<T> = std::result::Result<T, ReadError>;
const MISSING_RUN: ReadError = ReadError::Http(404, "运行不存在。");
const MISSING_ANNOTATION: ReadError = ReadError::Http(404, "批注不存在。");
const MISSING_CANDIDATE: ReadError = ReadError::Http(404, "候选证明不存在。");
const MISSING_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const STALE: ReadError = ReadError::Http(409, "批注对应的任务快照不可用，请重新打开所选版本。");
const SOURCE_CONFLICT: ReadError =
    ReadError::Http(409, "源码批注与所选文件、行范围或冻结源码不一致。");
const FIELD_CONFLICT: ReadError = ReadError::Http(409, "数学批注与所选字段或原文片段不一致。");

struct Scope<'a> {
    state: Value,
    run: Value,
    run_owner: String,
    project: Option<&'a str>,
    statement_version: Option<Value>,
    manage: bool,
    review: bool,
}

impl<'a> Scope<'a> {
    fn open(viewer: &Viewer, project_id: Option<&'a str>, run_id: &str) -> Result<Self> {
        if viewer.owner == "public" || viewer.owner.is_empty() {
            return Err(ReadError::Http(401, "请先登录。"));
        }
        if !id(run_id) {
            return Err(INVALID);
        }
        let Some(project_id) = project_id else {
            return Ok(Self {
                state: owner_state(viewer)?,
                run: run_list::read_owned(viewer.root, viewer.owner, run_id)?.ok_or(MISSING_RUN)?,
                run_owner: viewer.owner.to_owned(),
                project: None,
                statement_version: None,
                manage: true,
                review: false,
            });
        };
        let project = Project::read(viewer, project_id)?;
        let access = project.access(viewer);
        if !access.member {
            return Err(ReadError::Http(403, "批注与引用片段仅向项目成员开放。"));
        }
        let binding = rows(&project.0["bindings"])
            .iter()
            .find(|binding| binding["runId"] == run_id)
            .ok_or(MISSING_BINDING)?;
        let run_owner = binding["runOwner"]
            .as_str()
            .ok_or(MISSING_BINDING)?
            .to_owned();
        let run = run_list::read_owned(viewer.root, &run_owner, run_id)?.ok_or(MISSING_BINDING)?;
        let review =
            access.edit && (viewer.owner == run_owner || binding["grants"]["proof"] == true);
        let statement_version = binding.get("statementVersionId").cloned();
        Ok(Self {
            state: project.0,
            run,
            run_owner,
            project: Some(project_id),
            statement_version,
            manage: access.manage,
            review,
        })
    }

    fn feedback(&self, id: &Value) -> Option<&Value> {
        self.project?;
        let id = id.as_str()?;
        rows(&self.state["feedback"])
            .iter()
            .find(|item| item["id"] == id)
    }

    fn can_resolve(&self, viewer: &Viewer, annotation: &Value, feedback: Option<&Value>) -> bool {
        self.manage
            || annotation["author"]["id"] == viewer.researcher
            || feedback.is_some_and(|feedback| {
                feedback["author"]["id"] == viewer.researcher
                    || (self.review && feedback["review"]["reviewer"]["id"] == viewer.researcher)
            })
    }

    fn save(
        &mut self,
        viewer: &Viewer,
        operation: &str,
        input: &Value,
        item: &Value,
        event: (&str, &str),
    ) -> Result<()> {
        let item_id = item["id"].as_str().unwrap();
        let Some(project) = self.project else {
            return save_mutation(viewer, &mut self.state, operation, input, Some(item_id));
        };
        let mut refs = json!({"runId":item["target"]["runId"], "annotationId":item_id});
        if let Some(feedback_id) = item.get("feedbackId") {
            refs["feedbackId"] = feedback_id.clone();
        }
        add_event(&mut self.state, viewer, event, None, &refs)?;
        save_project(viewer, project, &mut self.state, operation, input, item_id)
    }
}

pub(super) fn save_project(
    viewer: &Viewer,
    project_id: &str,
    state: &mut Value,
    operation: &str,
    input: &Value,
    item_id: &str,
) -> Result<()> {
    bump(&mut state["project"], &now())?;
    state["requests"][receipt_key(viewer, input)] = json!({
        "digest":digest(&canonical_json(&json!({"kind":operation,"input":input}))),
        "resultId":item_id,
    });
    record_file::write_record(&project_file(viewer.root, project_id)?, state)
}

pub(super) fn bump(record: &mut Value, at: &str) -> Result<()> {
    let saved = revision(&record["revision"])
        .ok_or_else(|| ReadError::Invalid("invalid research record revision".into()))?;
    record["revision"] = (saved + 1).into();
    record["updatedAt"] = at.into();
    Ok(())
}

fn keys(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|fields| {
        required.iter().all(|key| fields.contains_key(*key))
            && fields
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}

fn hash(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        text.len() == 64
            && text
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn positive(value: &Value) -> bool {
    revision(value).is_some_and(|number| number > 0)
}

fn fields(task: &Value) -> Vec<Value> {
    let premises = rows(&task["premises"])
        .iter()
        .map(|value| value.as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    [
        ("objective", task["objective"].as_str()),
        (
            "statement",
            task["informalStatement"]
                .as_str()
                .or_else(|| task["type"].as_str()),
        ),
        ("premises", Some(premises.as_str())),
        ("derivation", task["informalProof"].as_str()),
        ("finding", task["finding"].as_str()),
        ("feedback", task["feedback"].as_str()),
    ]
    .into_iter()
    .filter_map(|(field, text)| {
        let text = text.filter(|text| !text.is_empty())?;
        Some(json!({"field":field,"text":text,"digest":digest(text)}))
    })
    .collect()
}

struct Selection<'a> {
    task: &'a str,
    version: &'a str,
    commit: Option<&'a str>,
    source_digest: Option<&'a str>,
    observation: Option<&'a Value>,
    feedback: Option<&'a Value>,
}

fn task_at<'a>(frame: &'a Value, selection: &Selection<'_>) -> Option<&'a Value> {
    rows(&frame["inspection"]["tasks"])
        .iter()
        .chain(rows(&frame["history"]))
        .find(|task| task["id"] == selection.task && task["version"] == selection.version)
}

fn context(
    viewer: &Viewer,
    scope: &Scope<'_>,
    run_id: &str,
    selection: Selection<'_>,
) -> Result<Value> {
    let dir = viewer
        .root
        .join("owners")
        .join(digest(&scope.run_owner))
        .join("runs")
        .join(run_id);
    let current = &scope.run["observation"];
    let feedback = match selection.feedback {
        Some(id) => Some(
            scope
                .feedback(id)
                .filter(|feedback| {
                    let target = &feedback["target"];
                    feedback["kind"] == "proof-submission"
                        && target["runId"] == run_id
                        && target["taskRef"]["id"] == selection.task
                        && target["taskRef"]["version"] == selection.version
                })
                .ok_or(MISSING_CANDIDATE)?,
        ),
        None => None,
    };
    let candidate_observation = feedback.map(|feedback| &feedback["target"]["observationRef"]);
    if let (Some(candidate), Some(selected)) = (candidate_observation, selection.observation)
        && canonical_json(candidate) != canonical_json(selected)
    {
        return Err(STALE);
    }
    let at = selection.observation.or(candidate_observation);
    let mut frames = if let Some(at) = at {
        let sequence = revision(&at["sequence"]).ok_or(STALE)?;
        let path = dir.join("observations").join(format!("{sequence}.json"));
        run_observations::hydrate(&dir, record_file::read_record(&path)?.into_iter().collect())?
    } else {
        run_observations::observations(&dir, None)?
    };
    if current.is_object()
        && !frames.iter().any(|frame| {
            frame["sequence"] == current["sequence"]
                && frame["snapshot"]["stateDigest"] == current["snapshot"]["stateDigest"]
        })
    {
        frames.push(current.clone());
    }
    frames.sort_by_key(|frame| std::cmp::Reverse(frame["sequence"].as_u64()));
    let source_matches = |source: &Value| {
        source["taskId"] == selection.task
            && source["taskVersion"] == selection.version
            && selection
                .commit
                .is_none_or(|commit| source["commit"] == commit)
    };
    let (frame, task) = if let Some(at) = at {
        let frame = frames
            .iter()
            .find(|frame| {
                frame["sequence"].as_u64() == revision(&at["sequence"])
                    && frame["snapshot"]["stateDigest"] == at["stateDigest"]
            })
            .ok_or(STALE)?;
        (frame, task_at(frame, &selection).ok_or(STALE)?)
    } else {
        frames
            .iter()
            .find_map(|frame| {
                let task = task_at(frame, &selection)?;
                (selection.commit.is_none() || rows(&frame["sources"]).iter().any(source_matches))
                    .then_some((frame, task))
            })
            .ok_or(STALE)?
    };
    let mut context = json!({
        "target":{"runId":run_id,
            "observationRef":{"sequence":frame["sequence"],"stateDigest":frame["snapshot"]["stateDigest"]},
            "taskRef":{"id":selection.task,"version":selection.version}},
        "fields":fields(task),
    });
    if let Some(version) = &scope.statement_version {
        context["target"]["statementVersionId"] = version.clone();
    }
    if let Some(feedback) = feedback {
        context["feedbackId"] = feedback["id"].clone();
        let payload = &feedback["payload"];
        if let Some(source) = payload["source"].as_str() {
            context["source"] = json!({
                "taskId":selection.task,"taskVersion":selection.version,"commit":payload["base"]["commit"],
                "sourceDigest":digest(source),"environmentDigest":payload["base"]["environmentDigest"],
                "file":payload["base"]["file"],"source":source,"scope":"owned-file",
            });
            return Ok(context);
        }
    }
    if let Some(source) = rows(&frame["sources"]).iter().find(|source| {
        source_matches(source)
            && selection
                .source_digest
                .is_none_or(|hash| source["sourceDigest"] == hash)
    }) {
        context["source"] = source.clone();
    }
    Ok(context)
}

fn annotation_array(state: &mut Value) -> Result<&mut Vec<Value>> {
    if state["annotations"].is_null() {
        state["annotations"] = json!([]);
    }
    state["annotations"]
        .as_array_mut()
        .ok_or_else(|| ReadError::Invalid("invalid annotation records".into()))
}

fn stale_reason(item: &Value, current: &Value, feedback: Option<&Value>) -> Option<&'static str> {
    if feedback.is_some_and(|feedback| !feedback["supersededBy"].is_null()) {
        return Some("candidate-revised");
    }
    let target = &item["target"]["taskRef"];
    let anchor = &item["anchor"];
    let task = rows(&current["inspection"]["tasks"])
        .iter()
        .find(|task| task["id"] == target["id"] && task["version"] == target["version"]);
    let Some(task) = task else {
        return Some("task-changed");
    };
    if anchor["kind"] == "source" {
        if let Some(payload) = feedback.map(|item| &item["payload"])
            && let Some(source) = payload["source"].as_str()
        {
            return (digest(source) != anchor["sourceDigest"]
                || payload["base"]["file"] != anchor["file"])
                .then_some("source-changed");
        }
        return (!rows(&current["sources"]).iter().any(|source| {
            source["taskId"] == target["id"]
                && source["taskVersion"] == target["version"]
                && source["file"] == anchor["file"]
                && source["sourceDigest"] == anchor["sourceDigest"]
        }))
        .then_some("source-changed");
    }
    (!fields(task)
        .iter()
        .any(|field| field["field"] == anchor["field"] && field["digest"] == anchor["fieldDigest"]))
    .then_some("field-changed")
}

pub(super) fn list(viewer: &Viewer, run_id: &str, url: &Url) -> Result<Value> {
    list_in_scope(viewer, None, run_id, url)
}

pub(super) fn list_project(
    viewer: &Viewer,
    project_id: &str,
    run_id: &str,
    url: &Url,
) -> Result<Value> {
    list_in_scope(viewer, Some(project_id), run_id, url)
}

fn list_in_scope(
    viewer: &Viewer,
    project_id: Option<&str>,
    run_id: &str,
    url: &Url,
) -> Result<Value> {
    let scope = Scope::open(viewer, project_id, run_id)?;
    let query = |key| query_param(url, key).filter(|value| !value.is_empty());
    let task = query("task").filter(|task| id(task)).ok_or(INVALID)?;
    let version = query("taskVersion")
        .filter(|value| bounded(&json!(value), 128, true))
        .ok_or(INVALID)?;
    let commit = query("commit");
    if commit
        .as_ref()
        .is_some_and(|value| !bounded(&json!(value), 128, true))
    {
        return Err(INVALID);
    }
    let feedback = query("feedback");
    if feedback.as_ref().is_some_and(|id_value| !id(id_value)) {
        return Err(INVALID);
    }
    let feedback = feedback.map(Value::from);
    let context = context(
        viewer,
        &scope,
        run_id,
        Selection {
            task: &task,
            version: &version,
            commit: commit.as_deref(),
            source_digest: None,
            observation: None,
            feedback: feedback.as_ref(),
        },
    )?;
    let items = rows(&scope.state["annotations"])
        .iter()
        .filter(|item| {
            item["target"]["runId"] == run_id
                && item["target"]["taskRef"]["id"] == task
                && item.get("feedbackId") == feedback.as_ref()
        })
        .map(|item| {
            let mut projected = item.clone();
            let candidate = scope.feedback(&item["feedbackId"]);
            let reason = stale_reason(item, &scope.run["observation"], candidate);
            projected["stale"] = reason.is_some().into();
            if let Some(reason) = reason {
                projected["staleReason"] = reason.into();
            }
            projected["canReply"] = true.into();
            projected["canResolve"] = scope.can_resolve(viewer, item, candidate).into();
            projected
        })
        .collect::<Vec<_>>();
    let can_create = feedback
        .as_ref()
        .and_then(|id| scope.feedback(id))
        .is_none_or(|candidate| {
            candidate["author"]["id"] == viewer.researcher
                || (can_review_candidate(&scope, viewer, candidate) && candidate_open(candidate))
        });
    Ok(
        json!({"items":items,"context":context,"permissions":{"create":can_create,"review":scope.review}}),
    )
}

fn can_review_candidate(scope: &Scope<'_>, viewer: &Viewer, feedback: &Value) -> bool {
    scope.review
        && (feedback["review"].is_null()
            || feedback["review"]["reviewer"]["id"] == viewer.researcher
            || scope.manage)
}

fn candidate_open(feedback: &Value) -> bool {
    feedback["supersededBy"].is_null() && feedback["continuation"]["action"] != "end"
}

fn validate_create(input: &Value) -> Result<()> {
    let target = &input["target"];
    let at = &target["observationRef"];
    let task = &target["taskRef"];
    let anchor = &input["anchor"];
    if !keys(
        input,
        &["requestId", "target", "anchor", "text"],
        &["feedbackId"],
    ) || !input["requestId"].as_str().is_some_and(id)
        || !bounded(&input["text"], 4000, true)
        || input
            .get("feedbackId")
            .is_some_and(|value| !value.as_str().is_some_and(id))
        || !keys(target, &["observationRef", "taskRef"], &[])
        || !keys(at, &["sequence", "stateDigest"], &[])
        || !positive(&at["sequence"])
        || !hash(&at["stateDigest"])
        || !keys(task, &["id", "version"], &[])
        || !task["id"].as_str().is_some_and(id)
        || !bounded(&task["version"], 128, true)
        || !bounded(&anchor["quote"], 32000, true)
    {
        return Err(INVALID);
    }
    let valid_anchor = match anchor["kind"].as_str() {
        Some("source") => {
            keys(
                anchor,
                &[
                    "kind",
                    "sourceDigest",
                    "file",
                    "startLine",
                    "endLine",
                    "quote",
                ],
                &[],
            ) && hash(&anchor["sourceDigest"])
                && bounded(&anchor["file"], 512, true)
                && positive(&anchor["startLine"])
                && positive(&anchor["endLine"])
        }
        Some("mathematics") => {
            keys(
                anchor,
                &[
                    "kind",
                    "field",
                    "fieldDigest",
                    "startOffset",
                    "endOffset",
                    "quote",
                ],
                &[],
            ) && matches!(
                anchor["field"].as_str(),
                Some(
                    "objective" | "statement" | "premises" | "derivation" | "finding" | "feedback"
                )
            ) && hash(&anchor["fieldDigest"])
                && revision(&anchor["startOffset"]).is_some()
                && positive(&anchor["endOffset"])
        }
        _ => false,
    };
    if !valid_anchor {
        return Err(INVALID);
    }
    Ok(())
}

fn verify_anchor(anchor: &Value, context: &Value) -> Result<()> {
    let quote = anchor["quote"].as_str().unwrap();
    if anchor["kind"] == "source" {
        let source = &context["source"];
        let start = revision(&anchor["startLine"]).unwrap() as usize;
        let end = revision(&anchor["endLine"]).unwrap() as usize;
        let text = source["source"].as_str().ok_or(SOURCE_CONFLICT)?;
        if start > end
            || end - start >= 200
            || source["sourceDigest"] != anchor["sourceDigest"]
            || source["file"] != anchor["file"]
            || source["sourceDigest"] != digest(text)
        {
            return Err(SOURCE_CONFLICT);
        }
        let lines = text.split('\n').collect::<Vec<_>>();
        if lines
            .get(start - 1..end)
            .is_none_or(|lines| lines.join("\n") != quote)
        {
            return Err(SOURCE_CONFLICT);
        }
    } else {
        let field = rows(&context["fields"])
            .iter()
            .find(|field| {
                field["field"] == anchor["field"] && field["digest"] == anchor["fieldDigest"]
            })
            .and_then(|field| field["text"].as_str())
            .ok_or(FIELD_CONFLICT)?;
        let start = revision(&anchor["startOffset"]).unwrap() as usize;
        let end = revision(&anchor["endOffset"]).unwrap() as usize;
        if start >= end
            || !field
                .encode_utf16()
                .skip(start)
                .take(end - start)
                .eq(quote.encode_utf16())
        {
            return Err(FIELD_CONFLICT);
        }
    }
    Ok(())
}

pub(super) fn create(viewer: &Viewer, run_id: &str, input: Value) -> Result<Value> {
    create_in_scope(viewer, None, run_id, input)
}

pub(super) fn create_project(
    viewer: &Viewer,
    project_id: &str,
    run_id: &str,
    input: Value,
) -> Result<Value> {
    create_in_scope(viewer, Some(project_id), run_id, input)
}

fn create_in_scope(
    viewer: &Viewer,
    project_id: Option<&str>,
    run_id: &str,
    input: Value,
) -> Result<Value> {
    let mut scope = Scope::open(viewer, project_id, run_id)?;
    validate_create(&input)?;
    let operation = format!("annotation:{run_id}");
    if let Some(previous) = receipt(viewer, &scope.state, &operation, &input)? {
        return rows(&scope.state["annotations"])
            .iter()
            .find(|item| item["id"] == previous["resultId"])
            .cloned()
            .ok_or(MISSING_ANNOTATION);
    }
    let target = &input["target"];
    let anchor = &input["anchor"];
    let context = context(
        viewer,
        &scope,
        run_id,
        Selection {
            task: target["taskRef"]["id"].as_str().unwrap(),
            version: target["taskRef"]["version"].as_str().unwrap(),
            commit: None,
            source_digest: anchor["sourceDigest"].as_str(),
            observation: Some(&target["observationRef"]),
            feedback: input.get("feedbackId"),
        },
    )?;
    verify_anchor(anchor, &context)?;
    let id = format!("annotation-{}", &receipt_key(viewer, &input)[..32]);
    let at = now();
    let mut item = json!({
        "id":id,"author":viewer.author(),"target":context["target"],"anchor":anchor,"text":input["text"],
        "status":"open","replies":[],"revision":1,"createdAt":at,"updatedAt":at,
    });
    if let Some(feedback_id) = input.get("feedbackId") {
        item["feedbackId"] = feedback_id.clone();
        let index = rows(&scope.state["feedback"])
            .iter()
            .position(|feedback| feedback["id"] == *feedback_id)
            .ok_or(MISSING_CANDIDATE)?;
        let feedback = &scope.state["feedback"][index];
        if feedback["author"]["id"] != viewer.researcher {
            if !can_review_candidate(&scope, viewer, feedback) {
                return Err(ReadError::Http(
                    403,
                    "此候选的评审批注需要当前负责评审的操作权限。",
                ));
            }
            if !candidate_open(feedback) {
                return Err(ReadError::Http(409, "请在最新候选上添加评审意见。"));
            }
            item["reviewCommentId"] = id.clone().into();
            let feedback = &mut scope.state["feedback"][index];
            if feedback["reviewComments"].is_null() {
                feedback["reviewComments"] = json!([]);
            }
            feedback["reviewComments"].as_array_mut()
                .ok_or_else(|| ReadError::Invalid("invalid review comments".into()))?
                .push(json!({"id":id,"author":item["author"],"text":item["text"],"createdAt":at,"anchor":anchor}));
            bump(feedback, &at)?;
        }
    }
    annotation_array(&mut scope.state)?.push(item.clone());
    scope.save(
        viewer,
        &operation,
        &input,
        &item,
        ("annotation-created", "标注具体推导或源码片段"),
    )?;
    Ok(item)
}

pub(super) fn update(
    viewer: &Viewer,
    run_id: &str,
    annotation_id: &str,
    input: Value,
) -> Result<Value> {
    update_in_scope(viewer, None, run_id, annotation_id, input)
}

pub(super) fn update_project(
    viewer: &Viewer,
    project_id: &str,
    run_id: &str,
    annotation_id: &str,
    input: Value,
) -> Result<Value> {
    update_in_scope(viewer, Some(project_id), run_id, annotation_id, input)
}

fn update_in_scope(
    viewer: &Viewer,
    project_id: Option<&str>,
    run_id: &str,
    annotation_id: &str,
    input: Value,
) -> Result<Value> {
    let mut scope = Scope::open(viewer, project_id, run_id)?;
    let Some(action @ ("reply" | "resolve" | "reopen")) = input["action"].as_str() else {
        return Err(INVALID);
    };
    if !keys(
        &input,
        &["requestId", "expectedRevision", "action"],
        &["text"],
    ) || !input["requestId"].as_str().is_some_and(id)
        || revision(&input["expectedRevision"]).is_none()
        || input
            .get("text")
            .is_some_and(|text| !bounded(text, 4000, true))
    {
        return Err(INVALID);
    }
    let index = rows(&scope.state["annotations"])
        .iter()
        .position(|item| item["id"] == annotation_id && item["target"]["runId"] == run_id)
        .ok_or(MISSING_ANNOTATION)?;
    let operation = format!("annotation-update:{annotation_id}");
    let item = &scope.state["annotations"][index];
    if receipt(viewer, &scope.state, &operation, &input)?.is_some() {
        return Ok(item.clone());
    }
    let saved_revision = revision(&item["revision"])
        .ok_or_else(|| ReadError::Invalid("invalid private annotation revision".into()))?;
    if Some(saved_revision) != revision(&input["expectedRevision"]) {
        return Err(ReadError::Http(409, "资料已经更新，请重新核对当前版本。"));
    }
    if action != "reply" && !scope.can_resolve(viewer, item, scope.feedback(&item["feedbackId"])) {
        return Err(ReadError::Http(403, "没有处理这条批注的权限。"));
    }
    let item = &mut scope.state["annotations"][index];
    let actor = viewer.author();
    let at = now();
    match action {
        "reply" => {
            let text = input["text"]
                .as_str()
                .ok_or(ReadError::Http(400, "请填写批注回应。"))?;
            let replies = item["replies"]
                .as_array_mut()
                .ok_or_else(|| ReadError::Invalid("invalid annotation replies".into()))?;
            replies.push(json!({"id":random_id()?,"author":actor,"text":text,"createdAt":at}));
        }
        "resolve" => {
            let mut resolution = json!({"actor":actor,"createdAt":at});
            if let Some(text) = input.get("text") {
                resolution["text"] = text.clone();
            }
            item["status"] = "resolved".into();
            item["resolution"] = resolution;
        }
        _ => {
            item["status"] = "open".into();
            item.as_object_mut().unwrap().shift_remove("resolution");
        }
    }
    bump(item, &at)?;
    item["lastAction"] = json!({"action":action,"actor":actor,"createdAt":at});
    let item = item.clone();
    let event = match action {
        "reply" => ("annotation-replied", "回应具体推导或源码批注"),
        "resolve" => ("annotation-resolved", "解决一条片段批注"),
        _ => ("annotation-reopened", "重新打开一条片段批注"),
    };
    scope.save(viewer, &operation, &input, &item, event)?;
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::super::notifications::test_directory;
    use super::*;
    use crate::record_file::{read_record, write_record};

    #[test]
    fn shared_candidate_annotations_preserve_assignment_and_the_frozen_review_source() {
        let temp = test_directory();
        let author = Viewer::new(temp.path(), "account:author").unwrap();
        let reviewer = Viewer::new(temp.path(), "account:reviewer").unwrap();
        let collaborator = Viewer::new(temp.path(), "account:collaborator").unwrap();
        let outsider = Viewer::new(temp.path(), "account:outsider").unwrap();
        let run_id = "sample-run";
        let run_file = temp
            .path()
            .join("owners")
            .join(digest(author.owner))
            .join("runs")
            .join(run_id)
            .join("run.json");
        let at = json!({"sequence":1,"stateDigest":digest("frozen-observation")});
        let task = json!({"id":"goal","version":"one","premises":[]});
        let source = "theorem sample : True := True.intro";
        let frame = json!({
            "sequence":at["sequence"],"snapshot":{"stateDigest":at["stateDigest"]},
            "inspection":{"tasks":[task]},"checks":[],"sources":[],
        });
        write_record(
            &run_file,
            &json!({
                "owner":author.owner,"run":{"id":run_id,"observation":frame},
            }),
        )
        .unwrap();
        let project_id = "sample-project";
        let project_path = project_file(temp.path(), project_id).unwrap();
        write_record(&project_path, &json!({
            "owner":author.owner,"requests":{},"activity":[],"contributions":[],
            "project":{"id":project_id,"owner":author.author(),"revision":10,"visibility":"public","members":[
                {"researcherId":reviewer.researcher,"role":"collaborator"},
                {"researcherId":collaborator.researcher,"role":"collaborator"},
            ]},
            "bindings":[{"runId":run_id,"runOwner":author.owner,"statementVersionId":"frozen-version","grants":{"proof":true}}],
            "feedback":[{
                "id":"candidate","author":author.author(),"kind":"proof-submission","revision":2,
                "target":{"runId":run_id,"observationRef":at,"taskRef":{"id":"goal","version":"one"}},
                "payload":{"source":source,"base":{"commit":"saved-commit","file":"Main.lean","environmentDigest":digest("saved-lean")}},
                "review":{"reviewer":reviewer.author()},
            }],
        })).unwrap();
        let url = Url::parse(
            "https://example.test/annotations?task=goal&taskVersion=one&feedback=candidate",
        )
        .unwrap();
        assert!(matches!(
            list_project(&outsider, project_id, run_id, &url),
            Err(ReadError::Http(403, _))
        ));
        let page = list_project(&reviewer, project_id, run_id, &url).unwrap();
        assert_eq!(page["context"]["source"]["source"], source);
        assert_eq!(
            page["context"]["target"]["statementVersionId"],
            "frozen-version"
        );
        assert_eq!(page["permissions"], json!({"create":true,"review":true}));
        let other_page = list_project(&collaborator, project_id, run_id, &url).unwrap();
        assert_eq!(
            other_page["permissions"],
            json!({"create":false,"review":true})
        );
        let request = json!({
            "requestId":"candidate-review","text":"Check the constructor.","feedbackId":"candidate",
            "target":{"observationRef":at,"taskRef":{"id":"goal","version":"one"}},
            "anchor":{"kind":"source","sourceDigest":digest(source),"file":"Main.lean","startLine":1,"endLine":1,"quote":source},
        });
        assert!(matches!(
            create_project(&collaborator, project_id, run_id, request.clone()),
            Err(ReadError::Http(403, _))
        ));
        let mut wrong_observation = request.clone();
        wrong_observation["target"]["observationRef"]["stateDigest"] =
            digest("another frame").into();
        assert!(matches!(
            create_project(&reviewer, project_id, run_id, wrong_observation),
            Err(ReadError::Http(409, _))
        ));
        let item = create_project(&reviewer, project_id, run_id, request.clone()).unwrap();
        let annotation_id = item["id"].as_str().unwrap();
        assert_eq!(item["reviewCommentId"], annotation_id);
        assert_eq!(
            create_project(&reviewer, project_id, run_id, request).unwrap(),
            item
        );
        let mut saved = read_record(&project_path).unwrap().unwrap();
        assert_eq!(saved["project"]["revision"], 11);
        assert_eq!(saved["activity"][0]["type"], "annotation-created");
        assert_eq!(saved["feedback"][0]["revision"], 3);
        assert_eq!(
            saved["feedback"][0]["reviewComments"][0]["id"],
            annotation_id
        );
        assert_eq!(
            saved["feedback"][0]["reviewComments"][0]["anchor"],
            item["anchor"]
        );
        let resolve = json!({"requestId":"resolve","expectedRevision":1,"action":"resolve"});
        assert!(matches!(
            update_project(
                &collaborator,
                project_id,
                run_id,
                annotation_id,
                resolve.clone()
            ),
            Err(ReadError::Http(403, _))
        ));
        saved["feedback"][0]["supersededBy"] = "child".into();
        write_record(&project_path, &saved).unwrap();
        let page = list_project(&reviewer, project_id, run_id, &url).unwrap();
        assert_eq!(page["items"][0]["staleReason"], "candidate-revised");
        assert_eq!(page["permissions"]["create"], false);
        let resolved = update_project(&author, project_id, run_id, annotation_id, resolve).unwrap();
        assert_eq!(resolved["status"], "resolved");
        let saved = read_record(&project_path).unwrap().unwrap();
        assert_eq!(saved["project"]["revision"], 12);
        assert_eq!(saved["activity"][1]["type"], "annotation-resolved");
    }

    #[test]
    fn annotations_remain_private_and_bind_historical_source_and_utf16_offsets() {
        let temp = test_directory();
        let viewer = Viewer::new(temp.path(), "account:modeler").unwrap();
        let other = Viewer::new(temp.path(), "account:other").unwrap();
        let run_id = "sample-run";
        let run_file = temp
            .path()
            .join("owners")
            .join(digest(viewer.owner))
            .join("runs")
            .join(run_id)
            .join("run.json");
        let run_dir = run_file.parent().unwrap();
        let owner_path = temp
            .path()
            .join("research/people")
            .join(format!("{}.json", viewer.researcher));
        write_record(
            &owner_path,
            &json!({
                "owner":viewer.owner,"follows":[{"kind":"theorem","id":"example"}],"requests":{},
                "inbox":{"update:sample":{"read":true,"processed":true}},
            }),
        )
        .unwrap();
        write_record(
            &run_file,
            &json!({"owner":viewer.owner,"run":{"id":run_id},"observationSequence":2}),
        )
        .unwrap();
        let source = "theorem example : True := by\n  trivial\n";
        let source_digest = digest(source);
        let task = json!({"id":"goal","version":"one","objective":"🔎证据","premises":[]});
        let frame = json!({
            "sequence":1,"snapshot":{"stateDigest":digest("before")},"inspection":{"tasks":[task]},
            "checks":[],"sources":[{
                "taskId":"goal","taskVersion":"one","file":"Goal.lean","commit":"old",
                "sourceDigest":source_digest,"source":{"sha256":source_digest},
            }],
        });
        write_record(&run_dir.join("observations/1.json"), &frame).unwrap();
        write_record(
            &run_dir
                .join("source-blobs")
                .join(format!("{source_digest}.json")),
            &source,
        )
        .unwrap();
        write_record(&run_dir.join("observations/2.json"), &json!({
            "sequence":2,"snapshot":{"stateDigest":digest("after")},"inspection":{"tasks":[task]},
            "checks":[],"sources":[{"taskId":"goal","taskVersion":"one","file":"Goal.lean","commit":"new",
                "sourceDigest":digest("-- alternate source"),"source":"-- alternate source"}],
        })).unwrap();
        let url = Url::parse("https://example.test/api/research/runs/sample-run/annotations?task=goal&taskVersion=one&commit=old").unwrap();
        let initial = list(&viewer, run_id, &url).unwrap();
        assert_eq!(initial["context"]["source"]["source"], source);
        assert_eq!(
            initial["context"]["target"]["observationRef"]["sequence"],
            1
        );
        assert!(matches!(
            list(&other, run_id, &url),
            Err(ReadError::Http(404, _))
        ));
        let guest = Viewer::new(temp.path(), "public").unwrap();
        assert!(matches!(
            list(&guest, run_id, &url),
            Err(ReadError::Http(401, _))
        ));
        let mut request = json!({
            "requestId":"source-note","text":"check this step",
            "target":{"observationRef":{"sequence":1,"stateDigest":digest("before")},"taskRef":{"id":"goal","version":"one"}},
            "anchor":{"kind":"source","sourceDigest":source_digest,"file":"Goal.lean","startLine":2,"endLine":2,"quote":"trivial"},
        });
        assert!(matches!(
            create(&viewer, run_id, request.clone()),
            Err(ReadError::Http(409, _))
        ));
        request["anchor"]["quote"] = "  trivial".into();
        let created = create(&viewer, run_id, request.clone()).unwrap();
        let annotation_id = created["id"].as_str().unwrap();
        let reply = json!({"requestId":"first-reply","action":"reply","expectedRevision":1,"text":"reviewed"});
        assert!(matches!(
            update(&other, run_id, annotation_id, reply.clone()),
            Err(ReadError::Http(404, _))
        ));
        assert_eq!(
            update(&viewer, run_id, annotation_id, reply.clone()).unwrap()["revision"],
            2
        );
        assert!(matches!(
            update(
                &viewer,
                run_id,
                annotation_id,
                json!({
                    "requestId":"stale-resolve","action":"resolve","expectedRevision":1,
                })
            ),
            Err(ReadError::Http(409, _))
        ));
        let resolved = update(
            &viewer,
            run_id,
            annotation_id,
            json!({
                "requestId":"resolve","action":"resolve","expectedRevision":2,
            }),
        )
        .unwrap();
        assert_eq!(
            update(&viewer, run_id, annotation_id, reply).unwrap(),
            resolved
        );
        assert_eq!(create(&viewer, run_id, request.clone()).unwrap(), resolved);
        let saved = read_record(&owner_path).unwrap().unwrap();
        assert_eq!(saved["follows"].as_array().unwrap().len(), 1);
        assert_eq!(saved["inbox"]["update:sample"]["processed"], true);
        assert_eq!(
            saved["requests"][receipt_key(&viewer, &request)]["resultId"],
            annotation_id
        );
        let page = list(&viewer, run_id, &url).unwrap();
        assert_eq!(page["items"][0]["staleReason"], "source-changed");
        assert_eq!(page["items"][0]["replies"].as_array().unwrap().len(), 1);
        request["requestId"] = "objective-note".into();
        request["anchor"] = json!({
            "kind":"mathematics","field":"objective","fieldDigest":digest("🔎证据"),
            "startOffset":2,"endOffset":4,"quote":"证据",
        });
        assert!(create(&viewer, run_id, request).is_ok());
    }
}
