//! Store the versioned account drafts written by the workbench.
mod schema;
mod submission;

use super::{
    ReadError, Value, annotations, digest, discussion, history, id, json, record, rows,
    view::{Project, Viewer, query_param},
    write::{list_mut, now, revision},
};
use crate::{record_file::write_record, run_list, run_reads::by_id};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;
use url::Url;

const INVALID: ReadError = ReadError::Http(400, "个人研究保存请求格式无效。");
const MISSING_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");
const MISSING_FEEDBACK: ReadError = ReadError::Http(404, "反馈不存在。");
const MISSING_PROJECT_EDIT: ReadError = ReadError::Http(403, "你已没有这个项目的草稿编辑权限。");
const MISSING_REVIEW_EDIT: ReadError = ReadError::Http(403, "你已没有这份评审草稿的编辑权限。");
const WRONG_REVIEW_TARGET: ReadError = ReadError::Http(409, "评审草稿与反馈任务范围不一致。");
const DRAFT_MISSING: ReadError = ReadError::Http(404, "账号草稿不存在。");
const VERSION_MISSING: ReadError = ReadError::Http(404, "账号草稿版本不存在。");
const INVALID_REVISION: ReadError = ReadError::Http(409, "账号草稿版本无效，请重新读取。");

fn key(value: &str) -> bool {
    id(value) && value.as_bytes()[0].is_ascii_alphanumeric()
}

fn known_kind(value: &str) -> bool {
    matches!(
        value,
        "candidate"
            | "discussion"
            | "issue"
            | "issue-reply"
            | "guidance"
            | "annotation"
            | "annotation-reply"
            | "review"
            | "problem"
    )
}

fn invalid_record() -> ReadError {
    ReadError::Invalid("invalid personal research draft record".into())
}

fn project(viewer: &Viewer, scope: &Value) -> Result<Project, ReadError> {
    let project = Project::read(
        viewer,
        scope["projectId"]
            .as_str()
            .ok_or(ReadError::Http(400, "这类草稿需要绑定项目。"))?,
    )?;
    check_project(viewer, scope, &project)?;
    Ok(project)
}

fn check_project(viewer: &Viewer, scope: &Value, project: &Project) -> Result<(), ReadError> {
    let access = project.access(viewer);
    let allowed = match scope["kind"].as_str() {
        Some("discussion") => viewer.owner != "public",
        Some("issue") => access.edit,
        _ => access.member,
    };
    if !allowed {
        return Err(MISSING_PROJECT_EDIT);
    }
    if let Some(version) = scope["statementVersionId"].as_str()
        && by_id(&project.0["versions"], version).is_none()
    {
        return Err(ReadError::Http(409, "草稿对应的陈述版本不可用。"));
    }
    Ok(())
}

fn feedback<'a>(detail: &'a Value, wanted: &Value) -> Result<&'a Value, ReadError> {
    wanted
        .as_str()
        .and_then(|id| by_id(&detail["feedback"], id))
        .ok_or(MISSING_FEEDBACK)
}

fn same_target(scope: &Value, target: &Value) -> bool {
    scope["runId"] == target["runId"]
        && scope["taskId"] == target["taskRef"]["id"]
        && scope["taskVersion"] == target["taskRef"]["version"]
}

