//! Reconstruct comparison rows from the frozen protocol and persisted run records.
use super::*;
use std::collections::HashSet;
use theoremos_solver::{
    archive,
    budget::{BudgetObservation, build_token_budget},
    receipts,
};

fn count(v: &Value) -> Option<f64> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && (0.0..=9_007_199_254_740_991.).contains(n))
}
fn tokens(v: &Value) -> Option<f64> {
    count(&v["totalTokens"]).or_else(|| {
        count(&json!(
            count(&v["inputTokens"])? + count(&v["outputTokens"])?
        ))
    })
}
fn usage(state: &Value) -> Value {
    let mut solver = state.clone();
    if solver.get("id").is_none() {
        solver["id"] = "solver".into();
    }
    let workers = state["workers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(&solver));
    let value = |v: &Value| v.as_f64().unwrap_or_default();
    let mut missing = vec![];
    let mut observed = vec![];
    for w in workers {
        let t = &w["usageAccounting"];
        let r = &w["requestUsageAccounting"];
        let usage = tokens(&w["usage"]);
        let requests = !r.is_null();
        let started = if requests {
            value(&r["startedRequests"])
        } else {
            t["startedTurns"]
                .as_f64()
                .unwrap_or_else(|| value(&w["turns"]))
        };
        let incomplete = if requests {
            r["incomplete"] == true
        } else {
            t["incomplete"] == true
        };
        let attempted = if requests {
            started > 0. || incomplete
        } else {
            value(&w["turns"]) > 0. || w["error"].as_str().is_some_and(|s| !s.is_empty())
        };
        if attempted && usage.is_none() {
            missing.push(w["id"].clone());
        }
        observed.push(BudgetObservation {
            started,
            requests,
            incomplete,
            tokens: usage,
            reported: if requests {
                value(&r["reportedRequests"])
            } else {
                value(&t["reportedTurns"])
            },
            pending: if requests {
                value(&r["pendingRequests"])
            } else {
                f64::from(t["pending"] == true)
            },
        });
    }
    let recorded = &state["tokenBudget"];
    let budget = if recorded.is_null() {
        Value::Null
    } else {
        build_token_budget(
            value(&recorded["maxTotalTokens"]),
            observed,
            recorded["enforcement"]
                .as_str()
                .unwrap_or("provider-observed-dispatch-limit")
                .into(),
        )
    };
    let worker_count = state.get("workerCount").cloned().unwrap_or(1.into());
    let complete = Some(workers.len() as f64) == worker_count.as_f64()
        && missing.is_empty()
        && if budget.is_null() {
            tokens(&state["usage"]).is_some()
        } else {
            budget["usageComplete"] == true
        };
    let reported = if budget.is_null() {
        json!(tokens(&state["usage"]))
    } else {
        budget["reportedTotalTokens"].clone()
    };
    let mut result = json!({
        "tokenBudget": budget,
        "workerCount": worker_count,
        "observedWorkerCount": workers.len(),
        "missingUsageWorkers": missing,
        "usageComplete": complete,
        "reportedTotalTokens": reported,
        "totalTokens": if complete{reported}else{Value::Null},
    });
    present(&mut result, state, &["turns", "dispatchCounts", "usage"]);
    result
}
fn input(file: &Path) -> Result<Value> {
    if !file.try_exists().map_err(err)? {
        return Err(format!(
            "ENOENT: no such file or directory, open '{}'",
            file.display()
        ));
    }
    read(file)
}
fn observation(output: &Path) -> Result<(Value, Value)> {
    let file = if output.file_name().is_some_and(|n| n == "state.json") {
        output.to_owned()
    } else {
        Path::new(&format!("{}.runtime", output.display())).join("state.json")
    };
    let state = archive::parse(&input(&file)?)?;
    let result = if output != file && output.try_exists().map_err(err)? {
        let result = input(output)?;
        if result["schema"] != "deepscientist.math.run.v2"
            || result["runId"] != state["runId"]
            || result["stateFile"]
                .as_str()
                .map(|s| io::absolute(Path::new(s)))
                .transpose()?
                .as_ref()
                != Some(&file)
        {
            return Err("math_inspect_result_identity_mismatch".into());
        }
        result
    } else {
        Value::Null
    };
    Ok((state, result))
}
fn row(plan: &Value, job: &Value, batch: &Value) -> Result<Value> {
    let execution = rows(&batch["jobs"])
        .iter()
        .find(|b| b.get("launch") == job.get("launch"))
        .unwrap_or(&Value::Null);
    let output = io::absolute(Path::new(
        job["output"]
            .as_str()
            .ok_or("invalid comparison job output")?,
    ))?;
    let elapsed = |k: &str| {
        chrono::DateTime::parse_from_rfc3339(execution[k].as_str()?)
            .ok()
            .map(|d| d.timestamp_millis())
    };
    let wall = elapsed("startedAt")
        .zip(elapsed("finishedAt"))
        .and_then(|(a, b)| (b >= a).then_some(b - a));
    let mut r = json!({
        "status": "missing",
        "accepted": false,
        "turns": null,
        "dispatches": null,
        "solveWallMs": null,
        "sourceSnapshot": null,
        "comparisonIdentityMatches": null,
        "currentObservation": null,
        "knowledgeFunnel": null,
        "totalTokens": null,
        "usageComplete": false,
        "overrunTokens": null,
        "tokenBudget": null,
        "missingUsageWorkers": [],
        "workerErrors": [],
        "wallMs": wall,
        "batchStatus": execution["status"],
        "signal": execution["signal"],
        "batchError": execution["error"],
        "exitCode": execution["exitCode"],
        "result": job["output"],
    });
    present(
        &mut r,
        job,
        &["arm", "repetition", "researchSkill", "commonResearchSkill"],
    );
    present(&mut r, execution, &["log"]);
    let input = observation(&output);
    let (state, result) = match input {
        Ok(pair) => pair,
        Err(e) => {
            if output.exists()
                || Path::new(&format!("{}.runtime/state.json", output.display())).exists()
            {
                r["status"] = "invalid".into();
            }
            failure(&mut r, &e);
            return Ok(r);
        }
    };
    r["sourceSnapshot"] = json!({
        "schema": "theoremos.run-observation.v1",
        "runId": state["runId"],
        "stateDigest": digest(&state),
        "resultDigest": if result.is_null(){Value::Null}else{digest(&result).into()},
    });
    let status = if state["phase"] != "finished" {
        "unfinished"
    } else {
        result["status"].as_str().unwrap_or("missing")
    };
    let accepted = receipts::recorded_local(&state, &result);
    let max = state["tokenBudget"]["maxTotalTokens"]
        .as_f64()
        .unwrap_or_default();
    let mut observation = json!({
        "status": status,
        "localAcceptanceEvidenceMatches": accepted,
        "maxTotalTokens": max,
        "solutionCommit": result["solution_commit"],
    });
    present(
        &mut observation,
        &state,
        &["runId", "phase", "turns", "model", "effort"],
    );
    r["currentObservation"] = observation;
    let usage = usage(&state);
    let cfg = &plan["configuration"];
    let workers = if plan["moduleExperiment"].is_null()
        && (job["arm"] == "single" || job["arm"] == "skill")
    {
        Some(1.)
    } else {
        cfg["workers"].as_f64()
    };
    let coordination = if !plan["moduleExperiment"].is_null() || job["arm"] == "cooperative" {
        "cooperative"
    } else {
        "independent"
    };
    let expected_limit = cfg["maxTotalTokens"].as_f64().unwrap_or_default();
    let bound = policy::state_identity(plan, job, &state);
    let defect = if let Err(ref e) = bound {
        e.as_str()
    } else if state["agentHarness"] != job["agentHarness"] {
        "comparison_harness_identity_mismatch"
    } else if state["problem"]["receiptDigest"] != job["receiptDigest"]
        || ["taskDigest", "buildDigest", "environmentDigest"]
            .iter()
            .any(|k| state.get(k) != plan.get(k))
        || state.get("methodDigest") != job.get("methodDigest")
        || state.get("knowledgeDigest") != plan["knowledge"].get("digest")
        || state["evaluatorDigest"] != sha("host-default")
        || ["model", "effort"]
            .iter()
            .any(|k| state.get(k) != cfg.get(k))
        || Some(state["workerCount"].as_f64().unwrap_or(1.)) != workers
        || state["coordination"].as_str().unwrap_or("cooperative") != coordination
    {
        "comparison_run_identity_mismatch"
    } else if state["researchMode"].as_str().unwrap_or("legacy")
        != if job["researchSkill"].is_null() {
            "legacy"
        } else {
            "skill"
        }
        || state["researchSkill"] != job["researchSkill"]
    {
        "comparison_skill_identity_mismatch"
    } else if state["commonResearchSkill"] != job["commonResearchSkill"] {
        "comparison_common_guidance_identity_mismatch"
    } else if max != expected_limit {
        "comparison_token_budget_mismatch"
    } else {
        ""
    };
    r["comparisonIdentityMatches"] = defect.is_empty().into();
    if !defect.is_empty() {
        r["status"] = "invalid".into();
        failure(&mut r, defect);
        let mut history = usage;
        history["comparisonEligible"] = false.into();
        history["identityError"] = defect.into();
        history["status"] = status.into();
        history["expectedEnvironmentDigest"] = plan["environmentDigest"].clone();
        history["observedEnvironmentDigest"] = state["environmentDigest"].clone();
        r["historicalObservation"] = history;
        return Ok(r);
    }
    present(
        &mut r,
        &usage,
        &[
            "turns",
            "usage",
            "dispatchCounts",
            "missingUsageWorkers",
            "tokenBudget",
            "usageComplete",
            "totalTokens",
        ],
    );
    r["dispatches"] = r["turns"].clone();
    r["accepted"] = accepted.into();
    r["status"] = status.into();
    if let (Some(a), Some(b)) = (
        count(&state["solveStartedAt"]),
        count(&state["solveFinishedAt"]),
    ) && b >= a
    {
        r["solveWallMs"] = json!(b - a);
    }
    let budget = &usage["tokenBudget"];
    r["overrunTokens"] = if !budget["overrunTokens"].is_null() {
        budget["overrunTokens"].clone()
    } else {
        json!(r["totalTokens"].as_f64().map(|n| if expected_limit > 0. {
            (n - expected_limit).max(0.)
        } else {
            0.
        }))
    };
    let mut worker_errors = vec![];
    for w in rows(&state["workers"]) {
        if let Some(msg) = w["error"].as_str().filter(|s| !s.is_empty()) {
            worker_errors.push(json!({"id":w["id"],"error":msg,"category":category(msg)}));
        }
    }
    r["workerErrors"] = worker_errors.into();
    if status == "evaluated_passed" && !accepted {
        failure(&mut r, "comparison_acceptance_evidence_incomplete");
    } else if let Some(e) = result["reason"].as_str() {
        failure(&mut r, e);
    }
    if state["knowledgeDigest"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
    {
        r["knowledgeFunnel"] = funnel::report(&state, &plan["knowledge"]["mode"]);
    }
    Ok(r)
}
fn failure(r: &mut Value, e: &str) {
    r["error"] = e.into();
    if !e.is_empty() {
        r["failureCategory"] = category(e).into();
    }
}
use theoremos_library::inspection::category::category;
pub fn current(directory: &Path, plan: &Value) -> Result<Value> {
    policy::dataset(plan, directory)?;
    policy::strategy(plan)?;
    let target = vec![plan["problem"].clone()];
    let knowledge = knowledge::check(
        directory,
        plan.get("knowledge"),
        plan["problem"].as_str(),
        plan["knowledgeTargetNames"].as_array().unwrap_or(&target),
    )?;
    let variants = experiment::describe(plan)?;
    policy::providers(plan)?;
    let batch_file = directory.join("batch.json");
    let batch = if batch_file.try_exists().map_err(err)? {
        read(&batch_file)?
    } else {
        Value::Null
    };
    let runs = rows(&plan["jobs"])
        .iter()
        .map(|job| row(plan, job, &batch))
        .collect::<Result<Vec<_>>>()?;
    let enforcements: HashSet<_> = runs
        .iter()
        .map(|r| {
            r["tokenBudget"]["enforcement"]
                .as_str()
                .unwrap_or("unknown")
        })
        .collect();
    let skill = !plan["skillBaseline"].is_null();
    let common = !plan["commonResearchSkill"].is_null();
    let comparison_kind = if variants.is_some() {
        "module-plan"
    } else if common {
        "research-strategy"
    } else if skill {
        "system-mode"
    } else {
        "coordination"
    };
    let names = variants.as_ref().map_or_else(
        || {
            vec![
                json!(if skill { "skill" } else { "single" }),
                json!("independent"),
                json!("cooperative"),
            ]
        },
        |e| {
            rows(&e["variants"])
                .iter()
                .map(|v| v["id"].clone())
                .collect()
        },
    );
    let mut report = json!({
        "schema": "deepscientist.math.comparison-report.v1",
        "evidence": "recorded-not-replayed",
        "generatedAt": now(),
        "sourcePlanDigest": digest(plan),
        "sourceBatchDigest": digest(&batch),
        "official": false,
        "comparisonKind": comparison_kind,
        "tokenAccounting": "provider-reported-all-roles",
        "tokenBudgetEnforcement": if enforcements.len()==1{enforcements.iter().next().unwrap()}else{"mixed"},
        "budgetNote": "Each run records whether the shared allowance gates dispatches or upstream requests. In-flight work may exceed it; missing usage prevents complete token or cost comparisons.",
        "totals": totals(&runs,&names),
        "runs": runs,
    });
    present(
        &mut report,
        plan,
        &[
            "problem",
            "configuration",
            "sourceCommit",
            "taskDigest",
            "buildDigest",
            "environmentDigest",
            "dataset",
            "sourceProblem",
            "leanTask",
            "sourceCommitKind",
            "skillBaseline",
            "commonResearchSkill",
            "commonProviderProfile",
            "agentHarness",
        ],
    );
    if let Some(knowledge) = knowledge {
        report["knowledge"] = knowledge;
    }
    if let Some(metadata) = policy::metadata(plan) {
        report["provider"] = metadata.clone();
    }
    if skill {
        report["guidanceComparison"] = if common {
            json!({
                "commonGuidanceFrozen": true,
                "strategyIsolation": true,
                "isolationScope": "shared-mathematical-guidance-with-host-policy-as-treatment",
                "protocolDifferencesCounted": true,
                "capabilities": "same-frozen-runtime-and-tools-not-provider-certified",
                "note": "Every planned arm is configured to load the identical pinned mathematical skill and shared method/tool context. Differences are host research/coordination policy, assignment facts and delivery protocols; their cost is part of the treatment. Native child delegation is disabled. Runtime identity checks do not replace provider execution evidence or establish an efficiency gain.",
            })
        } else {
            json!({
                "commonGuidanceFrozen": false,
                "strategyIsolation": false,
                "note": "The skill researcher and legacy coordination arms receive different research instructions and protocols. This compares complete system modes under shared model, tool, environment and total-token settings; it does not isolate a coordination algorithm. A strategy experiment still requires equal frozen mathematical guidance and matched capability checks.",
            })
        };
    }
    if let Some(experiment) = variants {
        report["pairedComparisons"] = experiment::pairs(&experiment, &runs);
        report["moduleExperiment"] = experiment;
    }
    report["reportHash"] = digest(&report).into();
    Ok(report)
}
