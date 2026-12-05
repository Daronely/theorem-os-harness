//! Research briefs and saved problem pages use the workspace's current read grants.
mod run_state;

use super::{
    ReadError, Value, collaboration_writes, digest,
    history::{self, Run, Workspace, evidence},
    json, participants, people, record, rows,
    search::run_href,
    usage,
    view::{Project, Viewer, query_param},
    write,
};
use crate::{conversations, record_file::write_record, research_assets::reads as assets, run_list};
use serde_json::Map;
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::{Url, form_urlencoded};

const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
const RUN_MISSING: ReadError = ReadError::Http(404, "运行不存在或不属于当前会话。");
pub(super) const PERSONAL_MEMBER_REQUIRED: ReadError =
    ReadError::Http(403, "只有当前项目成员可以保存个人题目整理。");

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn href<'a>(page: &str, params: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs(params)
        .finish();
    format!("{page}?{query}")
}
fn optional(object: &mut Value, field: &str, source: Option<&Value>) {
    if let Some(value) = source {
        object[field] = value.clone();
    }
}
fn accepted(run: &Value) -> bool {
    run["status"] == "completed" && run["result"]["status"] == "evaluated_passed"
}
fn status(run: &Value) -> &Value {
    run["result"]
        .get("status")
        .filter(|value| !value.is_null())
        .unwrap_or(&run["status"])
}
fn point(observation: &Value) -> Value {
    json!({"sequence":observation["sequence"],"stateDigest":observation["snapshot"]["stateDigest"]})
}
fn entry_paths(path: &Path) -> Result<Vec<PathBuf>, ReadError> {
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    Ok(paths)
}

fn looks_like_digest(name: &str) -> bool {
    name.len() == 64
        && name
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn resolve(viewer: &Viewer, id: &str, project: Option<&Project>) -> Result<Run, ReadError> {
    let Some(project) = project else {
        let value = run_list::read_owned(viewer.root, viewer.owner, id)?.ok_or(RUN_MISSING)?;
        return Ok(Run {
            owner: viewer.owner.into(),
            project: None,
            value,
        });
    };
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|item| item["runId"] == id)
        .ok_or(BINDING_MISSING)?;
    let owner = binding["runOwner"].as_str().ok_or(BINDING_MISSING)?;
    let access = project.access(viewer);
    if owner != viewer.owner && !access.member && binding["exposure"] != "public" {
        return Err(BINDING_MISSING);
    }
    let value = run_list::read_owned(viewer.root, owner, id)?.ok_or(BINDING_MISSING)?;
    if owner != viewer.owner && !access.member {
        return Err(ReadError::Http(403, "研究简报仅向有权查看运行的成员提供。"));
    }
    Ok(Run {
        owner: owner.into(),
        project: (owner != viewer.owner).then(|| text(&project.0["project"]["id"]).to_owned()),
        value,
    })
}

fn attempt(run: &Run) -> Value {
    let value = &run.value;
    let frame = &value["observation"];
    let mut result = json!({
        "id": value["id"],"title":value["title"],"status":status(value),"accepted":accepted(value),
        "createdAt":value["createdAt"],"href":run_href(run,None),"sourceDigest":digest(text(&value["source"])),
        "failedChecks":rows(&frame["checks"]).iter().filter(|check| check["record"]["passed"] == false).count(),
        "tasks":rows(&frame["inspection"]["tasks"]).len(),
    });
    optional(&mut result, "failure", value["failure"].get("kind"));
    result
}

pub(super) fn proof_group<'a>(ledger: &'a Value, run_id: &str) -> Option<&'a Value> {
    let proof_entry = format!("proof:{run_id}");
    rows(&ledger["groups"]).iter().find(|group| {
        rows(&group["entries"])
            .iter()
            .any(|entry| entry["id"] == proof_entry)
    })
}

pub(super) fn attempt_ids<'a>(group: Option<&'a Value>, run_id: &'a str) -> HashSet<&'a str> {
    group.map_or_else(
        || HashSet::from([run_id]),
        |group| {
            rows(&group["entries"])
                .iter()
                .filter(|entry| entry["stage"] == "proof")
                .filter_map(|entry| text(&entry["id"]).strip_prefix("proof:"))
                .collect()
        },
    )
}

