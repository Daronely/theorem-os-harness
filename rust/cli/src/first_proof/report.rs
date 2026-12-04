use super::*;
use std::collections::HashSet;
use theoremos_solver::receipts;

fn observation(path: &Path, id: &str, p: &Problem, catalog: &Catalog) -> Value {
    let mut status = json!({"problemId":p.id(),"caseId":id,"status":"invalid","validCase":false,"started":null,"attempted":null,"accepted":false});
    let checked = (|| -> Result<()> {
        if !case::valid_id(id) {
            return Err("first_proof_case_id_invalid".into());
        }
        io::canonical(path)?;
        let plan = case::validate(path, catalog, p, id)?;
        status["validCase"] = true.into();
        let file = Path::new(s(&plan["resultFile"]));
        let runtime = path.join("result.json.runtime/state.json");
        if !file.try_exists().map_err(err)? && !runtime.try_exists().map_err(err)? {
            status["status"] = "not_started".into();
            status["started"] = false.into();
            status["attempted"] = false.into();
            return Ok(());
        }
        let state = json_file(&runtime, usize::MAX)?;
        let state = theoremos_solver::archive::parse(&state)?;
        let result = if file.try_exists().map_err(err)? {
            let r = json_file(file, usize::MAX)?;
            if r["schema"] != "deepscientist.math.run.v2"
                || r["runId"] != state["runId"]
                || io::absolute(Path::new(s(&r["stateFile"])))? != runtime
            {
                return Err("math_inspect_result_identity_mismatch".into());
            }
            r
        } else {
            Value::Null
        };
        let problem = theoremos_library::problem::read(
            Path::new(s(&plan["workspaceRoot"])),
            Path::new(s(&plan["receiptFile"])),
            &std::env::vars().collect(),
        )?;
        if state["problem"] != problem
            || state["taskDigest"] != plan["taskDigest"]
            || state["buildDigest"] != plan["buildDigest"]
            || state["evaluatorDigest"] != sha("host-default")
            || !result.is_null() && result["problemId"] != problem["contract"]["problemId"]
        {
            return Err("first_proof_run_identity_mismatch".into());
        }
        let finished = state["phase"] == "finished";
        let attempted = state["turns"].as_f64().unwrap_or_default() > 0.;
        status["started"] = true.into();
        status["attempted"] = attempted.into();
        status["finished"] = finished.into();
        if finished && result.is_null() {
            return Err("first_proof_result_missing".into());
        }
        if finished
            && !matches!(
                s(&result["status"]),
                "evaluated_passed"
                    | "evaluated_failed"
                    | "runtime_error"
                    | "incomplete"
                    | "limit_reached"
            )
        {
            return Err("first_proof_result_status_invalid".into());
        }
        let accepted = receipts::recorded_local(&state, &result);
        if accepted && !attempted {
            return Err("first_proof_acceptance_without_attempt".into());
        }
        if result["status"] == "evaluated_passed" && !accepted {
            return Err("first_proof_acceptance_evidence_incomplete".into());
        }
        status["status"] = if finished {
            result["status"].clone()
        } else {
            state["phase"].clone()
        };
        status["accepted"] = accepted.into();
        for key in ["runId", "turns", "model", "effort"] {
            if let Some(v) = state.get(key) {
                status[key] = v.clone();
            }
        }
        status["resultFile"] = plan["resultFile"].clone();
        status["workers"] = state.get("workerCount").cloned().unwrap_or(1.into());
        Ok(())
    })();
    if let Err(e) = checked {
        status["error"] = e.into();
    }
    status
}
pub fn summarize(directory: &Path, catalog: &Catalog, forms: &Path) -> Result<Value> {
    let mut inventory = catalog.inventory(forms);
    let mut runs = Vec::new();
    for p in &catalog.problems {
        let parent = directory.join("cases").join(p.id());
        io::canonical(&parent)?;
        if !parent.try_exists().map_err(err)? {
            continue;
        }
        let mut entries = fs::read_dir(&parent)
            .map_err(err)?
            .map(|e| Ok(e.map_err(err)?.file_name().to_string_lossy().into_owned()))
            .collect::<Result<Vec<_>>>()?;
        entries.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for id in entries {
            runs.push(observation(&parent.join(&id), &id, p, catalog));
        }
    }
    let count = |key: &str| runs.iter().filter(|r| r[key] == true).count();
    let ids = |key: &str| {
        runs.iter()
            .filter(|r| r[key] == true)
            .map(|r| s(&r["problemId"]))
            .collect::<HashSet<_>>()
    };
    let attempted = ids("attempted");
    let accepted = ids("accepted");
    let invalid = runs.iter().filter(|r| r["status"] == "invalid").count();
    let complete = invalid == 0
        && runs
            .iter()
            .all(|r| r["attempted"] != true || r["finished"] == true);
    let n = catalog.problems.len();
    for item in inventory["problems"].as_array_mut().unwrap() {
        item["attempted"] = attempted.contains(s(&item["id"])).into();
        item["accepted"] = accepted.contains(s(&item["id"])).into();
    }
    fn rate(n: usize, d: usize, available: bool) -> Value {
        if available && d > 0 {
            json!(n as f64 / d as f64)
        } else {
            Value::Null
        }
    }
    Ok(json!({
        "schema": "theorem-os.first-proof.summary.v1",
        "batch": 3,
        "sourceCommit": COMMIT,
        "catalogDigest": catalog.digest,
        "evidence": "recorded-not-replayed",
        "official": false,
        "invokesModel": false,
        "interpretation": "Lean verification of reviewed formalizations with the recorded review authority; no First Proof official expert score.",
        "totalProblems": n,
        "approvedFormalizations": inventory["approvedFormalizations"],
        "preparedCases": count("validCase"),
        "startedRuns": count("started"),
        "attemptedRuns": count("attempted"),
        "attemptedProblems": attempted.len(),
        "acceptedRuns": count("accepted"),
        "solvedProblems": accepted.len(),
        "invalidRecords": invalid,
        "unknownAttemptRecords": runs.iter().filter(|r|r["attempted"].is_null()).count(),
        "attemptSuccessRate": rate(count("accepted"),count("attempted"),complete),
        "fullBatchSuccessRate": rate(accepted.len(),n,attempted.len()==n&&complete),
        "problems": inventory["problems"],
        "runs": runs,
    }))
}
