//! Read a bound run using the project's permissions and the author's command IDs.
use super::{
    ReadError, Value, digest, feedback_observation, id, json, project_file, record, rows,
    view::{Project, Viewer, query_param},
};
use crate::{
    record_file::{page, write_record},
    run_list, run_observations, run_reads, run_shares,
};
use std::collections::HashMap;
use url::Url;

const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");

pub(super) fn project_detail(viewer: &Viewer, project_id: &str) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    if project.access(viewer).member {
        let bindings = rows(&project.0["bindings"]).to_vec();
        for binding in bindings {
            if let (Some(owner), Some(run_id)) =
                (binding["runOwner"].as_str(), binding["runId"].as_str())
                && let Some(run) = run_list::read_owned(viewer.root, owner, run_id)?
                && feedback_observation::refresh(
                    &mut project,
                    &Viewer::new(viewer.root, owner)?,
                    &run,
                )?
            {
                write_record(&project_file(viewer.root, project_id)?, &project.0)?;
            }
        }
    }
    project.detail(viewer)
}

pub(crate) enum Route {
    Run,
    Observation,
    Source(String),
    Check(String),
    Command(String),
    Guidance(String),
    Events,
    Actions,
}

impl Route {
    pub(super) fn parse(parts: &[&str]) -> Option<Self> {
        match parts {
            [] | [""] => Some(Self::Run),
            ["observation"] => Some(Self::Observation),
            ["tasks", task, "source"] if !task.is_empty() => Some(Self::Source((*task).into())),
            ["checks", check] if !check.is_empty() => Some(Self::Check((*check).into())),
            ["commands", command] if !command.is_empty() => Some(Self::Command((*command).into())),
            ["guidance", guidance] if !guidance.is_empty() => {
                Some(Self::Guidance((*guidance).into()))
            }
            ["events"] => Some(Self::Events),
            ["actions"] => Some(Self::Actions),
            _ => None,
        }
    }
}

fn alias(value: &mut Value, key: &str, aliases: &HashMap<&str, &str>) {
    if let Some(field) = value.get_mut(key)
        && let Some(alias) = field.as_str().and_then(|id| aliases.get(id))
    {
        *field = (*alias).into();
    }
}

fn alias_guidance(value: &mut Value, aliases: &HashMap<&str, &str>) {
    alias(value, "id", aliases);
    if let Some(decision) = value.get_mut("decision") {
        alias(decision, "guidanceId", aliases);
    }
}

fn alias_observation(value: &mut Value, aliases: &HashMap<&str, &str>) {
    if let Some(guidance) = value.get_mut("guidance").and_then(Value::as_array_mut) {
        for item in guidance {
            alias_guidance(item, aliases);
        }
    }
    if let Some(inspection) = value.get_mut("inspection") {
        if let Some(edits) = inspection.get_mut("edits").and_then(Value::as_array_mut) {
            for edit in edits {
                alias(edit, "id", aliases);
            }
        }
        if let Some(approval) = inspection.get_mut("planApproval") {
            alias(approval, "approvedId", aliases);
            if let Some(rejections) = approval.get_mut("rejections").and_then(Value::as_array_mut) {
                for rejection in rejections {
                    alias(rejection, "id", aliases);
                }
            }
        }
    }
}

pub(super) fn alias_command(receipt: &mut Value, aliases: &HashMap<&str, &str>) {
    alias(receipt, "id", aliases);
    if let Some(guidance) = receipt.get_mut("guidance") {
        alias_guidance(guidance, aliases);
    }
    if let Some(edit) = receipt.get_mut("edit") {
        alias(edit, "id", aliases);
    }
    if let Some(observation) = receipt.get_mut("observation") {
        alias_observation(observation, aliases);
    }
}

fn after(url: &Url) -> Result<u64, ReadError> {
    let mut after = 0;
    for name in ["offset", "limit", "after"] {
        if let Some(value) = query_param(url, name) {
            if value.is_empty()
                || value.len() > 9
                || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(ReadError::Http(400, "分页参数无效。"));
            }
            if name == "after" {
                after = value.parse().unwrap();
            }
        }
    }
    Ok(after)
}

