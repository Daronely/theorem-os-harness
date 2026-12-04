use super::*;

pub(super) fn attempt_key(data: &Value) -> String {
    json!([data["assignmentKey"], data["taskId"], data["taskDigest"]]).to_string()
}

fn ensure<'a>(
    attempts: &'a mut Map<String, Value>,
    data: &Value,
    evidence: &Value,
    reason: &str,
) -> &'a mut Value {
    let key = attempt_key(data);
    let attempt = attempts.entry(key).or_insert_with(|| {
        let mut record = pick(data, &["taskId", "taskDigest", "assignmentKey"]);
        for (k, v) in [
            ("identity", unknown("assignment-details-missing")),
            ("assigned", unknown(reason)),
            ("firstObservedStart", unknown(reason)),
            (
                "assignedToFirstObservedStartMs",
                unknown("endpoint-unavailable"),
            ),
        ] {
            record[k] = v
        }
        for k in ["identityRecords", "assignments", "starts", "ready"] {
            record[k] = json!([])
        }
        record
    });
    let mut ident = json!({"evidence":evidence});
    for k in ["workerId", "seedCommit"] {
        if nonempty(&data[k]) {
            ident[k] = data[k].clone()
        }
    }
    push(attempt, "identityRecords", ident);
    attempt
}

pub(super) fn collect(
    tasks: &[Value],
    ready: &[Value],
    state: &Value,
    log: &mut Log<'_>,
) -> Map<String, Value> {
    let mut attempts = Map::new();
    for (i, node) in tasks.iter().enumerate() {
        if let Some(a) = node.get("assignment") {
            let mut a = a.clone();
            let id = pick(&a, &["taskId", "taskDigest", "seedCommit", "assignmentId"]);
            a["assignmentKey"] = format!("DELIVERIES-{}.jsonl", digest(&id)).into();
            ensure(
                &mut attempts,
                &a,
                &state_ref(format!("cooperation.tasks[{i}].assignment")),
                log.reason,
            );
        }
    }
    for e in &log.events {
        let data = &e["data"];
        if !matches!(
            data["event"].as_str(),
            Some("task_assigned" | "turn_started")
        ) || !["assignmentKey", "taskId", "taskDigest"]
            .iter()
            .all(|k| nonempty(&data[k]))
        {
            continue;
        }
        let evidence = event_ref(e);
        let a = ensure(&mut attempts, data, &evidence, log.reason);
        let assigned = data["event"] == "task_assigned";
        let mut entry = json!({"evidence":evidence,"at":observed(vec![(&data["at"],evidence.clone())],"not-recorded")});
        let fields: &[&str] = if assigned {
            &["planVersion"]
        } else {
            &["turnId", "threadId"]
        };
        for k in fields {
            if nonempty(&data[k]) {
                entry[*k] = data[k].clone()
            }
        }
        push(a, if assigned { "assignments" } else { "starts" }, entry);
        log.used.insert(e["line"].as_u64());
    }
    for (i, r) in ready.iter().enumerate() {
        let path = format!("cooperation.proofReadyRecords[{i}]");
        let evidence = state_ref(&path);
        if r["problemReceiptDigest"] != state["problem"]["receiptDigest"]
            || r["environmentDigest"] != state["environmentDigest"]
            || !["taskId", "taskDigest", "assignmentKey"]
                .iter()
                .all(|k| nonempty(&r[k]))
        {
            log.unresolved.push(json!({"event":"stored_ready","evidence":evidence,"reason":"ready-identity-mismatch"}));
            continue;
        }
        let a = ensure(&mut attempts, r, &evidence, log.reason);
        let frozen = log.take("proof_ready_frozen", |d| {
            d["readyId"] == r["id"]
                && [
                    "assignmentKey",
                    "taskId",
                    "taskDigest",
                    "snapshotCommit",
                    "sourceDigest",
                ]
                .iter()
                .all(|k| d.get(k) == r.get(k))
                && compatible(d, r, &["workerId", "seedCommit"])
        });
        let mut entry = pick(r, &["id", "status", "snapshotCommit", "sourceDigest"]);
        field(&mut entry, "evidenceKind", r.get("evidence"));
        for k in ["conditions", "receiptIds"] {
            entry[k] = rows(&r[k]).into()
        }
        entry["requested"] = observed(
            vec![(&r["requestedAt"], state_ref(format!("{path}.requestedAt")))],
            "not-recorded",
        );
        let mut times = vec![(&r["frozenAt"], state_ref(format!("{path}.frozenAt")))];
        times.extend(
            frozen
                .iter()
                .map(|e| (&e["data"]["frozenAt"], event_ref(e))),
        );
        entry["frozen"] = observed(times, "not-recorded");
        entry["checkIds"] = json!([]);
        entry["readyToCheckMs"] = unknown("endpoint-unavailable");
        entry["frozenToCheckMs"] = unknown("endpoint-unavailable");
        push(a, "ready", entry);
    }
    for a in attempts.values_mut() {
        let ids = rows(&a["identityRecords"]);
        let values = |key: &str| {
            ids.iter()
                .filter_map(|i| i[key].as_str())
                .collect::<HashSet<_>>()
        };
        let workers = values("workerId");
        let seeds = values("seedCommit");
        let evidence = ids.iter().map(|i| i["evidence"].clone()).collect();
        if workers.len() > 1 || seeds.len() > 1 {
            a["identity"] = ambiguous("assignment-identity-conflict", evidence)
        } else if let (Some(worker), Some(seed)) = (workers.iter().next(), seeds.iter().next()) {
            let worker = worker.to_string();
            let seed = seed.to_string();
            a["identity"] = recorded(json!({"workerId":worker,"seedCommit":seed}), evidence);
            a["workerId"] = worker.into();
            a["seedCommit"] = seed.into();
        }
        let assignments = rows(&a["assignments"]);
        a["assigned"] = if assignments.len() > 1 {
            ambiguous(
                "repeated-assignment",
                assignments.iter().map(|i| i["evidence"].clone()).collect(),
            )
        } else {
            assignments
                .first()
                .map(|i| i["at"].clone())
                .unwrap_or_else(|| unknown(log.reason))
        };
        a["firstObservedStart"] = rows(&a["starts"])
            .first()
            .map(|i| i["at"].clone())
            .unwrap_or_else(|| unknown(log.reason));
        a["assignedToFirstObservedStartMs"] = if a["identity"]["status"] == "ambiguous" {
            ambiguous(
                "assignment-identity-conflict",
                rows(&a["identity"]["evidence"]).to_vec(),
            )
        } else if a["starts"][0]["evidence"]["line"]
            .as_u64()
            .zip(a["assignments"][0]["evidence"]["line"].as_u64())
            .is_some_and(|(s, t)| s <= t)
        {
            unknown("event-order-conflict")
        } else {
            elapsed(&a["assigned"], &a["firstObservedStart"])
        };
    }
    attempts
}
