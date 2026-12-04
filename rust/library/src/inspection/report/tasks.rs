use super::*;

pub fn proof_status(node: &Value, environment: &Value, version: &str) -> &'static str {
    let Some(p) = node.get("integratedCheck").or_else(|| node.get("proof")) else {
        return "none";
    };
    if p["taskDigest"] != version
        || (nonempty(environment)
            && p["references"].is_object()
            && p["references"]["environmentDigest"] != *environment)
    {
        return "stale";
    }
    if p["passed"] != true {
        return "failed";
    }
    let v = &p["verification"];
    let receipts = rows(&v["results"]);
    if v["status"] != "kernel_verified"
        || !nonempty(&v["targetCommit"])
        || receipts.is_empty()
        || !receipts.iter().all(|r| {
            r["status"] == "kernel_verified"
                && r["targetCommit"] == v["targetCommit"]
                && nonempty(&r["receiptId"])
        })
    {
        return "unverified";
    }
    if !rows(&p["conditions"]).is_empty() {
        "conditional"
    } else {
        "checked"
    }
}
fn proof(node: &Value, status: &str) -> Value {
    let Some(p) = node.get("integratedCheck").or_else(|| node.get("proof")) else {
        return json!({"status":"none"});
    };
    let mut out = pick(p, &["commit", "sourceDigest"]);
    out["status"] = status.into();
    if p["passed"] != true {
        out["failureCategory"] = if matches!(
            p["verification"]["status"].as_str(),
            Some("blocked" | "unavailable")
        ) {
            "environment"
        } else {
            "proof"
        }
        .into()
    }
    out["conditions"] = p.get("conditions").cloned().unwrap_or_else(|| json!([]));
    out["receiptIds"] = rows(&p["verification"]["results"])
        .iter()
        .filter(|r| nonempty(&r["receiptId"]))
        .map(|r| r["receiptId"].clone())
        .collect();
    field(&mut out, "actualReferences", p.get("references"));
    out
}
fn task(state: &Value, node: &Value) -> Value {
    let t = &node["task"];
    let version = task_version(t);
    let mut out = pick(
        t,
        &[
            "id",
            "kind",
            "objective",
            "type",
            "informalStatement",
            "informalProof",
        ],
    );
    out["version"] = version.clone().into();
    out["proof"] = proof(
        node,
        proof_status(node, &state["environmentDigest"], &version),
    );
    out["group"] = t.get("groupId").cloned().unwrap_or("main".into());
    out["control"] = t.get("status").cloned().unwrap_or("active".into());
    field(
        &mut out,
        "owner",
        t.get("ownerId")
            .or_else(|| node["assignment"].get("workerId")),
    );
    field(&mut out, "theorem", t.get("theoremName"));
    copy(
        &mut out,
        node,
        &[
            "status",
            "attempts",
            "capacityExploration",
            "feedback",
            "finding",
        ],
    );
    field(&mut out, "plannedDependencies", t.get("dependsOn"));
    for k in ["citations", "premises"] {
        out[k] = t.get(k).cloned().unwrap_or_else(|| json!([]))
    }
    out["parkedBy"] = node
        .get("routeParking")
        .cloned()
        .unwrap_or_else(|| json!([]));
    out["parkedRoutes"] = node
        .get("parkedRoutes")
        .cloned()
        .unwrap_or_else(|| json!({}));
    classify(&mut out, "feedbackCategory", &node["feedback"]);
    field(
        &mut out,
        "usage",
        t["id"].as_str().and_then(|id| state["taskUsage"].get(id)),
    );
    out
}
fn approval(state: &Value) -> Value {
    let plan = &state["cooperation"];
    let r = &plan["planApproval"];
    let required = state["planApproval"] == true;
    let status = if !required {
        "not-required"
    } else if r.get("approvedAt").is_some() {
        "approved"
    } else if !rows(&plan["tasks"]).is_empty() {
        "pending"
    } else {
        "awaiting-plan"
    };
    let revising = status == "pending"
        && r["revisionAt"].as_f64().is_some_and(|at| {
            rows(&state["workers"]).iter().any(|w| {
                w["role"] == "lead"
                    && w["scheduling"]["status"] == "working"
                    && w["scheduling"]["action"] == "lead"
                    && w["scheduling"]["since"]
                        .as_f64()
                        .is_some_and(|since| since >= at)
            })
        });
    let mut out = json!({
        "required": required,
        "status": status,
        "rejections": r.get("rejections").cloned().unwrap_or_else(||json!([])),
        "leadRevising": revising,
    });
    copy(&mut out, plan, &["planVersion"]);
    copy(&mut out, r, &["requestedAt"]);
    if r.get("approvedAt").is_some() {
        copy(
            &mut out,
            r,
            &["approvedId", "approvedVersion", "approvedAt"],
        )
    }
    out
}
pub(super) fn summarize(report: &mut Value, state: &Value) {
    let p = &state["cooperation"];
    let tasks: Vec<_> = rows(&p["tasks"]).iter().map(|n| task(state, n)).collect();
    let by_proof = |s: &str| tasks.iter().filter(|t| t["proof"]["status"] == s).count();
    report["progress"] = json!({
        "checkedProofTasks": by_proof("checked"),
        "conditionalProofTasks": by_proof("conditional"),
        "completedResearchTasks": tasks.iter().filter(|t|matches!(t["kind"].as_str(),Some("research"|"sketch")) && t["status"]=="completed").count(),
        "openProofTasks": tasks.iter().filter(|t|matches!(t["kind"].as_str(),Some("lemma"|"goal")) && t["proof"]["status"]!="checked").map(|t|&t["id"]).collect::<Vec<_>>(),
    });
    report["tasks"] = tasks.into();
    report["planApproval"] = approval(state);
    report["statementReviews"] = rows(&p["statementReviews"])
        .iter()
        .map(|v| {
            let mut r = pick(
                v,
                &[
                    "id",
                    "snapshotDigest",
                    "environmentDigest",
                    "commit",
                    "taskId",
                    "status",
                    "premises",
                    "dependencies",
                    "workerId",
                    "assignmentId",
                    "intendedStatement",
                    "leanStatement",
                    "translation",
                    "summary",
                ],
            );
            field(&mut r, "version", v.get("taskDigest"));
            r
        })
        .collect();
}
