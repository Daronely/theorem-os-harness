use super::*;
use std::collections::{BTreeSet, HashSet};
use theoremos_solver::budget::build_token_budget;

fn preview(value: &str, limit: usize) -> (&str, bool) {
    match value.char_indices().nth(limit) {
        Some((i, _)) => (&value[..i], true),
        None => (value, false),
    }
}
fn clipped(dst: &mut Value, key: &str, src: &Value, limit: usize, mark: Option<&str>) {
    if let Some(raw) = src.as_str() {
        let (text, truncated) = preview(raw, limit);
        dst[key] = text.into();
        if truncated && let Some(flag) = mark {
            dst[flag] = true.into()
        }
    }
}
fn task(state: &Value, worker: &Value, t: &Value, offset: usize, token: &Value) -> Value {
    let mut row = pick(
        t,
        &[
            "id",
            "sequence",
            "status",
            "workKind",
            "routeId",
            "createdAt",
            "startedAt",
            "lastStartedAt",
            "pausedAt",
            "finishedAt",
            "turns",
            "seedCommit",
            "sourceCommit",
            "researchArtifactId",
            "deliveryId",
        ],
    );
    row["historyOffset"] = offset.into();
    row["objectiveRevision"] = t.get("objectiveRevision").cloned().unwrap_or(1.into());
    row["objectiveHistoryCount"] = rows(&t["objectiveHistory"]).len().into();
    row["progressCount"] = rows(&t["progress"]).len().into();
    let mut truncated = vec![];
    let mut text = |out: &mut Value, key: &str, raw: &Value, label: &str| {
        if let Some(s) = raw.as_str() {
            let (s, cut) = preview(s, 600);
            out[key] = s.into();
            if cut {
                truncated.push(label.to_owned())
            }
        }
    };
    if let Some(profile) = t.get("profileEvidence") {
        let mut data = pick(
            profile,
            &["skillDigest", "selected", "loaded", "unresolved"],
        );
        data["sourceCount"] = rows(&profile["sources"]).len().into();
        row["profileEvidence"] = data
    }
    if let Some(progress) = t["progress"].as_array() {
        row["progress"] = progress
            .last()
            .into_iter()
            .map(|p| {
                let mut item = p.clone();
                let map = item.as_object_mut().unwrap();
                map.shift_remove("knowledgeUses");
                map.shift_remove("evidenceRefs");
                text(&mut item, "summary", &p["summary"], "progress.summary");
                text(&mut item, "nextStep", &p["nextStep"], "progress.nextStep");
                item
            })
            .collect()
    }
    for (key, source) in [
        ("objective", "message"),
        ("summary", "summary"),
        ("error", "error"),
    ] {
        text(&mut row, key, &t[source], key)
    }
    if let Some(f) = t.get("failedCheck") {
        let mut check = pick(&f["declaration"], &["file", "name"]);
        copy(&mut check, f, &["commit"]);
        row["failedCheck"] = check
    }
    if let Some(decls) = t["declarations"].as_array() {
        row["declarationCount"] = decls.len().into()
    }
    for k in ["cancelRequested", "pauseRequested"] {
        if let Some(req) = t.get(k) {
            let mut req = req.clone();
            text(&mut req, "reason", &t[k]["reason"], &format!("{k}.reason"));
            row[k] = req
        }
    }
    if !truncated.is_empty() {
        row["textTruncated"] = truncated.into()
    }
    let exists = state["taskUsage"]
        .get(t["id"].as_str().unwrap_or(""))
        .is_some();
    let missing = rows(&worker["requestUsageAccounting"]["receipts"])
        .iter()
        .any(|r| r["taskId"] == t["id"] && r["status"] == "missing")
        || (t.get("turns").is_none() && t["status"] != "queued" && !exists);
    let projected = team_budget(state, token, Some((t, missing)));
    let p = &projected["task"];
    let tokens = if missing && !exists {
        Value::Null
    } else {
        p["used"]["tokens"].clone()
    };
    let turns = t.get("turns").cloned().unwrap_or_else(|| {
        if t["status"] == "queued" {
            0.into()
        } else {
            Value::Null
        }
    });
    let mut budget = p["budget"].clone();
    budget["used"] = json!({"tokens":tokens,"turns":turns});
    budget["remaining"] = json!({
        "tokens": if tokens.is_null(){Value::Null}else{p["remaining"]["tokens"].clone()},
        "turns": if turns.is_null(){Value::Null}else{p["remaining"]["turns"].clone()},
    });
    budget["usageUnavailable"] = p["usageUnavailable"].clone();
    budget["turnUsageKnown"] = (!turns.is_null()).into();
    row["budget"] = budget;
    row
}
fn worker(state: &Value, w: &Value, token: &Value, integrating: bool) -> Value {
    let tasks = rows(&w["tasks"]);
    let mut selected = BTreeSet::new();
    let mut queued = 0;
    let mut current = None;
    for (i, t) in tasks.iter().enumerate() {
        if t["status"] == "running" {
            current.get_or_insert(t);
            selected.insert(i);
        } else if t["status"] == "queued" {
            if queued == 0 {
                selected.insert(i);
            }
            queued += 1
        }
    }
    let mut recent = 0;
    for (i, t) in tasks.iter().enumerate().rev() {
        if selected.len() >= 4 || recent >= 2 {
            break;
        }
        if !matches!(t["status"].as_str(), Some("running" | "queued")) {
            selected.insert(i);
            recent += 1
        }
    }
    for i in (0..tasks.len()).rev() {
        if selected.len() >= 4 {
            break;
        }
        selected.insert(i);
    }
    let selected: Vec<_> = selected
        .iter()
        .skip(selected.len().saturating_sub(4))
        .map(|&i| task(state, w, &tasks[i], i, token))
        .collect();
    let activity = if w["writerStopUnconfirmed"].is_object() {
        "stopping"
    } else if let Some(a) = w["activity"].as_str() {
        a
    } else if current
        .is_some_and(|t| t["cancelRequested"].is_object() || t["pauseRequested"].is_object())
    {
        "stopping"
    } else if w["pendingDelivery"].is_object() || w["phase"] == "checking" {
        "checking"
    } else if integrating {
        "integrating"
    } else if matches!(w["status"].as_str(), Some("preparing" | "running")) {
        w["status"].as_str().unwrap()
    } else if w["status"] == "paused" || tasks.last().is_some_and(|t| t["status"] == "paused") {
        "paused"
    } else {
        "idle"
    };
    let mut out = pick(w, &["id", "status", "turns"]);
    out["activity"] = activity.into();
    out["taskCount"] = tasks.len().into();
    out["tasksOmitted"] = (tasks.len() - selected.len()).into();
    out["queuedTaskCount"] = queued.into();
    out["tasks"] = selected.into();
    clipped(&mut out, "error", &w["error"], 600, Some("errorTruncated"));
    if let Some(native) = w.get("native") {
        let mut ident = pick(native, &["threadId", "agentPath"]);
        ident["spawnHistory"] = native
            .get("spawnHistory")
            .cloned()
            .unwrap_or("unknown".into());
        out["nativeIdentity"] = ident
    }
    if let Some(last) = w.get("lastActivity") {
        out["lastActivity"] = pick(last, &["at", "event", "itemType"])
    }
    let budget = build_token_budget(
        0.,
        vec![usage::observed(w)],
        "provider-observed-dispatch-limit".into(),
    );
    let a = &w["requestUsageAccounting"];
    let mut usage = pick(&budget, &["reportedTotalTokens", "usageComplete"]);
    copy(&mut usage, a, &["startedRequests", "reportedRequests"]);
    usage["pendingRequests"] = a["pendingRequests"].clone();
    usage["pending"] = (if a.is_object() {
        a["pendingRequests"].as_f64().is_some_and(|n| n != 0.)
    } else {
        w["usageAccounting"]["pending"] == true
    })
    .into();
    out["usage"] = usage;
    if let Some(p) = w.get("pendingDelivery") {
        let mut d = pick(p, &["taskId", "commit", "sourceDigest"]);
        d["declarationCount"] = rows(&p["declarations"]).len().into();
        out["pendingDelivery"] = d
    }
    for (src, key, count) in [
        (
            "pendingPeerDeliveries",
            "pendingPeerDeliveries",
            "pendingPeerDeliveryCount",
        ),
        ("exposures", "deliveryExposures", "deliveryExposureCount"),
    ] {
        out[key] = tail(&w[src], 8).into();
        out[count] = rows(&w[src]).len().into()
    }
    if let Some(stop) = w.get("writerStopUnconfirmed") {
        let mut s = pick(stop, &["at"]);
        clipped(
            &mut s,
            "reason",
            &stop["reason"],
            600,
            Some("reasonTruncated"),
        );
        out["writerStopUnconfirmed"] = s
    }
    out
}
pub(super) fn build(state: &Value, token: &Value, budget: &Value) -> Value {
    let team = &state["agentTeam"];
    let workers = rows(&team["workers"]);
    let adoptions = rows(&team["adoptions"]);
    let mut integrating = HashSet::new();
    let mut selected = BTreeSet::new();
    for (i, a) in adoptions.iter().enumerate() {
        if !matches!(a["status"].as_str(), Some("queued" | "integrating")) {
            continue;
        }
        integrating.insert(a["targetId"].as_str());
        if selected.len() < 4 {
            selected.insert(i);
        }
    }
    for i in (0..adoptions.len()).rev() {
        if selected.len() >= 8 {
            break;
        }
        selected.insert(i);
    }
    let mut visible: Vec<_> = workers.iter().enumerate().collect();
    visible.sort_by_key(|(i, w)| {
        let rank = if matches!(w["status"].as_str(), Some("running" | "preparing"))
            || w["pendingDelivery"].is_object()
            || integrating.contains(&w["id"].as_str())
        {
            1
        } else if w["status"] == "stopped" {
            3
        } else {
            2
        };
        (rank, std::cmp::Reverse(*i))
    });
    visible.truncate(4);
    visible.sort_by_key(|(i, _)| *i);
    let visible: Vec<_> = visible
        .into_iter()
        .map(|(_, w)| worker(state, w, token, integrating.contains(&w["id"].as_str())))
        .collect();
    let mut out = json!({
        "budget": budget,
        "retrieval": {
        "history":{"operation":"history","offset":0,"limit":4},
        "task":"Use history with agentId and the task historyOffset, limit 1. Full objective revisions, progress, profile source identities, summary and error are in history. For a rejected Lean check, failedCheck there identifies the submitted declaration, frozen source, environment and verifier diagnostics. It is not proof evidence.",
        "research":"History includes the full latest advisory research summary and each task researchArtifactId; use inspect-research for fixed notes.",
        "proof":"History includes deliveryId. Use inspect for exact checked declarations and evidence; overview omits declaration arrays.",
        "omissions":"Only selected members, current/next/recent tasks and recent references are shown. Use global history for omitted members and tasks; archived state is retained."
    },
    });
    if let Some(r) = team.get("researchState") {
        let mut research = pick(r, &["revision", "publishedAt"]);
        clipped(
            &mut research,
            "summary",
            &r["summary"],
            2000,
            Some("summaryTruncated"),
        );
        research["advisory"] = true.into();
        out["researchState"] = research
    }
    let routes = &team["retiredRoutes"];
    if !rows(routes).is_empty() {
        out["retiredRouteCount"] = rows(routes).len().into();
        out["retiredRoutes"] = tail(routes, 8)
            .iter()
            .map(|r| {
                let mut val = r.clone();
                clipped(&mut val, "reason", &r["reason"], 600, None);
                if let Some(refs) = r["evidenceRefs"].as_array() {
                    val["evidenceRefs"] = refs.iter().take(4).cloned().collect()
                }
                val
            })
            .collect()
    }
    if let Some(r) = team.get("completionRequested") {
        let mut val = pick(r, &["at"]);
        clipped(&mut val, "summary", &r["summary"], 800, None);
        out["completionRequested"] = val
    }
    let helpers = &team["landedHelpers"];
    if !rows(helpers).is_empty() {
        copy(&mut out, team, &["canonicalCommit"]);
        out["landedHelperCount"] = rows(helpers).len().into();
        out["landedHelpers"] = tail(helpers, 8)
            .iter()
            .map(|r| {
                let mut val = r.clone();
                clipped(&mut val, "type", &r["type"], 240, None);
                val
            })
            .collect()
    }
    out["researchArtifacts"] = tail(&team["researchArtifacts"], 8)
        .iter()
        .map(|r| pick(r, &["id", "agentId", "taskId", "commit"]))
        .collect();
    out["deliveries"] = tail(&team["deliveries"], 8)
        .iter()
        .map(|r| pick(r, &["id", "agentId", "taskId", "kind"]))
        .collect();
    out["adoptions"] = selected
        .iter()
        .map(|&i| {
            let a = &adoptions[i];
            let mut val = pick(
                a,
                &[
                    "id",
                    "deliveryId",
                    "targetId",
                    "status",
                    "expectedCommit",
                    "commit",
                ],
            );
            clipped(&mut val, "error", &a["error"], 600, Some("errorTruncated"));
            val
        })
        .collect();
    let total_tasks = workers
        .iter()
        .map(|w| rows(&w["tasks"]).len())
        .sum::<usize>();
    let visible_tasks = visible
        .iter()
        .map(|w| rows(&w["tasks"]).len())
        .sum::<usize>();
    for (k, n, shown) in [
        ("workers", workers.len(), visible.len()),
        ("tasks", total_tasks, visible_tasks),
        (
            "researchArtifacts",
            rows(&team["researchArtifacts"]).len(),
            rows(&out["researchArtifacts"]).len(),
        ),
        (
            "deliveries",
            rows(&team["deliveries"]).len(),
            rows(&out["deliveries"]).len(),
        ),
        ("adoptions", adoptions.len(), selected.len()),
    ] {
        out["totals"][k] = n.into();
        out["omissions"][k] = n.saturating_sub(shown).into()
    }
    out["workers"] = visible.into();
    out
}