pub(super) fn read(
    viewer: &Viewer,
    url: &Url,
    project_id: &str,
    run_id: &str,
    route: Route,
) -> Result<Value, ReadError> {
    let mut project = Project::read(viewer, project_id)?;
    let access = project.access(viewer);
    let binding = rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
        .ok_or(BINDING_MISSING)?;
    let owner = binding["runOwner"]
        .as_str()
        .ok_or(BINDING_MISSING)?
        .to_owned();
    let member = access.member || viewer.owner == owner;
    if !id(run_id) || (!member && binding["exposure"] != "public") {
        return Err(BINDING_MISSING);
    }
    let mut run = run_list::read_owned(viewer.root, &owner, run_id)?.ok_or(BINDING_MISSING)?;
    if !member {
        if !matches!(route, Route::Run | Route::Observation) {
            return Err(ReadError::Http(403, "公开访问只提供已分享的研究结果。"));
        }
        return Ok(json!({
            "observation":null,"share":run_shares::project_snapshot(&run)?,
            "summary":{"id":run["id"],"title":run["title"],"status":run["status"]},
        }));
    }
    if feedback_observation::refresh(&mut project, &Viewer::new(viewer.root, &owner)?, &run)? {
        write_record(&project_file(viewer.root, project_id)?, &project.0)?;
    }
    let run_dir = viewer
        .root
        .join("owners")
        .join(digest(&owner))
        .join("runs")
        .join(run_id);
    match route {
        Route::Events => {
            let (events, first, last) = page(&run_dir.join("events"), after(url)?, 200)?;
            Ok(json!({
                "events":events,"firstSequence":first,"lastSequence":last,
                "droppedBefore":(first > 1).then_some(first),
            }))
        }
        Route::Actions => {
            let (actions, _, _) = page(&run_dir.join("actions"), after(url)?, 200)?;
            Ok(json!({"actions":actions}))
        }
        Route::Source(task) => {
            let frames = run_observations::observations(&run_dir, None)?;
            let version = query_param(url, "version");
            let commit = query_param(url, "commit");
            let source = run_observations::task_source(
                &frames,
                &task,
                version.as_deref(),
                commit.as_deref(),
            )
            .ok_or(ReadError::Http(404, "源码未保存。"))?;
            Ok(json!({"source":source}))
        }
        Route::Check(check) => {
            let frames = run_observations::observations(&run_dir, None)?;
            let receipt = frames
                .iter()
                .rev()
                .find_map(|frame| run_reads::by_id(&frame["checks"], &check))
                .ok_or(ReadError::Http(404, "回执未保存。"))?;
            Ok(json!({"check":receipt}))
        }
        route => {
            let detail = project.detail(viewer)?;
            let own_feedback = rows(&detail["feedback"])
                .iter()
                .filter(|feedback| feedback["author"]["id"] == viewer.researcher);
            let aliases = own_feedback
                .clone()
                .filter_map(|feedback| {
                    Some((feedback["id"].as_str()?, feedback["requestId"].as_str()?))
                })
                .collect::<HashMap<_, _>>();
            match route {
                Route::Run | Route::Observation => {
                    if let Some(fields) = run.as_object_mut() {
                        for field in [
                            "researchConfiguration",
                            "continueFrom",
                            "knowledgeDigest",
                            "archives",
                            "knowledgeCatalogDigest",
                            "formalizationId",
                            "budgetOrigin",
                            "libraryProposalOrigin",
                        ] {
                            fields.shift_remove(field);
                        }
                    }
                    if let Some(observation) = run.get_mut("observation") {
                        alias_observation(observation, &aliases);
                    }
                    if matches!(route, Route::Observation) {
                        Ok(json!({"observation":run["observation"],"run":run}))
                    } else {
                        Ok(json!({"run":run}))
                    }
                }
                Route::Command(ref requested) | Route::Guidance(ref requested) => {
                    let command_id = own_feedback
                        .filter(|feedback| feedback["target"]["runId"] == run_id)
                        .find(|feedback| feedback["requestId"] == requested.as_str())
                        .and_then(|feedback| feedback["id"].as_str())
                        .unwrap_or(requested);
                    let saved = record(
                        &run_dir
                            .join("commands")
                            .join(format!("{}.json", digest(command_id))),
                    )?;
                    if matches!(route, Route::Guidance(_)) {
                        let mut guidance =
                            run_reads::by_id(&run["observation"]["guidance"], command_id)
                                .or_else(|| saved.as_ref()?.get("guidance"))
                                .cloned()
                                .ok_or(ReadError::Http(404, "指导不存在。"))?;
                        guidance["id"] = requested.as_str().into();
                        return Ok(json!({"guidance":guidance}));
                    }
                    let saved = saved.ok_or(ReadError::Http(404, "命令回执不存在。"))?;
                    let mut receipt = run_reads::receipt(&run, saved, command_id);
                    alias_command(&mut receipt, &aliases);
                    Ok(json!({"receipt":receipt}))
                }
                _ => unreachable!("evidence route handled above"),
            }
        }
    }
}
