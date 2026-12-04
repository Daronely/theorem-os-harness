//! Project a checkpoint and its bound result into a recorded run inspection.
pub mod flow;
pub mod progress;
mod tasks;
mod team;
mod usage;
pub(crate) use usage::tokens;
mod workers;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
pub use tasks::proof_status;
use theoremos_lean::configuration::canonical_json;
use theoremos_solver::projection::assignment::task_version;

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}
fn field(dst: &mut Value, key: &str, src: Option<&Value>) {
    if let Some(v) = src {
        dst[key] = v.clone()
    }
}
fn copy(dst: &mut Value, src: &Value, keys: &[&str]) {
    for key in keys {
        field(dst, key, src.get(*key))
    }
}
fn pick(src: &Value, keys: &[&str]) -> Value {
    let mut v = json!({});
    copy(&mut v, src, keys);
    v
}
fn classify(out: &mut Value, key: &str, reason: &Value) {
    if let Some(reason) = reason.as_str().filter(|s| !s.is_empty()) {
        out[key] = super::category::category(reason).into()
    }
}
fn current(tasks: &[Value], reference: &Value) -> bool {
    tasks.iter().any(|n| {
        n["task"]["id"] == reference["taskId"]
            && task_version(&n["task"]) == reference["taskDigest"]
    })
}
pub fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical_json(v)))
}
fn configuration(state: &Value) -> Value {
    let mut cfg = pick(
        state,
        &[
            "model",
            "effort",
            "researchSkill",
            "researchSkillWorkflow",
            "agentSessionPlan",
            "commonResearchSkill",
            "researchDelegation",
            "buildDigest",
            "environmentDigest",
            "methodDigest",
            "knowledgeDigest",
        ],
    );
    cfg["workers"] = state.get("workerCount").cloned().unwrap_or(1.into());
    cfg["coordination"] = state
        .get("coordination")
        .cloned()
        .unwrap_or("cooperative".into());
    cfg["researchMode"] = state
        .get("researchMode")
        .cloned()
        .unwrap_or("legacy".into());
    field(&mut cfg, "modules", state.get("moduleConfiguration"));
    if let Some(h) = state.get("agentHarness") {
        cfg["agentHarness"] = pick(h, &["id", "executableDigest", "configurationDigest"])
    }
    let d = &state["researchDelegation"];
    if d["mode"] == "team" {
        let mut delegation = pick(d, &["mode", "maxAgents", "preferredProfiles"]);
        if let Some(e) = d.get("personalExperts") {
            let mut experts = pick(e, &["digest"]);
            experts["cards"] = rows(&e["cards"])
                .iter()
                .map(|c| pick(c, &["assetId", "version", "digest", "name"]))
                .collect();
            delegation["personalExperts"] = experts
        }
        cfg["researchDelegation"] = delegation;
    }
    cfg
}
fn knowledge(state: &Value) -> Value {
    let p = &state["cooperation"];
    let retrieved = &state["knowledgeRetrievals"];
    let mut out = json!({
        "status": if nonempty(&state["knowledgeDigest"]){"enabled"}else{"disabled"},
        "evidence": "recorded-not-replayed",
        "attribution": "model-reported-origin",
        "retrievalCoverage": if retrieved.is_object(){"recorded"}else{"unknown"},
        "droppedRetrievals": retrieved.get("dropped").cloned().unwrap_or(0.into()),
        "retrievals": rows(&retrieved["observations"]),
        "originalUses": rows(&state["knowledgeUses"]),
    });
    field(&mut out, "catalogDigest", state.get("knowledgeDigest"));
    out["uses"] = rows(&p["deliveries"])
        .iter()
        .filter(|d| d["status"] != "superseded")
        .flat_map(|d| {
            rows(&d["knowledgeUses"]).iter().map(|u| {
                let mut entry = u.clone();
                field(&mut entry, "deliveryId", d.get("id"));
                copy(&mut entry, d, &["commit"]);
                entry["currentTaskVersion"] = current(rows(&p["tasks"]), &u["consumer"]).into();
                entry
            })
        })
        .collect();
    out
}
pub fn result_matches(state: &Value, result: &Value) -> bool {
    state["phase"] == "finished"
        && !result.is_null()
        && result.get("runId") == state.get("runId")
        && (result.get("solution_commit") == Some(&Value::Null)
            || result.get("solution_commit") == state["check"].get("commit"))
        && (result["status"] != "evaluated_passed"
            || state["check"]["passed"] == true
                && result.get("solution_commit") == state["check"].get("commit"))
}
pub fn base(state: &Value, result: &Value) -> Value {
    let p = &state["cooperation"];
    let contract = &state["problem"]["contract"];
    let mut problem = pick(contract, &["formalStatement", "assumptions"]);
    field(&mut problem, "id", contract.get("problemId"));
    field(&mut problem, "statement", contract.get("informalStatement"));
    copy(&mut problem, &state["problem"], &["targets"]);
    let snapshot = json!({
        "schema": "theoremos.run-observation.v1",
        "runId": state["runId"],
        "stateDigest": digest(state),
        "resultDigest": if result.is_null(){Value::Null}else{digest(result).into()},
    });
    let mut report = json!({
        "schema": "deepscientist.math.inspection.v1",
        "snapshot": snapshot,
        "evidence": "recorded-not-replayed",
        "problem": problem,
        "configuration": configuration(state),
        "knowledge": knowledge(state),
    });
    copy(&mut report, state, &["runId", "phase", "turns"]);
    if result_matches(state, result) {
        field(&mut report, "recordedOutcome", result.get("status"));
        if result["evaluator"].is_object() || result["evaluator"].is_array() {
            report["evaluator"] = pick(&result["evaluator"], &["status", "method", "official"])
        }
    }
    usage::summarize(&mut report, state);
    workers::summarize(&mut report, state);
    tasks::summarize(&mut report, state);
    if state["researchDelegation"]["mode"] == "read-only" {
        report["delegation"] = json!({
            "evidence": "recorded-agent-observations",
            "dispatch": "host-mediated-native-threads",
            "builtinMultiAgent": false,
            "agents": rows(&state["nativeAgents"]),
            "usageSource": "shared-upstream-request-receipts",
            "nativeTotals": "observational-only",
        });
    }
    copy(&mut report, p, &["planVersion", "review"]);
    for key in ["groups", "edits", "proofImports"] {
        report[key] = rows(&p[key]).into()
    }
    let error = p.get("error").or_else(|| state.get("error"));
    field(&mut report, "error", error);
    if let Some(error) = error {
        classify(&mut report, "failureCategory", error)
    }
    team::add(&mut report, state, result);
    report
}

/// Project the continuation and obligation snapshot from the same archived graph.
pub fn details(report: &mut Value, state: &Value) {
    let archive = &state["cooperation"];
    let mut options = pick(archive, &["groups", "proofRoutes", "blockers"]);
    copy(&mut options, state, &["environmentDigest"]);
    let tasks = rows(&archive["tasks"]);
    report["continuation"] = progress::continuation(tasks, &options);
    report["mathematics"] = json!({
        "snapshot": progress::snapshot(tasks,&options),
        "recentChanges": rows(&archive["progressReceipts"]),
        "retainedChangeLimit": 64,
    });
}