fn outcomes(
    viewer: &Viewer,
    url: &Url,
    run: &Run,
    run_ids: &HashSet<&str>,
    run_dir: &Path,
) -> Result<Vec<Value>, ReadError> {
    let mut output = Vec::new();
    let id = text(&run.value["id"]);
    let owned = viewer.owner == run.owner;
    if accepted(&run.value) && owned {
        output.push(json!({
            "title":"Lean","href":format!("{}&view=source", run_href(run, None)),
            "detail":digest(text(&run.value["result"]["proof"])),
        }));
    }
    let mut unfiltered = url.clone();
    unfiltered.set_query(None);
    let visible = assets::list(viewer.root, viewer.owner, &unfiltered)?;
    for asset in rows(&visible["items"]) {
        let release = &asset["release"];
        let source = &release["mathematics"]["source"];
        if source["kind"] != "run" || !run_ids.contains(text(&source["runId"])) {
            continue;
        }
        output.push(json!({
            "title":asset["name"],
            "href":href("library.html",[("entry",text(&asset["id"])),("version",text(&release["version"]))]),
            "detail":format!("{} · {}",text(&release["version"]),text(&release["digest"])),
        }));
    }
    if owned {
        for path in entry_paths(&run_dir.join("explanations"))? {
            if !path
                .file_name()
                .and_then(|part| part.to_str())
                .is_some_and(looks_like_digest)
            {
                continue;
            }
            let Some(explanation) = record(&path.join("record.json"))? else {
                continue;
            };
            if explanation["status"] == "approved" {
                let target = text(&explanation["target"]);
                let language = text(&explanation["language"]);
                output.push(json!({
                    "title":target,"href":href("explain.html",[("run",id),("target",target),("lang",language)]),
                    "detail":format!("{language} · {}",text(&explanation["id"])),
                }));
            }
        }
    }
    Ok(output)
}

pub(super) fn observation_details(
    frame: &Value,
    checks: &[Value],
    task_href: impl Fn(&Value) -> String,
) -> Map<String, Value> {
    let inspection = &frame["inspection"];
    let tasks = rows(&inspection["tasks"])
        .iter()
        .map(|task| evidence::task_with_checks(task, frame, checks, &task_href))
        .collect::<Vec<_>>();
    let routes = rows(&frame["plan"]["proofRoutes"])
        .iter()
        .map(|route| {
            json!({
                "id":route["id"],"prerequisites":rows(&route["prerequisiteTaskIds"]),
                "closingTaskId":route["closingTaskId"],"targetTaskId":route["targetTaskId"],
            })
        })
        .collect::<Vec<_>>();
    let blockers = rows(&inspection["mathematics"]["snapshot"]["blockers"]).iter().filter(|blocker|
        rows(&inspection["tasks"]).iter().any(|task| task["id"] == blocker["taskId"] && task["version"] == blocker["taskDigest"]))
        .map(|blocker| json!({
            "id":blocker["id"],"taskId":blocker["taskId"],"taskVersion":blocker["taskDigest"],
            "mechanism":blocker["mechanism"],"status":blocker["status"],"evidenceRefs":rows(&blocker["evidenceRefs"]),
        })).collect::<Vec<_>>();
    let check_summary = checks
        .iter()
        .map(|check| {
            let mut summary = json!({"id":check["id"],"passed":check["record"]["passed"] == true});
            optional(&mut summary, "taskId", check.get("taskId"));
            optional(&mut summary, "version", check.get("taskVersion"));
            summary
        })
        .collect::<Vec<_>>();
    Map::from_iter([
        ("tasks".into(), tasks.into()),
        ("routes".into(), routes.into()),
        ("blockers".into(), blockers.into()),
        ("acceptance".into(), json!({"checks":check_summary})),
    ])
}

