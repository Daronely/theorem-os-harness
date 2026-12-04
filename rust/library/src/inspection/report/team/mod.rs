//! Summarize the archived native-team state and any saved contribution assessment.
mod overview;
use super::*;
use theoremos_solver::budget::{TeamBudgetInput, project_team_budget};

fn tail(v: &Value, limit: usize) -> &[Value] {
    let a = rows(v);
    &a[a.len().saturating_sub(limit)..]
}
fn pick_list(v: &Value, keys: &[&str]) -> Value {
    rows(v).iter().map(|r| pick(r, keys)).collect()
}
fn team_budget(state: &Value, token: &Value, task: Option<(&Value, bool)>) -> Value {
    let team = &state["agentTeam"];
    let (t, unavailable) = task.unwrap_or((&Value::Null, false));
    let usage = t["id"].as_str().and_then(|id| state["taskUsage"].get(id));
    project_team_budget(TeamBudgetInput {
        token_budget: token.clone(),
        max_turns: team["hostLimits"]["maxTurns"].as_f64(),
        turns: state["turns"].as_f64().unwrap_or_default(),
        reserve_tokens: team["leadReserve"]["tokens"].as_f64().unwrap_or_default(),
        reserve_turns: team["leadReserve"]["turns"].as_f64().unwrap_or_default(),
        task_id: t["id"].as_str().map(str::to_owned),
        task_token_limit: t["budget"]["tokens"].as_f64(),
        task_turn_limit: t["budget"]["turns"].as_f64(),
        task_turns: t["turns"].as_f64().unwrap_or_default(),
        task_tokens: usage.map_or(Some(0.), usage::tokens),
        task_usage_unavailable: unavailable,
    })
}
fn string_fields(v: &Value, required: &[&str], optional: &[&str]) -> Option<Value> {
    if !v.is_object()
        || !required.iter().all(|k| v[k].is_string())
        || !optional
            .iter()
            .all(|k| v.get(k).is_none_or(Value::is_string))
    {
        return None;
    }
    let mut object = pick(v, required);
    copy(&mut object, v, optional);
    Some(object)
}
fn list_of(v: &Value, f: impl Fn(&Value) -> Option<Value>) -> Option<Value> {
    Some(
        v.as_array()?
            .iter()
            .map(f)
            .collect::<Option<Vec<_>>>()?
            .into(),
    )
}
fn strings(v: &Value) -> Option<Value> {
    list_of(v, |i| i.is_string().then(|| i.clone()))
}
fn saved(input: &Value) -> Option<Value> {
    if input["schema"] != "theorem-os.team-contributions.v1"
        || input["evidence"] != "recorded-source-and-kernel-references"
    {
        return None;
    }
    let mut out = string_fields(input, &["schema", "evidence", "runId"], &["finalCommit"])?;
    out["unavailableDeliveries"] = strings(&input["unavailableDeliveries"])?;
    out["adoptions"] = list_of(&input["adoptions"], |r| {
        string_fields(r, &["id", "deliveryId", "targetId", "status"], &["commit"])
    })?;
    out["advisoryMessages"] = list_of(&input["advisoryMessages"], |r| {
        string_fields(r, &["id", "from", "to", "status", "encoding"], &["text"])
    })?;
    out["declarations"] = list_of(&input["declarations"], |r| {
        let mut row = string_fields(
            r,
            &[
                "deliveryId",
                "agentId",
                "taskId",
                "file",
                "name",
                "sourceCommit",
            ],
            &["declarationDigest", "kind"],
        )?;
        if r.get("kind").is_some() && r["kind"] != "definition" {
            return None;
        }
        if let Some(n) = r.get("objectiveRevision") {
            if !n.as_f64().is_some_and(|n| n > 0. && n.fract() == 0.) {
                return None;
            }
            row["objectiveRevision"] = n.clone()
        }
        for k in ["adoptionIds", "forwardedFrom"] {
            row[k] = strings(&r[k])?
        }
        row["targets"] = list_of(&r["targets"], |t| {
            if !matches!(
                t["relation"].as_str(),
                Some(
                    "direct"
                        | "indirect"
                        | "referenced"
                        | "target-proof"
                        | "not-referenced"
                        | "unknown"
                )
            ) {
                return None;
            }
            string_fields(t, &["file", "name", "relation"], &["receiptId", "reason"])
        })?;
        Some(row)
    })?;
    Some(out)
}
pub(super) fn add(report: &mut Value, state: &Value, result: &Value) {
    if state["researchDelegation"]["mode"] != "team" {
        return;
    }
    let team = &state["agentTeam"];
    let token = &report["tokenBudget"];
    let mut budget = team_budget(state, token, None);
    budget["turnLimitKnown"] = team["hostLimits"].is_object().into();
    let overview = overview::build(state, token, &budget);
    let mut out = json!({
        "evidence": "recorded-not-replayed",
        "control": "agent-organized",
        "budget": budget,
        "overview": overview,
        "events": rows(&team["events"]),
        "adoptions": rows(&team["adoptions"]),
        "originalProblemAcceptance": "see-final-evaluation",
    });
    copy(&mut out, &state["researchDelegation"], &["maxAgents"]);
    if let Some(ctrl) = team.get("nativeControl") {
        let mut native = json!({});
        field(&mut native, "status", ctrl["rootAgent"].get("status"));
        field(&mut native, "writerStop", ctrl.get("rootWriterStop"));
        field(
            &mut native,
            "runtimeConfiguration",
            ctrl.get("rootRuntimeConfiguration"),
        );
        out["native"] = native;
    }
    out["workers"] = rows(&team["workers"])
        .iter()
        .map(|w| {
            let mut item = pick(
                w,
                &["id", "status", "turns", "threadId", "writerStopUnconfirmed"],
            );
            if let Some(n) = w.get("native") {
                let mut native = pick(
                    n,
                    &[
                        "status",
                        "lastOutcome",
                        "writerStop",
                        "runtimeConfiguration",
                    ],
                );
                native["spawnHistory"] = n.get("spawnHistory").cloned().unwrap_or("unknown".into());
                item["native"] = native;
            }
            item["tasks"] = pick_list(
                &w["tasks"],
                &["id", "message", "status", "summary", "error", "deliveryId"],
            );
            item
        })
        .collect();
    out["deliveries"] = pick_list(&team["deliveries"], &["id", "agentId", "taskId"]);
    if team["transport"] == "native-agent-control" {
        let matched = result_matches(state, result);
        let archived = matched
            .then(|| saved(&result["teamContributions"]))
            .flatten()
            .filter(|v| {
                v["runId"] == state["runId"]
                    && (!nonempty(&v["finalCommit"])
                        || v["finalCommit"] == result["solution_commit"])
            });
        out["contributions"] = archived.unwrap_or_else(|| {
            crate::knowledge::contribution_report(
                state,
                if matched {
                    &result["evaluator"]
                } else {
                    &Value::Null
                },
            )
        });
    }
    report["agentTeam"] = out;
}
