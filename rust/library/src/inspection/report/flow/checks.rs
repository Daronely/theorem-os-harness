use super::*;

/// A failed ready record has no saved receipts. Only an event containing the
/// full assignment, source and receipt identities can bind it to a stored check.
fn failure_event(data: &Value, r: &Value, p: &Value, ids: &Value) -> bool {
    p["passed"] == false
        && r["status"] == "failed"
        && r.get("receiptIds").is_none()
        && data["passed"] == false
        && data.get("readyId").or_else(|| data.get("receiptId")) == r.get("id")
        && [
            "assignmentKey",
            "workerId",
            "seedCommit",
            "taskId",
            "taskDigest",
        ]
        .iter()
        .all(|k| data.get(k) == r.get(k))
        && ["commit", "sourceDigest"]
            .iter()
            .all(|k| data.get(k) == p.get(k))
        && equal_ids(&data["receiptIds"], ids)
}
fn equal_ids(a: &Value, b: &Value) -> bool {
    let strings = |v: &Value| -> Option<Vec<String>> {
        let mut fields = v
            .as_array()?
            .iter()
            .map(|item| item.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        fields.sort();
        Some(fields)
    };
    !rows(b).is_empty() && strings(a).zip(strings(b)).is_some_and(|(a, b)| a == b)
}
struct StoredCheck<'a> {
    task_id: &'a Value,
    proof: &'a Value,
    stored_as: Vec<Value>,
}
pub(super) fn build(
    state: &Value,
    ready: &[Value],
    log: &mut Log<'_>,
    attempts: &mut Map<String, Value>,
) -> Vec<Value> {
    let archive = &state["cooperation"];
    let tasks = rows(&archive["tasks"]);
    let mut groups: Vec<(String, StoredCheck)> = Vec::new();
    let mut positions = std::collections::HashMap::new();
    for list in ["history", "tasks"] {
        for (i, n) in rows(&archive[list]).iter().enumerate() {
            for (k, kind) in [
                ("proof", "task-check"),
                ("integratedCheck", "integrated-check"),
            ] {
                let Some(p) = n.get(k) else { continue };
                let version = task_version(&n["task"]);
                let task_id = &n["task"]["id"];
                let id = digest(&json!({"taskId":task_id,"proof":p}));
                let idx = *positions.entry(id.clone()).or_insert_with(|| {
                    groups.push((
                        id,
                        StoredCheck {
                            task_id,
                            proof: p,
                            stored_as: vec![],
                        },
                    ));
                    groups.len() - 1
                });
                let evidence = state_ref(format!("cooperation.{list}[{i}].{k}"));
                let status = if nonempty(&p["taskDigest"]) {
                    proof_status(&json!({"proof":p}), &state["environmentDigest"], &version)
                } else {
                    "unknown"
                };
                groups[idx].1.stored_as.push(json!({"kind":kind,"evidence":evidence,"taskDigest":version,"recordedProof":status}));
            }
        }
    }
    let mut checks = Vec::new();
    for (id, group) in groups {
        let p = group.proof;
        let receipts: Value = rows(&p["verification"]["results"])
            .iter()
            .filter_map(|r| {
                r["receiptId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(Value::from)
            })
            .collect();
        let proj = &p["projection"];
        let refs = &p["references"];
        let scope = (proj.is_null()
            || (proj["environmentDigest"] == state["environmentDigest"]
                && proj["problemReceiptDigest"] == state["problem"]["receiptDigest"]))
            && (refs.is_null() || refs["environmentDigest"] == state["environmentDigest"]);
        let can_link = scope && nonempty(&p["taskDigest"]);
        let linked: Vec<_> = ready
            .iter()
            .filter(|r| {
                let Some(a) = attempts.get(&attempts::attempt_key(r)) else {
                    return false;
                };
                can_link
                    && a["identity"]["status"] != "ambiguous"
                    && r["problemReceiptDigest"] == state["problem"]["receiptDigest"]
                    && r["environmentDigest"] == state["environmentDigest"]
                    && ["taskId", "taskDigest", "assignmentKey"]
                        .iter()
                        .all(|k| nonempty(&r[k]))
                    && r["taskId"] == *group.task_id
                    && r.get("taskDigest") == p.get("taskDigest")
                    && r.get("snapshotCommit") == p.get("commit")
                    && r.get("sourceDigest") == p.get("sourceDigest")
                    && r.get("seedCommit") == p.get("seedCommit")
                    && (equal_ids(&r["receiptIds"], &receipts)
                        || log.events.iter().any(|e| {
                            e["data"]["event"] == "proof_ready_checked"
                                && failure_event(&e["data"], r, p, &receipts)
                        }))
            })
            .collect();
        let checked_events = log.take("proof_ready_checked", |d| {
            linked.iter().any(|r| {
                if equal_ids(&r["receiptIds"], &receipts) {
                    d.get("readyId").or_else(|| d.get("receiptId")) == r.get("id")
                        && d.get("commit") == p.get("commit")
                        && compatible(
                            d,
                            r,
                            &[
                                "taskId",
                                "taskDigest",
                                "assignmentKey",
                                "workerId",
                                "seedCommit",
                                "sourceDigest",
                            ],
                        )
                        && (d.get("receiptIds").is_none() || equal_ids(&d["receiptIds"], &receipts))
                } else {
                    failure_event(d, r, p, &receipts)
                }
            })
        });
        let integrations = log.take("task_integrated", |d| {
            can_link
                && d["taskId"] == *group.task_id
                && d.get("taskDigest") == p.get("taskDigest")
                && d.get("commit") == p.get("commit")
                && equal_ids(&d["receiptIds"], &receipts)
                && compatible(d, p, &["sourceDigest"])
        });
        for r in &linked {
            if let Some(entry) = attempts
                .get_mut(&attempts::attempt_key(r))
                .and_then(|a| a["ready"].as_array_mut())
                .and_then(|v| v.iter_mut().find(|i| i["id"] == r["id"]))
            {
                push(entry, "checkIds", id.clone().into())
            }
        }
        let time = |name: &str| {
            observed(
                group
                    .stored_as
                    .iter()
                    .map(|s| {
                        (
                            &p["verification"][name],
                            state_ref(format!(
                                "{}.verification.{name}",
                                s["evidence"]["path"].as_str().unwrap_or_default()
                            )),
                        )
                    })
                    .collect(),
                "not-recorded",
            )
        };
        let started = time("startedAt");
        let checked = time("checkedAt");
        let integrated = event_times(&integrations, log.reason);
        let mut c = json!({
            "id": id,
            "taskId": group.task_id,
            "receiptIds": receipts,
            "scopeMatches": scope,
            "storedAs": group.stored_as,
            "currentTaskVersion": tasks.iter().any(|n|n["task"]["id"]==*group.task_id && p["taskDigest"]==task_version(&n["task"])),
            "evidenceKind": if rows(&p["conditions"]).is_empty(){"unconditional"}else{"conditional"},
            "conditions": rows(&p["conditions"]),
            "readyIds": linked.iter().map(|r|&r["id"]).collect::<Vec<_>>(),
            "checkEvents": checked_events.iter().map(|e|event_ref(e)).collect::<Vec<_>>(),
            "checkObserved": event_times(&checked_events,log.reason),
            "started": started,
            "checked": checked,
            "integrated": integrated,
            "checkDurationMs": elapsed(&started,&checked),
            "checkedToIntegratedMs": elapsed(&checked,&integrated),
        });
        copy(
            &mut c,
            p,
            &["taskDigest", "commit", "sourceDigest", "seedCommit"],
        );
        checks.push(c);
    }
    for a in attempts.values_mut() {
        for r in a["ready"].as_array_mut().unwrap() {
            let times = checks
                .iter()
                .filter(|c| {
                    rows(&r["checkIds"]).contains(&c["id"]) && c["started"]["status"] == "recorded"
                })
                .flat_map(|c| {
                    rows(&c["started"]["evidence"])
                        .iter()
                        .map(|e| (&c["started"]["value"], e.clone()))
                })
                .collect();
            let started = observed(times, "not-recorded");
            r["readyToCheckMs"] = elapsed(&r["requested"], &started);
            r["frozenToCheckMs"] = elapsed(&r["frozen"], &started);
        }
    }
    checks
}