fn make_brief(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    workspace: &Workspace,
    run: &Run,
    project: &Value,
) -> Result<Value, ReadError> {
    let value = &run.value;
    let run_id = text(&value["id"]);
    let frame = &value["observation"];
    let inspection = &frame["inspection"];
    let run_dir = viewer
        .root
        .join("owners")
        .join(digest(&run.owner))
        .join("runs")
        .join(run_id);
    let frames = history::observations(viewer.root, &run.owner, value)?;
    let mut commands = Vec::new();
    for path in entry_paths(&run_dir.join("commands"))? {
        if path
            .file_stem()
            .and_then(|part| part.to_str())
            .is_some_and(looks_like_digest)
            && path.extension().is_some_and(|ext| ext == "json")
            && let Some(command) = record(&path)?
        {
            commands.push(command);
        }
    }
    let ledger = usage::read(viewer, conversations)?;
    let group = proof_group(&ledger, run_id);
    let run_ids = attempt_ids(group, run_id);
    let mut attempts = workspace
        .runs
        .iter()
        .filter(|run| run_ids.contains(text(&run.value["id"])))
        .collect::<Vec<_>>();
    attempts.sort_by(|a, b| text(&a.value["createdAt"]).cmp(text(&b.value["createdAt"])));
    let attempts = attempts.into_iter().map(attempt).collect::<Vec<_>>();
    let mut check_map = Map::new();
    for check in frames
        .iter()
        .chain(frame.is_object().then_some(frame))
        .flat_map(|frame| rows(&frame["checks"]))
    {
        check_map.insert(text(&check["id"]).to_owned(), check.clone());
    }
    let checks = check_map.into_values().collect::<Vec<_>>();
    let mut decision_frames = std::collections::HashMap::new();
    let mut ordered = Vec::new();
    for frame in frames
        .iter()
        .chain(
            commands
                .iter()
                .filter_map(|command| command.get("observation")),
        )
        .chain(frame.is_object().then_some(frame))
        .filter(|frame| frame["webRunId"] == run_id)
    {
        let key = (
            frame["sequence"].as_u64(),
            text(&frame["snapshot"]["stateDigest"]),
        );
        let index = *decision_frames.entry(key).or_insert(ordered.len());
        if index == ordered.len() {
            ordered.push(frame);
        } else {
            ordered[index] = frame;
        }
    }
    ordered.sort_by_key(|frame| frame["sequence"].as_u64());
    let task_href = |task: &Value| {
        run_href(
            run,
            Some((
                text(&task["id"]),
                text(&task["version"]),
                text(&task["commit"]),
            )),
        )
    };
    let decisions =
        evidence::brief_decisions(&ordered, &commands, project, &value["id"], task_href)
            .into_values()
            .collect::<Vec<_>>();
    let observation = observation_details(frame, &checks, task_href);
    let frozen = &value["formalization"];
    let mut brief = json!({
        "schema":"theorem-os.research-brief.v1",
        "generatedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true),
        "title": project.get("title").filter(|title| !title.is_null()).unwrap_or(&value["title"]),
        "statement": frozen.get("original").filter(|statement| !statement.is_null()).or(inspection["problem"].get("statement"))
            .filter(|statement| !statement.is_null()).unwrap_or(&value["task"]),
        "leanStatement":value["source"],"sourceDigest":digest(text(&value["source"])),
        "environment":value["environment"],"selectedRunId":run_id,"runHref":run_href(run,None),
        "accepted":accepted(value),"status":status(value),"attempts":attempts,
        "decisions":decisions,
        "outcomes":outcomes(viewer,url,run,&run_ids,&run_dir)?,
        "usage":group.map_or_else(|| json!({"knownTokens":0,"missingEntries":1,"entries":[]}), |group|
            json!({"knownTokens":group["knownTokens"],"missingEntries":group["missingEntries"],"entries":group["entries"]})),
    });
    for (field, value) in observation {
        brief[field] = value;
    }
    brief["acceptance"]["status"] = value["result"]
        .get("status")
        .filter(|status| !status.is_null())
        .cloned()
        .unwrap_or_else(|| json!("not-assessed"));
    optional(
        &mut brief,
        "environmentDigest",
        inspection["configuration"].get("environmentDigest"),
    );
    if frozen.is_object() {
        let mut formalization = json!({"id":frozen["id"]});
        optional(
            &mut formalization,
            "confirmation",
            frozen.get("confirmation"),
        );
        optional(
            &mut formalization,
            "reviewMode",
            frozen
                .get("reviewMode")
                .filter(|mode| !text(mode).is_empty()),
        );
        optional(
            &mut formalization,
            "evidenceDigest",
            frozen.get("evidenceSha256"),
        );
        brief["formalization"] = formalization;
    }
    let saved = &value["initialPlanApproval"]["receipt"];
    let approval = if saved.is_object() {
        saved
    } else {
        &inspection["planApproval"]
    };
    if approval.is_object() {
        let mut binding = json!({"status":approval["status"]});
        optional(
            &mut binding,
            "planVersion",
            saved
                .get("approvedVersion")
                .or_else(|| approval.get("planVersion")),
        );
        brief["planApproval"] = binding;
    }
    Ok(brief)
}

