//! Check bundled candidates in newly prepared offline replay worktrees.
use super::*;
use theoremos_solver::proof;

pub(super) struct Preset<'a> {
    pub candidates: &'a Value,
    pub auto_library: bool,
}

pub(super) async fn execute(
    state: &mut Value,
    dir: &Path,
    worktree: &Path,
    output: &Path,
    env: &Env,
    lease: &Lease,
    preset: Preset<'_>,
) -> Result<u8> {
    let emit = |event, state: &Value, details| emit_to(preset.auto_library, event, state, details);
    let problem = state["problem"].clone();
    let file = worktree
        .join(problem["projectRelative"].as_str().unwrap())
        .join("Submission.lean");
    let state_file = dir.join("state.json");
    let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    state["phase"] = "running".into();
    state["threadId"] = if preset.auto_library {
        "auto-library-preset-candidates"
    } else {
        "tutorial-preset-candidates"
    }
    .into();
    state["solveStartedAt"] = started.into();
    let mut evaluation = json!({"status":"skipped","reason":"proof_incomplete"});
    for (index, candidate) in preset
        .candidates
        .as_array()
        .ok_or("math_tutorial_candidates_missing")?
        .iter()
        .enumerate()
    {
        let n = index + 1;
        state["turns"] = n.into();
        state["dispatchCounts"] = json!({"proof":n});
        state["candidate"] = json!({"operation":"direct","status":"completed","worktree":worktree,
            "problemReceiptDigest":problem["receiptDigest"],"provenance":{"workerId":"solver","threadId":state["threadId"]}});
        if preset.auto_library {
            state["usage"] = json!({"inputTokens":0,"outputTokens":0,"totalTokens":0});
            state["usageAccounting"] =
                json!({"startedTurns":n,"reportedTurns":n,"pending":false,"incomplete":false});
        } else {
            state["usageAccounting"] =
                json!({"startedTurns":n,"reportedTurns":0,"pending":false,"incomplete":true});
            state["tokenBudget"] = json!({"maxTotalTokens":0,"enforcement":"provider-observed-dispatch-limit","status":"unlimited","reportedTotalTokens":null,"usageComplete":false,"overrunTokens":null});
        }
        write(&state_file, state, 0o600, lease)?;
        emit(
            if preset.auto_library {
                "auto_library_candidate"
            } else {
                "tutorial_candidate"
            },
            state,
            json!({"source":"preset-replay","attempt":n}),
        );
        write_bytes(
            &file,
            candidate
                .as_str()
                .ok_or("math_tutorial_candidate_invalid")?
                .as_bytes(),
            0o600,
            lease,
        )?;
        let check = proof::check(&problem, worktree, &json!(env), Duration::ZERO).await?;
        emit(
            "proof_checked",
            state,
            json!({"passed":check["passed"],"commit":check["commit"]}),
        );
        state["check"] = check.clone();
        state["verificationCheckpoints"] = json!([]);
        state["failures"] = json!([]);
        write(&state_file, state, 0o600, lease)?;
        if check["passed"] == true {
            state["phase"] = "evaluating".into();
            write(&state_file, state, 0o600, lease)?;
            evaluation = proof::evaluate(&problem, &check, &json!(env), Duration::ZERO).await?;
            break;
        }
        if check["verification"]["status"] != "failed" {
            evaluation = json!({"status":"error","reason":"math_verifier_unavailable"});
            break;
        }
    }
    let finished = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64;
    let wall = finished.saturating_sub(started);
    state["solveFinishedAt"] = finished.into();
    state["solveWaitingMs"] = 0.into();
    state["phase"] = "finished".into();
    write(&state_file, state, 0o600, lease)?;
    let verdict = theoremos_solver::research::conclusion(serde_json::from_value(
        json!({"aborted":false,"evaluation":evaluation["status"],"limited":false}),
    )?);
    let passed = state["check"]["passed"] == true;
    write(
        output,
        &json!({
            "schema":"deepscientist.math.run.v2", "runId":state["runId"], "problemId":problem["contract"]["problemId"],
            "stateFile":state_file,"status":verdict["status"],"run_outcome":verdict["status"],"turns":state["turns"],
            "dispatchCounts":state["dispatchCounts"],"tokenBudget":state["tokenBudget"],"evaluator":evaluation,
            "completion_signal_valid":evaluation["status"]=="passed","solver_ready_receipt_valid":passed,
            "solution_commit":passed.then_some(&state["check"]["commit"]),"solveWallMs":wall,"solveExecutionMs":wall,"solveWaitingMs":0,
        }),
        0o600,
        lease,
    )?;
    emit(
        "finished",
        state,
        json!({"status":verdict["status"],"output":output}),
    );
    Ok(verdict["code"].as_u64().unwrap() as u8)
}
