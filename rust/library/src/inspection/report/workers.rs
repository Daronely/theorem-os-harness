use super::*;
use theoremos_solver::archive::diagnostic;
fn dispatch_wait(state: &Value, wait: &Value) -> Value {
    if wait.is_null() {
        return json!({"status":"unknown"});
    }
    let plan = &state["cooperation"];
    let stale = wait.get("planVersion").is_some() && wait["planVersion"] != plan["planVersion"]
        || rows(&wait["candidates"])
            .iter()
            .any(|c| !current(rows(&plan["tasks"]), c));
    json!({"status":if stale{"stale"}else{"recorded"},"observation":wait})
}
fn worker(state: &Value, w: &Value) -> Value {
    let mut out = pick(
        w,
        &[
            "id",
            "role",
            "sessionRole",
            "phase",
            "turns",
            "scheduling",
            "usage",
            "lastActivity",
            "failures",
            "error",
        ],
    );
    out["dispatchWait"] = dispatch_wait(state, &w["scheduling"]["wait"]);
    if let Some(issue) = w.get("lastFailure") {
        let mut issue = issue.clone();
        if let Some(raw) = issue
            .as_object_mut()
            .and_then(|m| m.shift_remove("diagnostic"))
            && let Some(d) = diagnostic(&raw)
        {
            issue["diagnostic"] = d
        }
        classify(&mut issue, "category", &w["lastFailure"]["reason"]);
        out["lastFailure"] = issue;
    }
    if let Some(recovery) = w.get("recovery") {
        let mut rec = recovery.clone();
        classify(&mut rec, "category", &recovery["reason"]);
        out["recovery"] = rec;
    }
    field(
        &mut out,
        "task",
        if w["scheduling"].is_object() {
            w["scheduling"].get("taskId")
        } else {
            w.get("sessionTaskId")
        },
    );
    field(&mut out, "context", w.get("lastContextManifest"));
    classify(&mut out, "failureCategory", &w["error"]);
    out
}
pub(super) fn summarize(report: &mut Value, state: &Value) {
    let scheduled: Vec<_> = rows(&state["workers"])
        .iter()
        .filter_map(|w| w.get("scheduling"))
        .collect();
    let n = |s: &str| scheduled.iter().filter(|w| w["status"] == s).count();
    let tasks = rows(&state["cooperation"]["tasks"]);
    let proof = scheduled
        .iter()
        .filter(|w| {
            w["status"] == "working"
                && tasks.iter().any(|t| {
                    t["task"]["id"] == w["taskId"]
                        && matches!(t["task"]["kind"].as_str(), Some("lemma" | "goal"))
                })
        })
        .count();
    report["scheduling"] = json!({
        "evidence": "recorded-dispatch-state",
        "observedWorkers": scheduled.len(),
        "working": n("working"),
        "proofAssignments": proof,
        "preparing": n("preparing"),
        "stopping": n("stopping"),
        "idle": n("idle"),
        "stopped": n("stopped"),
    });
    report["workers"] = if let Some(workers) = state["workers"].as_array() {
        workers.iter().map(|w| worker(state, w)).collect()
    } else if state["researchDelegation"]["mode"] == "team" {
        let mut lead = worker(state, state);
        lead["id"] = "lead".into();
        lead["role"] = "lead".into();
        lead["turns"] = state["usageAccounting"]
            .get("startedTurns")
            .cloned()
            .unwrap_or(0.into());
        std::iter::once(lead)
            .chain(
                rows(&state["agentTeam"]["workers"])
                    .iter()
                    .map(|w| worker(state, w)),
            )
            .collect()
    } else {
        let mut solver = worker(state, state);
        solver["id"] = state.get("id").cloned().unwrap_or("solver".into());
        solver["role"] = state.get("role").cloned().unwrap_or(
            if state["researchMode"] == "skill" {
                "researcher"
            } else {
                "lead"
            }
            .into(),
        );
        json!([solver])
    };
}