pub(super) fn statement_key(run: &Value) -> String {
    let frozen = &run["formalization"];
    let formalization = if frozen.is_object() {
        json!([frozen["id"], frozen["evidenceSha256"]])
    } else {
        run["formalizationId"].clone()
    };
    digest(&json!([run["environment"], run["source"], formalization]).to_string())
}
fn evidence_digest(brief: &Value) -> String {
    let mut evidence = brief.as_object().unwrap().clone();
    for field in ["generatedAt", "usage", "attempts", "outcomes"] {
        evidence.shift_remove(field);
    }
    digest(&canonical_json(&Value::Object(evidence)))
}

fn stage_visible(viewer: &Viewer, stage: &Value) -> bool {
    let project = match stage["projectId"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => match Project::read(viewer, id) {
            Ok(project) => Some(project),
            Err(_) => return false,
        },
        None => None,
    };
    let selected = text(&stage["snapshot"]["selectedRunId"]);
    resolve(viewer, selected, project.as_ref()).is_ok()
        && rows(&stage["snapshot"]["attempts"]).iter().all(|attempt| {
            let id = text(&attempt["id"]);
            id == selected
                || resolve(viewer, id, project.as_ref()).is_ok()
                || (project.is_some() && resolve(viewer, id, None).is_ok())
        })
}

fn problem(
    viewer: &Viewer,
    store: &conversations::Store,
    run: &Run,
    workspace: &Workspace,
    project: Option<&(Project, Value)>,
    brief: Value,
) -> Result<Value, ReadError> {
    let (stored_project, detail) = project.map_or((None, &Value::Null), |(stored, detail)| {
        (Some(stored), detail)
    });
    let project_id = text(&detail["id"]);
    let run_id = text(&run.value["id"]);
    let key = stage_key(run, project);
    let ids = rows(&brief["attempts"])
        .iter()
        .map(|attempt| text(&attempt["id"]))
        .collect::<HashSet<_>>();
    let stages = stored_stages(viewer, workspace, &brief, &key)?
        .into_iter()
        .filter(|stage| stage_visible(viewer, stage))
        .collect::<Vec<_>>();
    let mut related = store.saved_conversations(viewer.owner)?.into_iter().filter(|chat| ids.contains(text(&chat["runId"]))).map(|chat| {
        let id = text(&chat["id"]);
        let messages = rows(&chat["messages"]).iter().map(|item| json!({
            "id":item["id"],"role":item["role"],"text":item["text"],"createdAt":item["createdAt"],
            "href":href("./",[("chat",id),("message",text(&item["id"]))]),
        })).collect::<Vec<_>>();
        json!({"id":id,"title":chat["title"],"runId":chat["runId"],"updatedAt":chat["updatedAt"],"href":href("./",[("chat",id)]),"messages":messages})
    }).collect::<Vec<_>>();
    related.sort_by(|left, right| text(&right["updatedAt"]).cmp(text(&left["updatedAt"])));
    let state = run_state::read(
        &run.value,
        text(&brief["runHref"]),
        workspace
            .runs
            .iter()
            .any(|item| item.owner == viewer.owner && item.value["id"] == run_id),
    );
    let digest = evidence_digest(&brief);
    let mut output = json!({"key":key,"evidenceDigest":digest,"brief":brief,"runState":state,"conversations":related,"stages":stages});
    if run.value["observation"].is_object() {
        output["observationRef"] = point(&run.value["observation"]);
    }
    if let Some(project) = stored_project {
        output["project"] = detail.clone();
        if detail["permissions"]["member"] == true {
            output["collaboration"] = participants::collaboration(project, viewer, project_id)?;
        }
    }
    Ok(output)
}