fn authorize_review(viewer: &Viewer, scope: &Value, value: &Value) -> Result<(), ReadError> {
    let project_id = scope["projectId"]
        .as_str()
        .ok_or(ReadError::Http(400, "评审草稿需要保留原反馈与补充类型。"))?;
    let purpose = scope["purpose"]
        .as_str()
        .filter(|p| !p.is_empty())
        .ok_or(ReadError::Http(400, "评审草稿需要保留原反馈与补充类型。"))?;
    if scope["sourceFeedbackId"].is_null() {
        return Err(ReadError::Http(400, "评审草稿需要保留原反馈与补充类型。"));
    }
    let project = Project::read(viewer, project_id)?;
    let access = project.access(viewer);
    let detail = project.detail(viewer)?;
    let feedback = feedback(&detail, &scope["sourceFeedbackId"])?;
    let own = feedback["author"]["id"] == viewer.researcher;
    let allowed = if purpose == "resubmit" {
        own
    } else {
        access.member
    };
    if !allowed {
        return Err(MISSING_REVIEW_EDIT);
    }
    let target = &feedback["target"];
    if purpose == "decision" {
        let grant = match feedback["kind"].as_str() {
            Some("guidance") => "guidance",
            Some("plan-approval") => "approve",
            Some("proof-submission") => "proof",
            _ => "edit",
        };
        if !access.edit
            || (!target.is_null()
                && !target["runId"].as_str().is_some_and(|run_id| {
                    by_id_for_run(&detail["runs"], run_id)
                        .is_some_and(|binding| binding["permissions"][grant] == true)
                }))
            || (!feedback["review"].is_null()
                && feedback["review"]["reviewer"]["id"] != viewer.researcher
                && !access.manage)
        {
            return Err(MISSING_REVIEW_EDIT);
        }
        if let Some(status) = value["status"].as_str().filter(|status| !status.is_empty())
            && (!matches!(status, "accepted" | "declined" | "needs-info")
                || (status == "accepted"
                    && own
                    && feedback["kind"] == "proof-submission"
                    && feedback["candidateDelivery"]["policy"] == "reviewed"))
        {
            return Err(ReadError::Http(403, "请交由另一位成员评审自己的提交。"));
        }
        let statement = target
            .get("statementVersionId")
            .unwrap_or(&feedback["statementVersionId"]);
        if value["revision"].as_f64() > feedback["revision"].as_f64()
            || scope["statementVersionId"] != *statement
        {
            return Err(WRONG_REVIEW_TARGET);
        }
    }
    if !same_target(scope, target) {
        return Err(WRONG_REVIEW_TARGET);
    }
    Ok(())
}

fn by_id_for_run<'a>(bindings: &'a Value, id: &str) -> Option<&'a Value> {
    rows(bindings).iter().find(|binding| binding["runId"] == id)
}

struct Bound<'a> {
    record: &'a Value,
    owner: &'a str,
    run: Value,
    own: bool,
    edit: bool,
}

impl Bound<'_> {
    fn grant(&self, key: &str) -> bool {
        self.own || (self.edit && self.record["grants"][key] == true)
    }
}

fn resolve<'a>(viewer: &Viewer, project: &'a Project, id: &str) -> Result<Bound<'a>, ReadError> {
    let binding = by_id_for_run(&project.0["bindings"], id).ok_or(MISSING_BINDING)?;
    let owner = binding["runOwner"].as_str().ok_or(MISSING_BINDING)?;
    let own = owner == viewer.owner;
    let access = project.access(viewer);
    if !own && !access.member && binding["exposure"] != "public" {
        return Err(MISSING_BINDING);
    }
    let run = run_list::read_owned(viewer.root, owner, id)?.ok_or(MISSING_BINDING)?;
    Ok(Bound {
        record: binding,
        owner,
        run,
        own,
        edit: access.member && access.edit,
    })
}

fn at(frame: &Value, wanted: &Value) -> bool {
    wanted.is_object()
        && frame["sequence"] == wanted["sequence"]
        && frame["snapshot"]["stateDigest"] == wanted["stateDigest"]
}

fn matches_task(task: &Value, scope: &Value) -> bool {
    task["id"] == scope["taskId"] && task["version"] == scope["taskVersion"]
}

fn task_in_history(scope: &Value, frames: &[Value]) -> Result<(), ReadError> {
    if (!scope["taskId"].is_null() || !scope["taskVersion"].is_null())
        && (scope["taskId"].is_null()
            || scope["taskVersion"].is_null()
            || !frames.iter().any(|frame| {
                rows(&frame["inspection"]["tasks"])
                    .iter()
                    .chain(rows(&frame["history"]))
                    .any(|task| matches_task(task, scope))
            }))
    {
        return Err(ReadError::Http(409, "草稿对应的任务版本不可用。"));
    }
    Ok(())
}

