//! Freeze a current public gap and the lemma contracts proposed in its original Git revision.
use super::{admission, arr, hash, task_version};
use crate::{io, knowledge::schema, packing::Git};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_solver::plan::{check_proposed_types, parse_proposed_tasks};

type Result<T> = std::result::Result<T, String>;
const STALE: &str = "auto_library_demand_not_current_public_gap";
fn proof_contract(task: &Value) -> String {
    let mut task = task.clone();
    if !admission::advisory(&task)
        && let Some(fields) = task.as_object_mut()
    {
        fields.shift_remove("objective");
        fields.shift_remove("revision");
    }
    task_version(&task)
}
fn proposals(state: &Value, parent: &Value, input: Option<&Value>) -> Result<Vec<Value>> {
    const INVALID: &str = "math_research_lemma_requests_invalid";
    let Some(input) = input else {
        return Ok(vec![]);
    };
    let parent_group = admission::group(parent);
    let proposed = input.as_array().ok_or(INVALID)?;
    if proposed.iter().any(|task| {
        task["kind"] != "lemma" || task.get("groupId").is_some_and(|id| id != parent_group)
    }) {
        return Err(INVALID.into());
    }
    let archive = &state["cooperation"];
    let ids = proposed
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect::<HashSet<_>>();
    let tasks = arr(&archive["tasks"])
        .iter()
        .map(|node| &node["task"])
        .collect::<Vec<_>>();
    let mut combined = tasks
        .iter()
        .filter(|task| !task["id"].as_str().is_some_and(|id| ids.contains(id)))
        .map(|t| (*t).clone())
        .collect::<Vec<_>>();
    for task in proposed {
        let mut task = task.clone();
        task["groupId"] = parent_group.into();
        combined.push(task);
    }
    let groups = arr(&archive["groups"])
        .iter()
        .map(|g| &g["group"])
        .collect::<Vec<_>>();
    let report = |error: Value| {
        format!(
            "{INVALID}: {}",
            error["error"].as_str().unwrap_or("invalid proof proposal")
        )
    };
    let plan = parse_proposed_tasks(
        &json!({"tasks":combined,"groups":groups}),
        &state["problem"],
    )
    .map_err(report)?;
    let requests = arr(&plan["tasks"])
        .iter()
        .filter(|task| task["id"].as_str().is_some_and(|id| ids.contains(id)))
        .cloned()
        .collect::<Vec<_>>();
    let previous = arr(&archive["deliveries"])
        .iter()
        .flat_map(|d| arr(&d["lemmaRequests"]))
        .collect::<Vec<_>>();
    check_proposed_types(&json!({"tasks":requests}), &json!({"tasks":previous})).map_err(report)?;
    for task in &requests {
        if let Some(existing) = tasks.iter().find(|t| t["id"] == task["id"])
            && (!previous
                .iter()
                .any(|p| p["id"] == task["id"] && task_version(p) == task_version(task))
                || proof_contract(existing) != proof_contract(task))
        {
            return Err(format!(
                "{INVALID}: existing proposal contract differs or has no publication provenance"
            ));
        }
    }
    Ok(requests)
}
pub(crate) fn capture(state_file: &Path, delivery_id: &str) -> Result<Value> {
    let text = io::text(state_file, isize::MAX as usize)?;
    let raw = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let state = theoremos_solver::archive::parse(&raw)?;
    let archive = state
        .get("cooperation")
        .ok_or("auto_library_demand_no_cooperation")?;
    let delivery = arr(&archive["deliveries"])
        .iter()
        .find(|d| d["id"] == delivery_id)
        .ok_or(STALE)?;
    let scope = &delivery["mathematicalGapScope"];
    let gap = &delivery["mathematicalGap"];
    let source = &scope["source"];
    let consumer = &scope["consumer"];
    let nodes = arr(&archive["tasks"]).iter().collect::<Vec<_>>();
    let current = nodes
        .iter()
        .filter_map(|node| Some((node["task"]["id"].as_str()?, &node["task"])))
        .collect::<HashMap<_, _>>();
    let current_version = |id: &Value| {
        id.as_str()
            .and_then(|id| current.get(id))
            .map(|t| task_version(t))
    };
    let finding = delivery["finding"]
        .as_str()
        .filter(|s| !s.is_empty() && hash(s) == delivery["findingDigest"])
        .ok_or(STALE)?;
    let commit = delivery["commit"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(STALE)?;
    if delivery["kind"] != "research"
        || gap.is_null()
        || scope.is_null()
        || delivery["status"] == "superseded"
        || scope["problemReceiptDigest"] != state["problem"]["receiptDigest"]
        || scope["environmentDigest"] != state["environmentDigest"]
        || delivery["taskDigest"] != task_version(source)
        || gap["consumer"]["taskDigest"] != task_version(consumer)
        || [source, consumer]
            .iter()
            .any(|t| t["sharing"] == "group" || current_version(&t["id"]) != Some(task_version(t)))
        || arr(&scope["dependencies"])
            .iter()
            .any(|d| current_version(&d["taskId"]).as_deref() != d["taskDigest"].as_str())
    {
        return Err(STALE.into());
    }
    let env = std::env::vars().collect();
    let git = Git::new(
        state["worktree"]
            .as_str()
            .ok_or("math_task_source_unavailable")?
            .to_owned(),
        &env,
    )?;
    let notes = git.read(
        &["show", &format!("{commit}:RESEARCH.md")],
        16 << 20,
        "math_task_source_unavailable",
    )?;
    let finding: Value = serde_json::from_str(finding).map_err(|e| e.to_string())?;
    if !admission::same(&notes, &finding, source, &nodes, &state)
        || schema::parse_root("gap", &finding["mathematicalGap"]).as_ref() != Some(gap)
    {
        return Err("auto_library_demand_source_mismatch".into());
    }
    let requests = proposals(&state, source, finding.get("lemmaRequests"))?;
    let demand = json!({"schema":"theorem-os.auto-library-demand.v1","runId":state["runId"],"problemReceiptDigest":state["problem"]["receiptDigest"],
        "environmentDigest":state["environmentDigest"],"challengeDigest":hash(state["problem"]["contract"]["formalStatement"].as_str().ok_or("auto_library_demand_source_mismatch")?),
        "deliveryId":delivery_id,"findingDigest":delivery["findingDigest"],"commit":commit,"consumer":{"taskId":consumer["id"],"taskDigest":task_version(consumer),"theoremName":consumer["theoremName"]},
        "source":{"taskId":source["id"],"taskDigest":task_version(source)},"dependencies":scope["dependencies"],"gap":gap,"evidenceRefs":delivery["evidenceRefs"],"lemmaRequests":requests});
    schema::parse_root("autoDemand", &demand)
        .ok_or_else(|| "auto_library_demand_source_mismatch".into())
}