struct Located<'a> {
    project: Option<&'a (Project, Value)>,
    detail: &'a Value,
}

fn locate<'a>(
    workspace: &'a Workspace,
    explicit: Option<&str>,
    id: &str,
    problem_page: bool,
) -> Result<Located<'a>, ReadError> {
    let explicit = explicit.filter(|id| !id.is_empty());
    let bound = workspace.projects.iter().find(|(_, detail)| {
        detail["permissions"]["member"] == true
            && rows(&detail["runs"])
                .iter()
                .any(|binding| binding["runId"] == id)
    });
    let selected = if let Some(project_id) = explicit {
        Some(
            workspace
                .projects
                .iter()
                .find(|(_, detail)| detail["id"] == project_id)
                .ok_or(super::MISSING)?,
        )
    } else if problem_page {
        bound
    } else {
        None
    };
    let detail = selected
        .or(bound)
        .map_or(&Value::Null, |(_, detail)| detail);
    Ok(Located {
        project: selected,
        detail,
    })
}

pub(super) fn personal_problem_identity(
    viewer: &Viewer,
    workspace: &Workspace,
    run_id: &str,
    project_id: Option<&str>,
) -> Result<(String, Option<String>), ReadError> {
    let Located { project, detail } = locate(workspace, project_id, run_id, true)?;
    let run = resolve(viewer, run_id, project.map(|(project, _)| project))?;
    if project.is_some() && detail["permissions"]["member"] != true {
        return Err(PERSONAL_MEMBER_REQUIRED);
    }
    Ok((
        stage_key(&run, project),
        project.map(|(_, detail)| text(&detail["id"]).to_owned()),
    ))
}

pub(super) fn read(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    id: &str,
    problem_page: bool,
) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let workspace = Workspace::read(viewer)?;
    let Located {
        project: selected,
        detail,
    } = locate(
        &workspace,
        query_param(url, "project").as_deref(),
        id,
        problem_page,
    )?;
    let run = resolve(viewer, id, selected.map(|(project, _)| project))?;
    let brief = make_brief(viewer, conversations, url, &workspace, &run, detail)?;
    if problem_page {
        problem(viewer, conversations, &run, &workspace, selected, brief)
    } else {
        Ok(brief)
    }
}

pub(super) fn budget_context(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    id: &str,
) -> Result<(String, bool, Value), ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    let workspace = Workspace::read(viewer)?;
    let Located { project, detail } =
        locate(&workspace, query_param(url, "project").as_deref(), id, true)?;
    let run = resolve(viewer, id, project.map(|(project, _)| project))?;
    let key = stage_key(&run, project);
    let brief = make_brief(viewer, conversations, url, &workspace, &run, detail)?;
    Ok((key, project.is_some(), brief))
}

fn stages_dir(viewer: &Viewer) -> PathBuf {
    viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("stage-conclusions")
}

fn stage_key(run: &Run, project: Option<&(Project, Value)>) -> String {
    project.map_or_else(
        || statement_key(&run.value),
        |(_, detail)| digest(&format!("project:{}", text(&detail["id"]))),
    )
}