fn authorize_annotation(
    viewer: &Viewer,
    scope: &Value,
    value: &Value,
    kind: &str,
) -> Result<(), ReadError> {
    let run_id = scope["runId"]
        .as_str()
        .ok_or(ReadError::Http(400, "这类草稿需要绑定精确运行。"))?;
    let project_id = scope["projectId"].as_str();
    let project_record = project_id.map(|id| Project::read(viewer, id)).transpose()?;
    let (owner, run) = if let Some(project_record) = &project_record {
        let bound = resolve(viewer, project_record, run_id)?;
        check_project(viewer, scope, project_record)?;
        if !scope["statementVersionId"].is_null()
            && scope["statementVersionId"] != bound.record["statementVersionId"]
        {
            return Err(ReadError::Http(403, "草稿对应的项目范围不可用。"));
        }
        if kind == "guidance" && !bound.grant("guidance") {
            return Err(ReadError::Http(403, "你已没有这次运行的指导权限。"));
        }
        (bound.owner, bound.run)
    } else {
        let run = run_list::read_owned(viewer.root, viewer.owner, run_id)?
            .ok_or(ReadError::Http(404, "草稿对应的运行不可用。"))?;
        if !scope["statementVersionId"].is_null() || !scope["sourceFeedbackId"].is_null() {
            return Err(ReadError::Http(400, "反馈草稿需要绑定项目。"));
        }
        (viewer.owner, run)
    };
    let frames = history::observations(viewer.root, owner, &run)?;
    task_in_history(scope, &frames)?;
    if kind != "annotation-reply"
        && !frames
            .iter()
            .any(|frame| at(frame, &value["observationRef"]))
    {
        return Err(ReadError::Http(409, "草稿对应的冻结观测不可用。"));
    }
    if kind != "guidance" {
        let (Some(task), Some(version)) = (scope["taskId"].as_str(), scope["taskVersion"].as_str())
        else {
            return Err(ReadError::Http(400, "批注草稿需要绑定任务版本。"));
        };
        let mut url = Url::parse("http://localhost").unwrap();
        url.query_pairs_mut()
            .extend_pairs([("task", task), ("taskVersion", version)]);
        for (field, key) in [("sourceFeedbackId", "feedback"), ("commit", "commit")] {
            if let Some(value) = scope[field].as_str() {
                url.query_pairs_mut().append_pair(key, value);
            }
        }
        let page = match project_id {
            Some(id) => annotations::list_project(viewer, id, run_id, &url)?,
            None => annotations::list(viewer, run_id, &url)?,
        };
        if kind == "annotation-reply"
            && !scope["threadId"].as_str().is_some_and(|id| {
                by_id(&page["items"], id)
                    .is_some_and(|item| item["target"]["taskRef"]["version"] == version)
            })
        {
            return Err(ReadError::Http(409, "回复草稿对应的批注线程不可用。"));
        }
    }
    Ok(())
}

fn authorize_target(
    viewer: &Viewer,
    project: &Project,
    scope: &Value,
    value: &Value,
    kind: &str,
) -> Result<(), ReadError> {
    let Some(id) = scope["runId"].as_str() else {
        if kind == "candidate"
            || ["taskId", "taskVersion", "commit"]
                .iter()
                .any(|key| !scope[*key].is_null())
        {
            return Err(ReadError::Http(400, "候选或任务草稿需要绑定精确运行。"));
        }
        return Ok(());
    };
    let bound = resolve(viewer, project, id)?;
    if kind == "candidate" && !bound.grant("proof") {
        return Err(ReadError::Http(403, "没有这项运行操作权限。"));
    }
    if scope["statementVersionId"] != bound.record["statementVersionId"] {
        return Err(ReadError::Http(409, "草稿与运行的陈述版本不一致。"));
    }
    let frames = history::observations(viewer.root, bound.owner, &bound.run)?;
    task_in_history(scope, &frames)?;
    if kind == "candidate" && !scope["taskId"].is_null() {
        let base = &value["baseSource"];
        if scope["commit"].is_null()
            || base["taskId"] != scope["taskId"]
            || base["taskVersion"] != scope["taskVersion"]
            || base["commit"] != scope["commit"]
            || !frames
                .iter()
                .find(|frame| at(frame, &value["baseObservation"]))
                .is_some_and(|frame| {
                    let base = canonical_json(base);
                    rows(&frame["sources"])
                        .iter()
                        .any(|source| canonical_json(source) == base)
                })
        {
            return Err(ReadError::Http(409, "候选草稿的冻结源码与观测身份不一致。"));
        }
    }
    if kind == "issue"
        && !value["target"].is_null()
        && !frames.iter().any(|frame| {
            at(frame, &value["target"]["observationRef"])
                && (scope["taskId"].is_null()
                    || rows(&frame["inspection"]["tasks"])
                        .iter()
                        .any(|task| matches_task(task, scope)))
        })
    {
        return Err(ReadError::Http(409, "议题草稿的冻结观测与任务身份不一致。"));
    }
    Ok(())
}

