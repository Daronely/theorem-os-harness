//! Compare saved human work against the latest task versions for a project run.
use super::{
    ReadError, Value, json, rows,
    view::{Project, Viewer, query_param},
};
use crate::run_list;
use url::Url;

const MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
const MEMBERS_ONLY: ReadError = ReadError::Http(403, "人工工作的变更影响仅向项目成员开放。");

pub(super) fn read(
    viewer: &Viewer,
    url: &Url,
    project_id: &str,
    run_id: &str,
    candidate_checks: bool,
) -> Result<Value, ReadError> {
    let project = Project::read(viewer, project_id)?;
    let tasks = query_param(url, "taskIds").unwrap_or_default();
    impact(viewer, &project, run_id, &tasks, candidate_checks)
}

pub(super) fn impact(
    viewer: &Viewer,
    project: &Project,
    run_id: &str,
    planned_tasks: &str,
    candidate_checks: bool,
) -> Result<Value, ReadError> {
    let access = project.access(viewer);
    if !access.member {
        return Err(MEMBERS_ONLY);
    }
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(MISSING)?;
    let owner = binding["runOwner"].as_str().ok_or(MISSING)?;
    let run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(MISSING)?;
    let observation = &run["observation"];
    let statement = &binding["statementVersionId"];
    let allow_proof = owner == viewer.owner || (access.edit && binding["grants"]["proof"] == true);
    let mut items = Vec::new();
    let mut add = |kind: &str, record: &Value| {
        let target = &record["target"];
        let task_ref = &target["taskRef"];
        if target["runId"] != run_id
            || target["statementVersionId"] != *statement
            || task_ref.is_null()
        {
            return;
        }
        let Some(id) = record["id"].as_str() else {
            return;
        };
        let candidate = matches!(kind, "candidate" | "review");
        let payload = &record["payload"];
        let base = if candidate { payload.get("base") } else { None };
        let task = rows(&observation["inspection"]["tasks"])
            .iter()
            .find(|task| task["id"] == task_ref["id"]);
        let mut sources = rows(&observation["sources"]).iter().filter(|source| {
            task.is_some_and(|task| {
                source["taskId"] == task["id"] && source["taskVersion"] == task["version"]
            })
        });
        let source = base
            .and_then(|base| sources.clone().find(|row| row["file"] == base["file"]))
            .or_else(|| sources.next());
        let reason = match task {
            None => "task-removed",
            Some(task) if task["version"] != task_ref["version"] => "task-changed",
            Some(_)
                if base.is_some_and(|base| {
                    source.is_none_or(|source| {
                        ["commit", "sourceDigest", "environmentDigest", "file"]
                            .iter()
                            .any(|key| source[*key] != base[*key])
                    })
                }) =>
            {
                "source-changed"
            }
            Some(task)
                if task["id"]
                    .as_str()
                    .is_some_and(|id| planned_tasks.split(',').any(|task| task == id)) =>
            {
                "planned-change"
            }
            _ => return,
        };
        let author = &record["author"];
        let original_author = author["id"] == viewer.researcher;
        let (actor, responsible, continuation) = match kind {
            "review" => {
                let reviewer = &record["review"]["reviewer"];
                (
                    reviewer,
                    reviewer["id"] == viewer.researcher,
                    record.get("reviewContinuation"),
                )
            }
            "handoff" => (
                author,
                original_author || record["recipient"]["id"] == viewer.researcher,
                record.get("continuation"),
            ),
            _ => (author, original_author, record.get("continuation")),
        };
        let continuation = continuation.filter(|value| !value.is_null());
        let active = run["status"] == "running"
            || (candidate
                && payload["libraryTrial"]["requiresNewAttempt"] == true
                && matches!(
                    run["status"].as_str(),
                    Some("completed" | "cancelled" | "error")
                ));
        let may_act = access.edit && (responsible || access.manage) && continuation.is_none();
        let can_continue = may_act
            && task.is_some()
            && reason != "planned-change"
            && active
            && match kind {
                "candidate" => {
                    candidate_checks && original_author && source.is_some() && allow_proof
                }
                "review" => allow_proof,
                "handoff" => original_author || access.manage,
                _ => true,
            };
        let mut item = json!({
            "id":format!("{kind}:{id}"),"kind":kind,"recordId":id,
            "revision":record.get("revision").unwrap_or(&project.0["project"]["revision"]),
            "author":actor,"target":target,"reason":reason,"canContinue":can_continue,"canEnd":may_act,
        });
        if let Some(task) = task {
            item["currentTarget"] = json!({
                "runId":run_id,"statementVersionId":statement,
                "observationRef":{"sequence":observation["sequence"],"stateDigest":observation["snapshot"]["stateDigest"]},
                "taskRef":{"id":task["id"],"version":task["version"]},
            });
        }
        if let Some(continuation) = continuation {
            item["continuation"] = continuation.clone();
        }
        if let Some(source) = source {
            item["currentSource"] = source.clone();
        }
        if let Some(source) = payload.get("source").filter(|_| kind == "candidate") {
            item["source"] = source.clone();
        }
        if let Some(comments) = record.get("reviewComments").filter(|_| candidate) {
            item["comments"] = comments.clone();
        }
        items.push(item);
    };
    if !observation.is_null() {
        for claim in rows(&project.0["assignments"]) {
            if claim["status"] != "released" || !claim["continuation"].is_null() {
                add("claim", claim);
            }
        }
        for candidate in rows(&project.0["feedback"]) {
            if candidate["kind"] != "proof-submission"
                || candidate["payload"].get("source").is_none()
                || (!candidate["supersededBy"].is_null() && candidate["continuation"].is_null())
            {
                continue;
            }
            add("candidate", candidate);
            if !candidate["review"].is_null()
                && (matches!(
                    candidate["decision"]["status"].as_str(),
                    Some("pending" | "not-recorded" | "needs-info")
                ) || !candidate["reviewContinuation"].is_null())
            {
                add("review", candidate);
            }
        }
        for handoff in rows(&project.0["collaboration"]["handoffs"]) {
            if handoff["status"] == "pending" || !handoff["continuation"].is_null() {
                add("handoff", handoff);
            }
        }
    }
    let mut response = json!({"projectId":project.0["project"]["id"],"runId":run_id,"items":items});
    if let Some(version) = observation["inspection"].get("planVersion") {
        response["planVersion"] = version.clone();
    }
    Ok(response)
}
