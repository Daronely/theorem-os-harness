use crate::proof_message::valid_event_field;
use serde_json::{Value, json};

pub(crate) fn clean_details(raw: &Value) -> Value {
    Value::Object(
        raw.as_object()
            .into_iter()
            .flatten()
            .filter(|(field, value)| valid_event_field(field, value))
            .map(|(field, value)| (field.clone(), value.clone()))
            .collect(),
    )
}

fn module(event: &str) -> Option<&'static str> {
    match event {
        "turn_started"
        | "worker_activity"
        | "turn_checkpoint"
        | "turn_failed"
        | "worker_failed"
        | "worker_recovering"
        | "worker_recovered"
        | "assignment_superseded" => Some("M1"),
        "proof_check_started"
        | "proof_checked"
        | "candidate_selected"
        | "lemma_checked"
        | "source_rejected"
        | "source_quarantined"
        | "task_checked"
        | "task_check_reused"
        | "task_failure_check_reused"
        | "task_recheck_started"
        | "task_recheck_finished"
        | "task_tactic_battery"
        | "task_canonical_probe"
        | "task_family_assembly"
        | "task_library_application"
        | "task_type_preflight"
        | "proof_ready_checked"
        | "task_conditional_recheck_started"
        | "task_conditional_recheck_finished"
        | "task_recheck_batch_started" => Some("M2"),
        "research_action"
        | "turn_retry"
        | "model_budget_stopped"
        | "planning_budget_stopped"
        | "route_parked"
        | "route_reopened"
        | "routes_idle"
        | "plan_stalled"
        | "route_blocker_recorded"
        | "goal_path_stalled"
        | "goal_path_decided"
        | "blocked_tasks_reconsidered"
        | "unattempted_frontier_resumed"
        | "task_mathematical_gap_blocked"
        | "task_repeated_input_blocked"
        | "task_failed_input_reopened" => Some("M3"),
        "context_compiled"
        | "context_restarted"
        | "context_compaction_started"
        | "context_compaction_completed"
        | "worker_context_recovering"
        | "knowledge_retrieval_observed" => Some("M4"),
        "task_assigned"
        | "plan_updated"
        | "plan_rejected"
        | "initial_plan_fallback"
        | "assembly_started"
        | "review_requested"
        | "review_assigned"
        | "review_completed"
        | "statement_review_requested"
        | "statement_review_assigned"
        | "statement_review_completed"
        | "task_integrated"
        | "delivery_published"
        | "research_delivered"
        | "initial_plan_published"
        | "plan_published"
        | "initial_plan_rejected"
        | "plan_publication_rejected"
        | "edit_applied"
        | "edit_rejected"
        | "delivery_rejected"
        | "task_repair_requested"
        | "task_integration_batch_started"
        | "statement_review_reused"
        | "feasibility_review_reassigned"
        | "plan_approval_requested"
        | "plan_approved"
        | "plan_approval_rejected"
        | "plan_approval_revision"
        | "plan_approval_wait_started"
        | "plan_approval_wait_ended" => Some("M5"),
        "evaluation_started" | "evaluation_finished" => Some("S3"),
        _ => None,
    }
}

fn clear_active(modules: &mut Value, selected: &[&str]) {
    if let Some(modules) = modules.as_object_mut() {
        for (id, snapshot) in modules {
            if selected.is_empty() || selected.contains(&id.as_str()) {
                snapshot["activeWorkers"] = json!([]);
            }
        }
    }
}

fn end_worker(modules: &mut Value, id: &str, worker: Option<&str>) {
    if let Some(worker) = worker
        && let Some(workers) = modules
            .get_mut(id)
            .and_then(|snapshot| snapshot.get_mut("activeWorkers"))
            .and_then(Value::as_array_mut)
    {
        workers.retain(|id| id != worker);
    }
}

fn record(snapshots: &mut Value, id: &str, event: &Value) {
    let snapshot = &mut snapshots[id];
    if snapshot.is_null() {
        *snapshot = json!({"eventCount":0,"firstAt":event["at"],"activeWorkers":[]});
    }
    let count = snapshot["eventCount"].as_u64().unwrap_or(0);
    snapshot["eventCount"] = json!((count + 1).min(9_007_199_254_740_991));
    snapshot["lastEvent"] = event.clone();
}

fn record_module(modules: &mut Value, event: &Value, limit: usize) {
    let kind = event["type"].as_str().unwrap_or_default();
    let worker = event["details"]["workerId"].as_str();
    match kind {
        "finished" | "cancelled" | "error" => clear_active(modules, &[]),
        "evaluation_started" => clear_active(modules, &["M1", "M2"]),
        "evaluation_finished" => clear_active(modules, &["S3"]),
        _ => {}
    }
    if matches!(
        kind,
        "proof_check_started"
            | "turn_checkpoint"
            | "turn_failed"
            | "worker_failed"
            | "turn_retry"
            | "source_rejected"
            | "context_restarted"
            | "context_compiled"
            | "research_action"
            | "review_completed"
            | "statement_review_completed"
            | "assembly_started"
            | "assignment_superseded"
            | "candidate_selected"
            | "task_checked"
    ) {
        end_worker(modules, "M1", worker);
    }
    if matches!(
        kind,
        "proof_checked"
            | "source_rejected"
            | "worker_failed"
            | "candidate_selected"
            | "task_checked"
    ) {
        end_worker(modules, "M2", worker);
    }
    let Some(id) = module(kind) else { return };
    record(modules, id, event);
    let starts = matches!(
        kind,
        "turn_started" | "worker_activity" | "proof_check_started" | "evaluation_started"
    );
    if starts
        && let Some(worker) = worker
        && let Some(workers) = modules[id]["activeWorkers"].as_array_mut()
        && workers.len() < limit
        && !workers.iter().any(|id| id == worker)
    {
        workers.push(json!(worker));
    }
}

pub(crate) fn project(run: &Value, event: &Value, patch: &mut Value) {
    let limit = run["workers"].as_u64().unwrap_or(1).clamp(1, 4) as usize;
    let mut modules = run["modules"].clone();
    if modules.is_null() {
        modules = json!({});
        // Older records predate module snapshots. Rebuild them from their retained events.
        for saved in run["events"].as_array().into_iter().flatten() {
            let mut saved = saved.clone();
            let details = clean_details(&saved["details"]);
            if let Some(object) = saved.as_object_mut() {
                if details.as_object().is_some_and(|fields| !fields.is_empty()) {
                    object.insert("details".into(), details);
                } else {
                    object.shift_remove("details");
                }
                record_module(&mut modules, &saved, limit);
            }
        }
    }
    record_module(&mut modules, event, limit);
    if matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    ) {
        clear_active(&mut modules, &[]);
    }
    patch["modules"] = modules;
    if event["type"] != "custom_module_applied" {
        return;
    }
    let mut snapshots = run
        .get("moduleApplications")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let details = &event["details"];
    if let Some(id) = details["moduleId"].as_str()
        && run["modulePlan"]["custom"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|rule| {
                rule["enabled"] == true
                    && rule["id"] == id
                    && rule["slot"] == details["slot"]
                    && rule["mode"] == details["mode"]
                    && (rule["slot"] != "M5" || (run["coordination"] == "cooperative" && limit > 1))
            })
    {
        record(&mut snapshots, id, event);
    }
    patch["moduleApplications"] = snapshots;
}