fn authorize(viewer: &Viewer, scope: &Value, value: &mut Value) -> Result<(), ReadError> {
    let kind = scope["kind"]
        .as_str()
        .filter(|kind| known_kind(kind))
        .ok_or_else(invalid_record)?;
    if kind == "problem" {
        if !scope["draftKey"].as_str().is_some_and(key)
            || !scope.as_object().is_some_and(|fields| fields.len() == 2)
        {
            return Err(ReadError::Http(400, "新题草稿范围无效。"));
        }
        return Ok(());
    }
    if !scope["draftKey"].is_null() {
        return Err(ReadError::Http(400, "新题草稿范围无效。"));
    }
    match kind {
        "review" => return authorize_review(viewer, scope, value),
        "guidance" | "annotation" | "annotation-reply" => {
            return authorize_annotation(viewer, scope, value, kind);
        }
        _ => {}
    }
    let project = project(viewer, scope)?;
    authorize_target(viewer, &project, scope, value, kind)?;
    match kind {
        "candidate" => {
            if ["taskId", "taskVersion", "commit"]
                .iter()
                .any(|key| scope[*key].is_null())
            {
                return Err(ReadError::Http(400, "候选草稿需要保留精确任务与源码提交。"));
            }
            if !value["revisionOf"].is_null() {
                let detail = project.detail(viewer)?;
                let parent = feedback(&detail, &value["revisionOf"]["feedbackId"])?;
                if scope["sourceFeedbackId"] != value["revisionOf"]["feedbackId"]
                    || parent["kind"] != "proof-submission"
                    || parent["author"]["id"] != viewer.researcher
                    || parent["target"]["runId"] != scope["runId"]
                    || parent["target"]["taskRef"]["id"] != scope["taskId"]
                {
                    return Err(ReadError::Http(403, "原候选修订不属于当前账号或目标运行。"));
                }
            } else if !scope["sourceFeedbackId"].is_null() {
                return Err(ReadError::Http(400, "候选草稿的来源与修订信息不一致。"));
            }
        }
        "discussion" => {
            let baseline = &value["baseline"];
            let context = &baseline["context"];
            let version = scope["statementVersionId"]
                .as_str()
                .and_then(|id| by_id(&project.0["versions"], id));
            if baseline["statementVersionId"] != scope["statementVersionId"]
                || baseline.get("sourceDigest")
                    != version.and_then(|version| version.get("sourceDigest"))
                || (!context.is_null()
                    && (!same_target(scope, context) || context["commit"] != scope["commit"]))
            {
                return Err(ReadError::Http(409, "讨论草稿的陈述与源码身份不一致。"));
            }
            if !context.is_null() {
                value["baseline"]["context"] = discussion::context(viewer, &project, context)?.0;
            }
        }
        "issue" => {
            let target = &value["target"];
            if value["statementVersionId"] != scope["statementVersionId"]
                || value["sourceFeedbackId"] != scope["sourceFeedbackId"]
                || !same_target(scope, target)
                || (!target.is_null()
                    && target["statementVersionId"] != scope["statementVersionId"])
            {
                return Err(ReadError::Http(409, "议题草稿与保存范围不一致。"));
            }
            if !scope["sourceFeedbackId"].is_null() {
                feedback(&project.detail(viewer)?, &scope["sourceFeedbackId"])?;
            }
        }
        "issue-reply" => {
            let issue = scope["issueId"]
                .as_str()
                .and_then(|id| by_id(&project.0["collaboration"]["issues"], id))
                .ok_or(ReadError::Http(404, "草稿对应的议题不可用。"))?;
            if scope["issueRevision"] != value["revision"]
                || value["revision"].as_f64() > issue["revision"].as_f64()
                || issue["statementVersionId"] != scope["statementVersionId"]
                || !same_target(scope, &issue["target"])
            {
                return Err(ReadError::Http(409, "回复草稿的议题版本或任务范围不一致。"));
            }
            if value["replyTo"]
                .as_str()
                .filter(|id| !id.is_empty())
                .is_some_and(|id| by_id(&issue["replies"], id).is_none())
                || value["proposalId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .is_some_and(|id| {
                        !by_id(&issue["replies"], id)
                            .is_some_and(|reply| reply["kind"] == "proposal")
                    })
            {
                return Err(ReadError::Http(409, "回复草稿引用的议题内容不可用。"));
            }
            if value["feedbackId"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
            {
                feedback(&project.detail(viewer)?, &value["feedbackId"])?;
            }
        }
        _ => unreachable!("draft kind was handled above"),
    }
    Ok(())
}

