//! Join stored assignment, delivery and check observations by their archived identities.
mod attempts;
mod checks;
use super::*;
use serde_json::Map;
use std::collections::HashSet;

fn tracked(v: &Value) -> bool {
    matches!(
        v.as_str(),
        Some(
            "delivery_published"
                | "task_assigned"
                | "turn_started"
                | "proof_ready_frozen"
                | "proof_ready_checked"
                | "task_checked"
                | "task_integrated"
        )
    )
}
fn compatible(data: &Value, record: &Value, fields: &[&str]) -> bool {
    fields
        .iter()
        .all(|k| data.get(k).is_none() || data.get(k) == record.get(k))
}
fn push(v: &mut Value, k: &str, item: Value) {
    v[k].as_array_mut().unwrap().push(item)
}
fn state_ref(path: impl AsRef<str>) -> Value {
    json!({"kind":"state","path":path.as_ref()})
}
fn event_ref(e: &Value) -> Value {
    json!({"kind":"journal","line":e["line"]})
}
fn recorded(v: Value, evidence: Vec<Value>) -> Value {
    json!({"status":"recorded","value":v,"evidence":evidence})
}
fn ambiguous(reason: &str, evidence: Vec<Value>) -> Value {
    json!({"status":"ambiguous","reason":reason,"evidence":evidence})
}
fn unknown(reason: &str) -> Value {
    json!({"status":"unknown","reason":reason})
}
fn observed(times: Vec<(&Value, Value)>, reason: &str) -> Value {
    let times: Vec<_> = times
        .into_iter()
        .filter(|(v, _)| {
            v.as_f64()
                .is_some_and(|v| v.fract() == 0. && (0.0..=9_007_199_254_740_991.).contains(&v))
        })
        .collect();
    let Some(&(v, _)) = times.first() else {
        return unknown(reason);
    };
    let conflict = times.iter().any(|(t, _)| t.as_f64() != v.as_f64());
    let refs = times.into_iter().map(|(_, r)| r).collect();
    if conflict {
        ambiguous("conflicting-records", refs)
    } else {
        recorded(v.clone(), refs)
    }
}
fn elapsed(start: &Value, end: &Value) -> Value {
    let refs = || {
        rows(&start["evidence"])
            .iter()
            .chain(rows(&end["evidence"]))
            .cloned()
            .collect()
    };
    if start["status"] == "ambiguous" || end["status"] == "ambiguous" {
        return ambiguous("ambiguous-endpoint", refs());
    }
    if start["status"] != "recorded" || end["status"] != "recorded" {
        return unknown("endpoint-unavailable");
    }
    let delta = end["value"].as_f64().unwrap() - start["value"].as_f64().unwrap();
    if delta < 0. {
        unknown("time-order-conflict")
    } else {
        recorded(delta.into(), refs())
    }
}
fn event_times(events: &[&Value], reason: &str) -> Value {
    observed(
        events
            .iter()
            .map(|e| (&e["data"]["at"], event_ref(e)))
            .collect(),
        reason,
    )
}
struct Log<'a> {
    events: Vec<&'a Value>,
    used: HashSet<Option<u64>>,
    unresolved: Vec<Value>,
    reason: &'static str,
}
impl<'a> Log<'a> {
    fn from(state: &Value, journal: &'a Value) -> Self {
        let mut log = Self {
            events: vec![],
            used: HashSet::new(),
            unresolved: vec![],
            reason: if journal.is_null() {
                "journal-unavailable"
            } else if journal["runBinding"] != "matched" {
                "journal-unbound"
            } else {
                "not-recorded"
            },
        };
        if journal["runBinding"] == "matched" {
            let mut scope = pick(state, &["runId", "environmentDigest"]);
            field(
                &mut scope,
                "problemReceiptDigest",
                state["problem"].get("receiptDigest"),
            );
            for event in rows(&journal["events"]) {
                let data = &event["data"];
                if compatible(
                    data,
                    &scope,
                    &["runId", "environmentDigest", "problemReceiptDigest"],
                ) {
                    log.events.push(event)
                } else if tracked(&data["event"]) {
                    log.unresolved.push(json!({"event":data["event"],"evidence":event_ref(event),"reason":"run-problem-or-environment-mismatch"}))
                }
            }
            log.events.sort_by_key(|e| e["line"].as_u64());
        }
        log
    }
    fn take(&mut self, name: &str, predicate: impl Fn(&Value) -> bool) -> Vec<&'a Value> {
        self.events
            .iter()
            .copied()
            .filter(|e| {
                if e["data"]["event"] == name && predicate(&e["data"]) {
                    self.used.insert(e["line"].as_u64());
                    true
                } else {
                    false
                }
            })
            .collect()
    }
    fn finish(mut self) -> Vec<Value> {
        for e in self.events {
            let d = &e["data"];
            let event = &d["event"];
            if !tracked(event)
                || self.used.contains(&e["line"].as_u64())
                || (event == "turn_started"
                    && !nonempty(&d["taskId"])
                    && !nonempty(&d["assignmentKey"]))
            {
                continue;
            }
            let reason = if (event == "task_assigned" || event == "turn_started")
                && !nonempty(&d["assignmentKey"])
            {
                "assignment-identity-missing"
            } else {
                "exact-record-match-unavailable"
            };
            self.unresolved
                .push(json!({"event":event,"evidence":event_ref(e),"reason":reason}));
        }
        self.unresolved
    }
}
fn key(r: &Value) -> String {
    json!([r["taskId"], r["taskDigest"]]).to_string()
}
fn sources(state: &Value, attempts: &Map<String, Value>, log: &mut Log<'_>) -> Vec<Value> {
    let p = &state["cooperation"];
    let mut out = vec![];
    for (i, d) in rows(&p["deliveries"]).iter().enumerate() {
        if d["kind"] != "research" {
            continue;
        }
        let publications = log.take("delivery_published", |e| {
            e.get("deliveryId") == d.get("id")
                && compatible(
                    e,
                    d,
                    &[
                        "taskId",
                        "taskDigest",
                        "commit",
                        "assignmentKey",
                        "sourceDigest",
                    ],
                )
        });
        let mut s = pick(
            d,
            &[
                "producer",
                "taskId",
                "taskDigest",
                "assignmentKey",
                "commit",
                "sourceDigest",
                "findingDigest",
                "status",
            ],
        );
        field(&mut s, "deliveryId", d.get("id"));
        s["proposals"] = rows(&d["lemmaRequests"])
            .iter()
            .map(|t| json!({"task":t,"taskDigest":task_version(t)}))
            .collect();
        s["currentTaskVersion"] = current(rows(&p["tasks"]), d).into();
        s["created"] = observed(
            vec![(
                &d["createdAt"],
                state_ref(format!("cooperation.deliveries[{i}].createdAt")),
            )],
            "not-recorded",
        );
        s["publication"] = event_times(&publications, log.reason);
        s["publicationInThisRun"] = (!publications.is_empty()).into();
        s["publicationEvents"] = publications.iter().map(|e| event_ref(e)).collect();
        s["attempts"] = attempts
            .get(&attempts::attempt_key(d))
            .into_iter()
            .cloned()
            .collect();
        out.push(s);
    }
    out
}
fn obligations(
    state: &Value,
    sources: &[Value],
    attempts: &Map<String, Value>,
    checks: &[Value],
    continuation: &Value,
) -> Vec<Value> {
    let archive = &state["cooperation"];
    let mut definitions = Map::new();
    for list in ["history", "tasks"] {
        for n in rows(&archive[list]) {
            let t = &n["task"];
            let reference = json!({"taskId":t["id"],"taskDigest":task_version(t)});
            let mut entry = json!({"task":t,"ref":reference,"current":list=="tasks"});
            if list == "tasks" {
                copy(&mut entry, n, &["status"])
            }
            definitions.insert(key(&reference), entry);
        }
    }
    let mut advisory: HashSet<_> = sources
        .iter()
        .filter(|s| nonempty(&s["taskId"]) && nonempty(&s["taskDigest"]))
        .map(key)
        .collect();
    let mut result = Map::new();
    for (id, d) in &definitions {
        if matches!(d["task"]["kind"].as_str(), Some("research" | "sketch")) {
            advisory.insert(id.clone());
        } else {
            result.insert(id.clone(), d["ref"].clone());
        }
    }
    for a in attempts.values() {
        let k = key(a);
        if !advisory.contains(&k) {
            result.insert(k, pick(a, &["taskId", "taskDigest"]));
        }
    }
    for c in checks {
        if nonempty(&c["taskDigest"]) {
            result.insert(key(c), pick(c, &["taskId", "taskDigest"]));
        }
    }
    result
        .into_iter()
        .map(|(k, mut r)| {
            let def = definitions.get(&k).unwrap_or(&Value::Null);
            let current = def["current"] == true;
            r["currentTaskVersion"] = current.into();
            copy(&mut r, def, &["task", "status"]);
            if current
                && let Some(reuse) = rows(&continuation["reuse"])
                    .iter()
                    .find(|u| u["taskId"] == r["taskId"])
            {
                r["uses"] = reuse.clone()
            }
            r["attempts"] = attempts.values().filter(|a| key(a) == k).cloned().collect();
            r["checkIds"] = checks
                .iter()
                .filter(|c| key(c) == k)
                .map(|c| c["id"].clone())
                .collect();
            r["referenceCoverage"] = "unknown".into();
            r
        })
        .collect()
}
pub fn build(state: &Value, journal: &Value, continuation: &Value) -> Value {
    let archive = &state["cooperation"];
    let mut log = Log::from(state, journal);
    let ready = rows(&archive["proofReadyRecords"]);
    let mut attempts = attempts::collect(rows(&archive["tasks"]), ready, state, &mut log);
    let checks = checks::build(state, ready, &mut log, &mut attempts);
    let sources = sources(state, &attempts, &mut log);
    let obligations = obligations(state, &sources, &attempts, &checks, continuation);
    let mut uses = vec![];
    for u in rows(&state["knowledgeUses"]) {
        let mut u = u.clone();
        u["origin"] = "run-original".into();
        uses.push(u)
    }
    for d in rows(&archive["deliveries"]) {
        for u in rows(&d["knowledgeUses"]) {
            let mut u = u.clone();
            field(&mut u, "deliveryId", d.get("id"));
            u["origin"] = "delivery".into();
            uses.push(u)
        }
    }
    let mut flow = json!({
        "schema": "theoremos.contribution-flow.v1",
        "evidence": "recorded-not-replayed",
        "stateDigest": digest(state),
        "coverage": {"journal":journal.get("runBinding").cloned().unwrap_or("absent".into()),"executionHistory":"partial"},
        "sources": sources,
        "obligations": obligations,
        "checks": checks,
        "modelReportedUses": uses,
        "unresolved": log.finish(),
    });
    copy(&mut flow, state, &["runId", "environmentDigest"]);
    field(
        &mut flow,
        "problemReceiptDigest",
        state["problem"].get("receiptDigest"),
    );
    field(&mut flow, "journalDigest", journal.get("digest"));
    if nonempty(&state["continuationDigest"]) {
        flow["continuation"] =
            json!({"snapshotDigest":state["continuationDigest"],"executionHistory":"not-inferred"})
    }
    flow
}
