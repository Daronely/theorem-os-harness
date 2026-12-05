//! Bind solver evidence onto the run whose inputs were frozen at submission.
use serde_json::{Value, json};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::team_profiles::expert_set;

fn attempt(run: &Value) -> Option<(&str, u64, u64)> {
    let saved = &run["solverAttempt"];
    if saved.is_object() {
        Some((
            saved["solverRunId"].as_str()?,
            saved["round"].as_u64()?,
            saved["sequence"].as_u64()?,
        ))
    } else {
        let frame = &run["observation"];
        Some((
            frame["solverRunId"].as_str()?,
            0,
            frame["sequence"].as_u64()?,
        ))
    }
}

fn profile_list(value: &Value) -> String {
    if value.is_null() {
        "[]".into()
    } else {
        canonical_json(value)
    }
}

pub fn project_run_restart(run: Value, restart: Value) -> Option<Value> {
    let (current, round, sequence) = attempt(&run)?;
    let next = restart["solverRunId"].as_str()?;
    let next_round = restart["round"]
        .as_u64()
        .filter(|n| *n <= 9_007_199_254_740_991)?;
    (restart["previousSolverRunId"] == current && next != current && next_round > round)
        .then(|| json!({"solverRunId":next,"round":next_round,"sequence":sequence}))
}

pub fn project_run_observation(run: Value, mut frame: Value) -> std::io::Result<Option<Value>> {
    let Some(solver) = frame["solverRunId"].as_str() else {
        return Ok(None);
    };
    let Some(sequence) = frame["sequence"].as_u64() else {
        return Ok(None);
    };
    let current = attempt(&run);
    if frame["webRunId"] != run["id"]
        || frame["snapshot"]["runId"] != solver
        || current.is_some_and(|(active, _, latest)| solver != active || sequence <= latest)
    {
        return Ok(None);
    }

    let configuration = &frame["inspection"]["configuration"];
    let actual = &configuration["agentHarness"];
    let expected = run["harness"].as_str().unwrap_or("codex");
    let saved = &run["agentHarness"];
    let mode = run["researchMode"].as_str().unwrap_or("legacy");
    let delegation = &configuration["researchDelegation"];
    let capacity = if delegation["mode"] == "team" {
        &delegation["maxAgents"]
    } else {
        &Value::Null
    };
    if (actual.is_null() && expected != "codex")
        || (!actual.is_null() && actual["id"] != expected)
        || (!saved.is_null() && canonical_json(saved) != canonical_json(actual))
        || configuration["researchMode"].as_str().unwrap_or("legacy") != mode
        || capacity != &run["nativeTeamCapacity"]
        || profile_list(&delegation["preferredProfiles"])
            != profile_list(&run["nativeTeamPreferredProfiles"])
    {
        return Ok(None);
    }
    let cards = &run["researchConfiguration"]["personalExperts"];
    let experts = if cards.is_null() {
        None
    } else {
        match expert_set(cards) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        }
    };
    if experts.as_ref().and_then(|set| set["digest"].as_str())
        != delegation["personalExperts"]["digest"].as_str()
    {
        return Ok(None);
    }

    let round = current.map_or(0, |(_, round, _)| round);
    let mut patch = json!({
        "solverAttempt":{"solverRunId":solver,"round":round,"sequence":sequence},
        "updatedAt":frame["observedAt"],
    });
    if mode == "skill" {
        let skill = &configuration["researchSkill"];
        let frozen = &run["researchSkill"];
        if skill["loading"] != run["skillLoading"].as_str().unwrap_or("native")
            || (!frozen.is_null()
                && ["name", "digest", "loading"]
                    .iter()
                    .any(|key| skill[*key] != frozen[*key]))
        {
            return Ok(None);
        }
        patch["researchSkill"] = skill.clone();
    }
    if !actual.is_null() {
        patch["agentHarness"] = actual.clone();
    }
    let approval = &frame["inspection"]["planApproval"];
    if run["nativeTeamCapacity"]
        .as_u64()
        .is_some_and(|size| size > 0)
        && run["planApproval"] == true
        && run["initialPlanApproval"].is_null()
        && round == 0
        && approval["status"] == "approved"
        && approval["approvedId"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
        && approval["approvedVersion"]
            .as_str()
            .is_some_and(|version| !version.is_empty())
        && approval.get("approvedAt").is_some()
    {
        patch["initialPlanApproval"] = json!({"solverRunId":solver,"receipt":approval});
    }
    crate::run_observations::project(&mut frame)
        .map_err(|_| std::io::Error::other("Invalid run observation checks"))?;
    patch["observation"] = frame;
    Ok(Some(patch))
}