fn draft_view(
    viewer: &Viewer,
    stored: &Value,
    include: impl Fn(&Value) -> bool,
) -> Result<Value, ReadError> {
    let mut scope = stored["scope"].clone();
    let fields = scope.as_object_mut().ok_or_else(invalid_record)?;
    fields.insert("owner".into(), viewer.researcher.clone().into());
    let versions = rows(&stored["versions"])
        .iter()
        .rev()
        .filter(|version| include(version))
        .map(|version| {
            let mut info = version.as_object().ok_or_else(invalid_record)?.clone();
            info.shift_remove("value");
            Ok(Value::Object(info))
        })
        .collect::<Result<Vec<_>, ReadError>>()?;
    Ok(json!({"id":stored["id"],"scope":scope,"revision":stored["revision"],"versions":versions}))
}

fn list(viewer: &Viewer, url: &Url, directory: &Path) -> Result<Value, ReadError> {
    let kind = query_param(url, "kind");
    let status = query_param(url, "status");
    if kind.as_deref().is_some_and(|kind| !known_kind(kind))
        || status
            .as_deref()
            .is_some_and(|status| !matches!(status, "open" | "archived" | "all"))
    {
        return Err(INVALID);
    }
    if !viewer.owner.starts_with("account:") {
        return Ok(json!({"account":false,"items":[]}));
    }
    let project = query_param(url, "projectId").filter(|project| !project.is_empty());
    if project.as_deref().is_some_and(|project| !key(project)) {
        return Err(INVALID);
    }
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(json!({"account":true,"items":[]}));
        }
        Err(error) => return Err(error.into()),
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    let mut items = Vec::new();
    for path in paths {
        if path.extension().is_none_or(|ext| ext != "json")
            || !path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .is_some_and(id)
        {
            continue;
        }
        let Some(stored) = record(&path)? else {
            continue;
        };
        let scope = &stored["scope"];
        if project
            .as_deref()
            .is_some_and(|project| scope["projectId"] != project)
            || kind.as_deref().is_some_and(|kind| scope["kind"] != kind)
        {
            continue;
        }
        let latest = rows(&stored["versions"])
            .last()
            .ok_or_else(invalid_record)?;
        match authorize(viewer, scope, &mut latest["value"].clone()) {
            Ok(()) => {}
            Err(ReadError::Http(403 | 404 | 409, _)) => continue,
            Err(error) => return Err(error),
        }
        let status = status.as_deref().unwrap_or("open");
        let view = draft_view(viewer, &stored, |version| {
            status == "all"
                || (version["status"].as_str().unwrap_or("open") == "open") == (status == "open")
        })?;
        if !rows(&view["versions"]).is_empty() {
            items.push(view);
        }
    }
    items.sort_by(|a, b| {
        b["versions"][0]["savedAt"]
            .as_str()
            .cmp(&a["versions"][0]["savedAt"].as_str())
    });
    Ok(json!({"account":true,"items":items}))
}

fn directory(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("research-personal/drafts")
}

fn account(viewer: &Viewer) -> Result<(), ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录后保存个人研究。"));
    }
    if !viewer.owner.starts_with("account:") {
        return Err(ReadError::Http(
            401,
            "请登录账号后保存跨设备草稿；本机备份仍可使用。",
        ));
    }
    Ok(())
}

fn draft_path(viewer: &Viewer, id: &str) -> Result<PathBuf, ReadError> {
    if !key(id) {
        return Err(INVALID);
    }
    account(viewer)?;
    Ok(directory(viewer).join(format!("{id}.json")))
}