fn stored_stages(
    viewer: &Viewer,
    workspace: &Workspace,
    brief: &Value,
    key: &str,
) -> Result<Vec<Value>, ReadError> {
    let mut keys = vec![key.to_owned()];
    // Retain the viewer's original stage conclusions when a personal run is attached to a project.
    for attempt in rows(&brief["attempts"]) {
        if let Some(owned) = workspace
            .runs
            .iter()
            .find(|run| run.owner == viewer.owner && run.value["id"] == attempt["id"])
        {
            let key = statement_key(&owned.value);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    let dir = stages_dir(viewer);
    let mut stages = Map::new();
    for key in keys {
        if let Some(saved) = record(&dir.join(format!("{key}.json")))? {
            for stage in rows(&saved) {
                stages.insert(text(&stage["id"]).to_owned(), stage.clone());
            }
        }
    }
    let mut stages = stages.into_values().collect::<Vec<_>>();
    stages.sort_by(|left, right| text(&left["createdAt"]).cmp(text(&right["createdAt"])));
    Ok(stages)
}

const INVALID_STAGE: ReadError = ReadError::Http(400, "请填写阶段名称、结论和有效的研究证据。");

fn stage_input(input: &Value) -> Result<Value, ReadError> {
    let mut checked = Map::new();
    for (key, min, max, trim) in [
        ("requestId", 1, 200, false),
        ("evidenceDigest", 64, 64, false),
        ("title", 1, 200, true),
        ("conclusion", 1, 8000, true),
        ("boundaries", 0, 8000, true),
        ("unresolved", 0, 8000, true),
        ("next", 0, 8000, true),
    ] {
        let mut value = input[key].as_str().ok_or(INVALID_STAGE)?;
        if trim {
            value = value.trim_matches(whitespace);
        }
        if !(min..=max).contains(&value.encode_utf16().count()) {
            return Err(INVALID_STAGE);
        }
        if key == "evidenceDigest" && !looks_like_digest(value) {
            return Err(INVALID_STAGE);
        }
        checked.insert(key.into(), value.into());
    }
    // The old stage schema strips extra fields.
    Ok(Value::Object(checked))
}

pub(super) fn save_stage(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    id: &str,
    input: Value,
) -> Result<Value, ReadError> {
    let mut stage = stage_input(&input)?;
    let workspace = Workspace::read(viewer)?;
    let Located {
        project: selected,
        detail,
    } = locate(&workspace, query_param(url, "project").as_deref(), id, true)?;
    let run = resolve(viewer, id, selected.map(|(project, _)| project))?;
    let key = stage_key(&run, selected);
    let brief = make_brief(viewer, conversations, url, &workspace, &run, detail)?;
    if let Some(previous) = stored_stages(viewer, &workspace, &brief, &key)?
        .into_iter()
        .find(|saved| saved["requestId"] == stage["requestId"])
    {
        if !stage_visible(viewer, &previous) {
            return Err(ReadError::Http(404, "研究记录不存在。"));
        }
        if previous["snapshot"]["selectedRunId"] != id
            || [
                "title",
                "conclusion",
                "boundaries",
                "unresolved",
                "next",
                "evidenceDigest",
            ]
            .iter()
            .any(|field| previous[*field] != stage[*field])
        {
            return Err(ReadError::Http(409, "此提交已用于另一份阶段结论。"));
        }
        return Ok(previous);
    }
    if stage["evidenceDigest"] != evidence_digest(&brief) {
        return Err(ReadError::Http(
            409,
            "研究已有变化，请核对最新路线和检查记录后再定稿。",
        ));
    }
    let profile = people::profile(viewer, &viewer.researcher)?;
    let author = profile["displayName"]
        .as_str()
        .filter(|name| !name.is_empty())
        .unwrap_or("Researcher");
    stage["id"] = write::random_id()?.into();
    stage["createdAt"] = write::now().into();
    stage["author"] = json!({"id":profile["id"], "displayName":author});
    stage["snapshot"] = brief;
    if selected.is_some() {
        stage["projectId"] = detail["id"].clone();
    }
    let path = stages_dir(viewer).join(format!("{key}.json"));
    let saved = record(&path)?.unwrap_or_else(|| json!([]));
    let mut stages = saved
        .as_array()
        .ok_or_else(|| ReadError::Invalid("invalid stage conclusions".into()))?
        .clone();
    stages.push(stage.clone());
    write_record(&path, &stages)?;
    Ok(stage)
}

pub(super) fn reference_stage(
    viewer: &Viewer,
    conversations: &conversations::Store,
    mut url: Url,
    run_id: &str,
    stage_id: &str,
    input: Value,
) -> Result<(u16, Value), ReadError> {
    const INVALID_REFERENCE: ReadError = ReadError::Http(400, "请选择项目并填写有效的议题内容。");
    let fields = input.as_object().ok_or(INVALID_REFERENCE)?;
    let required_id = |key: &str| {
        input[key]
            .as_str()
            .filter(|value| super::id(value))
            .ok_or(INVALID_REFERENCE)
    };
    let project_id = required_id("projectId")?;
    let request_id = required_id("requestId")?;
    let optional_text = |key: &str, max: usize| {
        fields
            .get(key)
            .map(|value| {
                value
                    .as_str()
                    .map(|value| value.trim_matches(whitespace))
                    .filter(|value| !value.is_empty() && value.encode_utf16().count() <= max)
                    .ok_or(INVALID_REFERENCE)
            })
            .transpose()
    };
    if fields
        .keys()
        .any(|key| !matches!(key.as_str(), "requestId" | "projectId" | "title" | "text"))
    {
        return Err(INVALID_REFERENCE);
    }
    let title = optional_text("title", 200)?;
    let comment = optional_text("text", 4000)?;
    url.query_pairs_mut()
        .clear()
        .append_pair("project", project_id);
    let workspace = Workspace::read(viewer)?;
    let Located { project, detail } = locate(&workspace, Some(project_id), run_id, true)?;
    let run = resolve(viewer, run_id, project.map(|(project, _)| project))?;
    if detail["permissions"]["edit"] != true {
        return Err(ReadError::Http(403, "没有修改权限。"));
    }
    let brief = make_brief(viewer, conversations, &url, &workspace, &run, detail)?;
    let stage = stored_stages(viewer, &workspace, &brief, &stage_key(&run, project))?
        .into_iter()
        .find(|stage| stage["id"] == stage_id && stage["snapshot"]["selectedRunId"] == run_id)
        .filter(|stage| stage_visible(viewer, stage))
        .ok_or(ReadError::Http(404, "阶段结论不存在。"))?;
    let binding = rows(&detail["runs"])
        .iter()
        .find(|binding| binding["runId"] == run_id && binding["permissions"]["read"] == true)
        .ok_or(ReadError::Http(404, "研究记录不存在。"))?;

    let route = [("project", project_id), ("run", run_id), ("tab", "route")];
    let link_tasks = |tasks: &mut Value| {
        if let Some(tasks) = tasks.as_array_mut() {
            for task in tasks {
                let mut params = route.to_vec();
                params.extend([
                    ("task", text(&task["id"])),
                    ("taskVersion", text(&task["version"])),
                ]);
                if let Some(commit) = task["commit"].as_str().filter(|value| !value.is_empty()) {
                    params.push(("commit", commit));
                }
                task["href"] = href("problem.html", params).into();
            }
        }
    };
    let mut snapshot = stage["snapshot"].clone();
    snapshot["runHref"] = href("problem.html", route).into();
    link_tasks(&mut snapshot["tasks"]);
    if let Some(decisions) = snapshot["decisions"].as_array_mut() {
        for decision in decisions {
            for field in ["before", "after"] {
                if let Some(evidence) = decision.get_mut(field).filter(|value| value.is_object()) {
                    link_tasks(&mut evidence["tasks"]);
                }
            }
        }
    }
    snapshot["attempts"] = json!([]);
    snapshot["outcomes"] = json!([]);
    snapshot["usage"] = json!({"knownTokens":0,"missingEntries":0,"entries":[]});
    let author = stage
        .get("author")
        .filter(|author| !author.is_null())
        .cloned()
        .unwrap_or_else(|| json!({"id":viewer.researcher,"displayName":"Researcher"}));
    let reference = json!({
        "stageId":stage["id"],"author":author,"createdAt":stage["createdAt"],"title":stage["title"],
        "conclusion":stage["conclusion"],"boundaries":stage["boundaries"],"unresolved":stage["unresolved"],
        "next":stage["next"],"evidenceDigest":stage["evidenceDigest"],"snapshot":snapshot,
    });
    collaboration_writes::create_stage_issue(
        viewer,
        project_id,
        json!({
            "requestId":request_id,"expectedRevision":detail["revision"],
            "title":title.unwrap_or_else(|| text(&stage["title"])),
            "text":comment.unwrap_or("请基于这份阶段结论讨论下一步。"),
            "statementVersionId":binding["statementVersionId"],
        }),
        reference,
    )
}
