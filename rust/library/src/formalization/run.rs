//! Recover authoring state and calculate the same token, candidate and role counts on resume.
use super::{Result, text};
use crate::{
    catalog::hash,
    io,
    knowledge::{archive::arr, schema::parse_root},
};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use theoremos_lean::configuration::canonical_json;
use theoremos_solver::budget::{BudgetObservation, build_token_budget};

const MAX_SAFE: f64 = 9_007_199_254_740_991.;
fn count(v: &Value) -> Option<f64> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=MAX_SAFE).contains(n))
}
fn reported(usage: &Value) -> Option<f64> {
    count(&usage["totalTokens"]).or_else(|| {
        let sum = count(&usage["inputTokens"])? + count(&usage["outputTokens"])?;
        (sum <= MAX_SAFE).then_some(sum)
    })
}
pub fn observation(record: &Value) -> BudgetObservation {
    let (account, requests) = if let Some(account) = record.get("requestUsageAccounting") {
        (account, true)
    } else {
        (&record["usageAccounting"], false)
    };
    let number = |key: &str| account[key].as_f64().unwrap_or(0.);
    BudgetObservation {
        started: if requests {
            number("startedRequests")
        } else {
            number("startedTurns")
        },
        reported: if requests {
            number("reportedRequests")
        } else {
            number("reportedTurns")
        },
        pending: if requests {
            number("pendingRequests")
        } else {
            f64::from(account["pending"] == true)
        },
        incomplete: account["incomplete"] == true,
        requests,
        tokens: reported(&record["usage"]),
    }
}
pub fn configurations(r: &Value) -> Vec<&Value> {
    let mut roles = vec![r];
    if let Some(w) = r.get("workflow") {
        roles.extend([&w["planner"], &w["backtranslator"]]);
        roles.extend(arr(&w["reviewers"]))
    }
    roles
}
pub fn config_digest(role: &Value) -> String {
    let identity = Value::Object(
        ["model", "effort", "profile", "executable", "agentHarness"]
            .iter()
            .filter_map(|&k| Some((k.to_owned(), role.get(k)?.clone())))
            .collect(),
    );
    hash(&canonical_json(&identity))
}
pub fn read(directory: &Path) -> Result<Option<Value>> {
    let file = io::resolve(&directory.join("state.json"))?;
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let raw = io::text(&file, 8_000_000)?;
    let v = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    parse_root("formalizationState", &v)
        .map(Some)
        .ok_or_else(|| "formalization_state_invalid".into())
}
pub fn resume(state: &mut Value, now: u64) {
    if let Some(active) = state["activeSince"].as_f64() {
        state["elapsedMs"] =
            (state["elapsedMs"].as_f64().unwrap_or(0.) + (now as f64 - active).max(0.)).into();
    }
    state.as_object_mut().unwrap().shift_remove("activeSince");
    for record in state["sessions"].as_array_mut().unwrap() {
        if record["usageAccounting"]["pending"] == true {
            record["usageAccounting"]["pending"] = false.into();
            if record.get("requestUsageAccounting").is_none() {
                record["usageAccounting"]["incomplete"] = true.into()
            }
        }
        if let Some(account) = record.get_mut("requestUsageAccounting")
            && account["pendingRequests"].as_f64().unwrap_or(0.) > 0.
        {
            if let Some(receipts) = account.get_mut("receipts").and_then(Value::as_array_mut) {
                for receipt in receipts.iter_mut().filter(|v| v["status"] == "pending") {
                    receipt["status"] = "missing".into();
                    receipt["outcome"] = "interrupted".into();
                    receipt["missingReason"] = "resumed-without-receipt".into();
                    receipt["settledAt"] = now.into();
                }
            }
            account["pendingRequests"] = 0.into();
            account["incomplete"] = true.into();
        }
    }
}
pub fn summarize(directory: &Path, r: &Value, state: &Value) -> Value {
    let sessions = arr(&state["sessions"]);
    let upstream = !sessions.is_empty()
        && sessions
            .iter()
            .all(|v| v.get("requestUsageAccounting").is_some());
    let enforcement = if upstream {
        "provider-observed-upstream-request-limit"
    } else {
        "provider-observed-dispatch-limit"
    };
    let budget = build_token_budget(
        r["maxTotalTokens"].as_f64().unwrap_or(0.),
        sessions.iter().map(observation).collect(),
        enforcement.to_owned(),
    );
    let mut report = json!({"status":state["status"],"directory":directory,"rounds":state["rounds"],"modelInvoked":r["execution"]=="model"&&sessions.iter().any(|s|s["turns"].as_f64().unwrap_or(0.)>0.),"tokenBudget":budget});
    if r["statementOnly"] == true {
        report["statementOnly"] = true.into();
        report["proofVerified"] = false.into()
    }
    let planned = r.get("workflow").is_some();
    if planned || r["reviewMode"] == "direct" {
        report["candidateSelection"] = if planned {
            r["workflow"]["candidateSelection"].clone()
        } else {
            "first-compiled".into()
        };
        report["candidatesTried"] = state
            .get("generatedCandidates")
            .cloned()
            .unwrap_or_else(|| 0.into());
        report["firstCandidateApproved"] = (state["status"] == "approved"
            && state["generatedCandidates"].as_f64() == Some(1.))
        .into();
        report["roleTurns"] = json!({});
        for role in ["plan", "generate", "backtranslate", "compare", "refute"] {
            if !planned && role != "generate"
                || role == "refute" && r.get("falsification").is_none()
            {
                continue;
            }
            let turns = sessions
                .iter()
                .filter(|s| s["role"] == role)
                .map(|s| s["turns"].as_f64().unwrap_or(0.))
                .sum::<f64>();
            report["roleTurns"][role] = json!(turns);
        }
        if planned {
            report["distinctModelConfigurations"] = configurations(r)
                .into_iter()
                .map(config_digest)
                .collect::<HashSet<_>>()
                .len()
                .into()
        }
    }
    if !text(&state["error"]).is_empty() {
        report["error"] = state["error"].clone()
    }
    report
}