fn result(viewer: &Viewer, stored: &Value, wanted: Option<&str>) -> Result<Value, ReadError> {
    let mut version = match wanted {
        Some(id) => by_id(&stored["versions"], id),
        None => rows(&stored["versions"]).last(),
    }
    .ok_or(VERSION_MISSING)?
    .clone();
    authorize(
        viewer,
        &stored["scope"],
        version.get_mut("value").ok_or_else(invalid_record)?,
    )?;
    Ok(
        json!({"draft":draft_view(viewer, stored, |_| true)?,"version":version,"conflict":version["conflict"]}),
    )
}

pub(super) fn read(viewer: &Viewer, url: &Url, draft_id: Option<&str>) -> Result<Value, ReadError> {
    let Some(draft_id) = draft_id else {
        return list(viewer, url, &directory(viewer));
    };
    let stored = record(&draft_path(viewer, draft_id)?)?.ok_or(DRAFT_MISSING)?;
    let wanted = query_param(url, "version").filter(|value| !value.is_empty());
    Ok(json!({"item":result(viewer, &stored, wanted.as_deref())?}))
}

pub(super) fn save(
    viewer: &Viewer,
    mut input: Value,
    source_limit: usize,
) -> Result<Value, ReadError> {
    account(viewer)?;
    let mut value = schema::save(&mut input, source_limit)?;
    let scope = &input["scope"];
    authorize(viewer, scope, &mut value)?;
    let id = format!("draft_{}", &digest(&canonical_json(scope))[..32]);
    let path = draft_path(viewer, &id)?;
    let mut stored = record(&path)?.unwrap_or_else(|| {
        json!({
            "id":id,"scope":scope,"revision":0,"versions":[],"requests":{},
        })
    });
    let request = input["requestId"].as_str().ok_or(INVALID)?;
    let intent = digest(&canonical_json(&input));
    if let Some(previous) = stored["requests"].get(request) {
        if previous["digest"] != intent {
            return Err(ReadError::Http(409, "这个请求已用于另一份账号草稿。"));
        }
        return result(
            viewer,
            &stored,
            Some(previous["versionId"].as_str().ok_or_else(invalid_record)?),
        );
    }
    let expected = revision(&input["expectedRevision"]).ok_or(INVALID_REVISION)?;
    let current = revision(&stored["revision"]).ok_or_else(invalid_record)?;
    if expected > current {
        return Err(INVALID_REVISION);
    }
    let version_id = format!("version_{}", &digest(&format!("{id}\0{request}"))[..32]);
    let version = json!({
        "id":version_id,"revision":current+1,"baseRevision":expected,"conflict":expected!=current,
        "summary":input["summary"],"value":value,"deviceId":input["deviceId"],"deviceName":input["deviceName"],
        "clientUpdatedAt":input["clientUpdatedAt"],"savedAt":now(),
    });
    stored["revision"] = (current + 1).into();
    list_mut(&mut stored, "versions")?.push(version.clone());
    stored["requests"][request] = json!({"digest":intent,"versionId":version_id});
    write_record(&path, &stored)?;
    Ok(
        json!({"draft":draft_view(viewer, &stored, |_| true)?,"version":version,"conflict":version["conflict"]}),
    )
}

fn lifecycle_input(input: &Value) -> Result<(&str, &str, &str), ReadError> {
    let fields = input.as_object().ok_or(INVALID)?;
    let request = input["requestId"]
        .as_str()
        .filter(|v| key(v))
        .ok_or(INVALID)?;
    let version = input["versionId"]
        .as_str()
        .filter(|v| key(v))
        .ok_or(INVALID)?;
    let action = input["action"]
        .as_str()
        .filter(|v| matches!(*v, "submitted" | "restore" | "discard"))
        .ok_or(INVALID)?;
    if fields.len() != 3 + usize::from(fields.contains_key("submission")) {
        return Err(INVALID);
    }
    if let Some(submission) = input.get("submission")
        && (submission.as_object().is_none_or(|v| v.len() != 2)
            || !submission["id"].as_str().is_some_and(key)
            || !matches!(
                submission["kind"].as_str(),
                Some(
                    "feedback"
                        | "issue"
                        | "issue-reply"
                        | "guidance"
                        | "annotation"
                        | "annotation-reply"
                        | "review"
                        | "formalization"
                        | "run"
                )
            ))
    {
        return Err(INVALID);
    }
    Ok((request, version, action))
}

