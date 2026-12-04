use super::*;
use std::collections::HashMap;
use theoremos_solver::budget::{BudgetObservation, build_token_budget};

const MAX_SAFE: f64 = 9_007_199_254_740_991.;
fn count(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|v| v.fract() == 0. && (0.0..=MAX_SAFE).contains(v))
}
fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}
pub(crate) fn tokens(usage: &Value) -> Option<f64> {
    count(&usage["totalTokens"]).or_else(|| {
        let total = count(&usage["inputTokens"])? + count(&usage["outputTokens"])?;
        (total <= MAX_SAFE).then_some(total)
    })
}
pub(super) fn observed(record: &Value) -> BudgetObservation {
    let r = &record["requestUsageAccounting"];
    let t = &record["usageAccounting"];
    let (started, reported, pending, incomplete) = if r.is_object() {
        (
            number(&r["startedRequests"]),
            number(&r["reportedRequests"]),
            number(&r["pendingRequests"]),
            r["incomplete"] == true,
        )
    } else {
        (
            t["startedTurns"]
                .as_f64()
                .unwrap_or_else(|| number(&record["turns"])),
            number(&t["reportedTurns"]),
            f64::from(t["pending"] == true),
            t["incomplete"] == true,
        )
    };
    BudgetObservation {
        started,
        reported,
        pending,
        incomplete,
        requests: r.is_object(),
        tokens: tokens(&record["usage"]),
    }
}
fn aggregate(records: &[&Value]) -> Value {
    let mut usage = json!({});
    for r in records {
        for (key, v) in r["usage"].as_object().into_iter().flatten() {
            let Some(n) = count(v) else { continue };
            if usage.get(key).is_some_and(Value::is_null) {
                continue;
            }
            let total = number(&usage[key]) + n;
            usage[key] = if total <= MAX_SAFE {
                json!(total)
            } else {
                Value::Null
            };
        }
    }
    usage
}
fn receipts(records: &[&Value]) -> Value {
    let mut unique: Vec<&Value> = Vec::new();
    let mut index = HashMap::<&str, usize>::new();
    let (mut duplicates, mut unidentified, mut unknown) = (0, 0., 0);
    for &r in records {
        let a = &r["requestUsageAccounting"];
        let entries = rows(&a["receipts"]);
        if (a.is_null()
            && r["usageAccounting"]["startedTurns"]
                .as_f64()
                .unwrap_or_else(|| number(&r["turns"]))
                > 0.)
            || a["nativeUsageObserved"] == true
        {
            unknown += 1
        }
        unidentified += (number(&a["startedRequests"]) - entries.len() as f64).max(0.);
        for receipt in entries {
            if !(0.0..=MAX_SAFE).contains(&number(&receipt["startedAt"])) {
                continue;
            }
            let key = receipt["requestId"].as_str().unwrap_or_default();
            let time = |r: &Value| {
                r["settledAt"]
                    .as_f64()
                    .unwrap_or_else(|| number(&r["startedAt"]))
            };
            if let Some(&i) = index.get(key) {
                duplicates += 1;
                if time(receipt) > time(unique[i]) {
                    unique[i] = receipt
                }
            } else {
                index.insert(key, unique.len());
                unique.push(receipt)
            }
        }
    }
    let (mut reported, mut pending, mut missing) = (0, 0, 0);
    let mut reasons = json!({});
    for r in &unique {
        match r["status"].as_str() {
            Some("reported") => reported += 1,
            Some("pending") => pending += 1,
            Some("missing") => {
                missing += 1;
                let key = r["missingReason"].as_str().unwrap_or("unknown");
                reasons[key] = (reasons[key].as_u64().unwrap_or_default() + 1).into();
            }
            _ => (),
        }
    }
    json!({
        "observedRequests": unique.len(),
        "reportedRequests": reported,
        "pendingRequests": pending,
        "missingRequests": missing,
        "missingReasons": reasons,
        "unidentifiedHistoricalRequests": unidentified,
        "nativeRecordsWithUnknownRequests": unknown,
        "duplicateReceiptRecords": duplicates,
    })
}

pub(super) fn summarize(report: &mut Value, state: &Value) {
    let team = state["researchDelegation"]["mode"] == "team";
    let scouts = rows(&state["portfolioExploration"]["scouts"]);
    let initial = state["workers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(std::slice::from_ref(state));
    let records: Vec<_> = initial
        .iter()
        .chain(rows(&state["agentTeam"]["workers"]))
        .chain(scouts)
        .collect();
    if team || !scouts.is_empty() {
        report["usage"] = aggregate(&records)
    } else {
        copy(report, state, &["usage"])
    }
    report["requestUsage"] = receipts(&records);
    let limit = state["tokenBudget"]["maxTotalTokens"]
        .as_f64()
        .unwrap_or_else(|| number(&state["agentTeam"]["hostLimits"]["maxTotalTokens"]));
    let enforcement = state["tokenBudget"]["enforcement"]
        .as_str()
        .unwrap_or("provider-observed-dispatch-limit");
    report["tokenBudget"] = build_token_budget(
        limit,
        records.into_iter().map(observed).collect(),
        enforcement.into(),
    );
}