pub(super) fn update(viewer: &Viewer, id: &str, input: Value) -> Result<Value, ReadError> {
    let (request, version_id, action) = lifecycle_input(&input)?;
    let path = draft_path(viewer, id)?;
    let mut stored = record(&path)?.ok_or(DRAFT_MISSING)?;
    let intent = digest(&canonical_json(&input));
    let scope = stored["scope"].clone();
    let replay = stored["lifecycleRequests"].get(request).cloned();
    let versions = list_mut(&mut stored, "versions")?;
    let index = versions
        .iter()
        .position(|version| version["id"] == version_id)
        .ok_or(VERSION_MISSING)?;
    authorize(viewer, &scope, &mut versions[index]["value"])?;
    if let Some(previous) = replay {
        if previous != intent {
            return Err(ReadError::Http(409, "这个请求已用于另一项草稿操作。"));
        }
        return result(viewer, &stored, Some(version_id));
    }
    if action == "submitted" {
        let provided = input
            .get("submission")
            .ok_or(ReadError::Http(400, "请关联实际提交记录后归档。"))?;
        let submission = submission::read(viewer, &scope, provided, &versions[index]["value"])?;
        let completed_at = now();
        let mut branch = Some(index);
        while let Some(index) = branch {
            let version = &mut versions[index];
            if version["status"].is_null() || version["status"] == "open" {
                version["status"] = "submitted".into();
                version["submission"] = submission.clone();
                version["completedAt"] = completed_at.clone().into();
            }
            let parent = version["baseRevision"].clone();
            branch = versions[..index]
                .iter()
                .rposition(|version| version["revision"] == parent);
        }
    } else {
        let version = versions[index].as_object_mut().ok_or_else(invalid_record)?;
        version.shift_remove("submission");
        if action == "discard" {
            version.insert("status".into(), "discarded".into());
            version.insert("completedAt".into(), now().into());
        } else {
            version.insert("status".into(), "open".into());
            version.shift_remove("completedAt");
        }
    }
    stored["lifecycleRequests"][request] = intent.into();
    write_record(&path, &stored)?;
    result(viewer, &stored, Some(version_id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;
    use std::path::PathBuf;

    fn drafts(root: &Path, owner: &str) -> PathBuf {
        root.join("owners")
            .join(digest(owner))
            .join("research-personal/drafts")
    }

    fn url(query: &str) -> Url {
        Url::parse(&format!("http://localhost/?{query}")).unwrap()
    }

    #[test]
    fn reads_archived_versions_and_lists_metadata_for_the_owner() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let alice = Viewer::new(root, "account:alice").unwrap();
        let bob = Viewer::new(root, "account:bob").unwrap();
        let anonymous = Viewer::new(root, "public").unwrap();
        let old = json!({"id":"v1","revision":1,"baseRevision":0,"conflict":false,
            "savedAt":"2026-10-17T00:00:00.000Z","status":"submitted",
            "submission":{"kind":"run","id":"original-run"},"value":{"title":"saved on laptop"}});
        let latest = json!({"id":"v2","revision":2,"baseRevision":0,"conflict":true,
            "savedAt":"2026-10-18T00:00:00.000Z","value":{"title":"saved on phone"}});
        let current = json!({"id":"draft-one","scope":{"kind":"problem","draftKey":"problem-one"},
            "revision":2,"versions":[old,latest],"requests":{"request-one":{"versionId":"v1"}}});
        write_record(&drafts(root, alice.owner).join("draft-one.json"), &current).unwrap();

        let list = read(&alice, &url("kind=problem"), None).unwrap();
        let project = &list["items"][0];
        assert_eq!(list["account"], true);
        assert_eq!(project["versions"][0]["id"], "v2");
        assert_eq!(rows(&project["versions"]).len(), 1);
        assert!(project["versions"][0].get("value").is_none());
        assert!(project.get("requests").is_none());
        assert_eq!(project["scope"]["owner"], alice.researcher);
        let archived = read(&alice, &url("status=archived"), None).unwrap();
        assert_eq!(
            archived["items"][0]["versions"][0]["submission"]["id"],
            "original-run"
        );

        let detail = read(&alice, &url("version=v1"), Some("draft-one")).unwrap();
        assert_eq!(detail["item"]["version"], old);
        assert_eq!(detail["item"]["conflict"], false);
        assert_eq!(
            read(&alice, &url(""), Some("draft-one")).unwrap()["item"]["version"],
            latest
        );
        assert_eq!(detail["item"]["draft"]["versions"][0]["id"], "v2");
        assert!(matches!(
            read(&alice, &url("version=missing"), Some("draft-one")),
            Err(ReadError::Http(404, _))
        ));
        assert!(matches!(
            read(&bob, &url(""), Some("draft-one")),
            Err(ReadError::Http(404, _))
        ));
        assert_eq!(
            read(&anonymous, &url(""), None).unwrap(),
            json!({"account":false,"items":[]})
        );
        assert!(matches!(
            read(&anonymous, &url(""), Some("draft-one")),
            Err(ReadError::Http(401, _))
        ));
    }

    #[test]
    fn candidate_restore_requires_its_frozen_snapshot_and_the_current_proof_grant() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let owner = "account:alice";
        let bob = Viewer::new(root, "account:bob").unwrap();
        let project_path = root.join("research/projects/fixture-project.json");
        let mut project = json!({"owner":owner,
            "project":{"id":"fixture-project","visibility":"members",
                "members":[{"researcherId":bob.researcher,"role":"collaborator"}]},
            "versions":[{"id":"statement-v1"}],
            "bindings":[{"runOwner":owner,"runId":"run-1","exposure":"members",
                "statementVersionId":"statement-v1","grants":{"proof":true}}]});
        write_record(&project_path, &project).unwrap();
        let run = root.join("owners").join(digest(owner)).join("runs/run-1");
        let base_source = json!({"taskId":"task","taskVersion":"v1","commit":"a".repeat(40),
            "source":"theorem sample : True := by trivial","file":"Submission.lean"});
        let frame = |sequence: u64, version: &str, sources: Vec<Value>| {
            json!({
                "webRunId":"run-1","sequence":sequence,"snapshot":{"stateDigest":digest(version)},
                "inspection":{"tasks":[{"id":"task","version":version}]},"checks":[],"sources":sources,
            })
        };
        let historical = frame(1, "v1", vec![base_source.clone()]);
        let old = run.join("observations/1.json");
        write_record(&old, &historical).unwrap();
        write_record(&run.join("observations/2.json"), &frame(2, "v2", vec![])).unwrap();
        write_record(
            &run.join("run.json"),
            &json!({"owner":owner,"run":{"id":"run-1"},"observationSequence":2}),
        )
        .unwrap();
        let saved = json!({"id":"draft-one","scope":{"kind":"candidate","projectId":"fixture-project",
            "runId":"run-1","statementVersionId":"statement-v1","taskId":"task","taskVersion":"v1",
            "commit":base_source["commit"]},"revision":1,
            "versions":[{"id":"draft-v1","revision":1,"conflict":false,"value":{
                "baseSource":base_source,"baseObservation":{"sequence":1,"stateDigest":digest("v1")},
                "text":"private candidate text"}}]});
        write_record(&drafts(root, bob.owner).join("draft-one.json"), &saved).unwrap();

        let detail = read(&bob, &url(""), Some("draft-one")).unwrap();
        assert_eq!(
            detail["item"]["version"]["value"]["baseSource"],
            base_source
        );
        assert_eq!(detail["item"]["draft"]["scope"]["taskVersion"], "v1");
        let mut changed = historical.clone();
        changed["sources"][0]["source"] = "different saved source".into();
        write_record(&old, &changed).unwrap();
        assert!(matches!(
            read(&bob, &url(""), Some("draft-one")),
            Err(ReadError::Http(409, _))
        ));
        write_record(&old, &historical).unwrap();
        project["bindings"][0]["grants"]["proof"] = false.into();
        write_record(&project_path, &project).unwrap();
        assert!(matches!(
            read(&bob, &url(""), Some("draft-one")),
            Err(ReadError::Http(403, _))
        ));
        assert_eq!(read(&bob, &url(""), None).unwrap()["items"], json!([]));
    }
}
