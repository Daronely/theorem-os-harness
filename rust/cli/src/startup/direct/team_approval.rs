//! The native Lead publishes the same approval record consumed by `theorem-os edit`.
use super::*;

pub(super) const REQUIRED: &str = "math_team_plan_approval_required";

pub(super) fn approved(cooperation: &Value) -> bool {
    cooperation["planApproval"]["approvedAt"].is_u64()
        && cooperation["planVersion"].is_string()
        && cooperation["planApproval"]["approvedVersion"] == cooperation["planVersion"]
}

fn bounded(value: &Value, max: usize) -> std::result::Result<&str, String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.encode_utf16().count() <= max)
        .ok_or_else(|| "math_team_arguments_invalid".into())
}

pub(super) fn publish(
    request: &Value,
    problem: &Value,
    cooperation: &mut Value,
) -> std::result::Result<Value, String> {
    if request.as_object().is_none_or(|fields| {
        fields
            .keys()
            .any(|key| !matches!(key.as_str(), "operation" | "goals" | "investigations"))
    }) {
        return Err("math_team_arguments_invalid".into());
    }
    let goals = request["goals"]
        .as_array()
        .ok_or("math_team_arguments_invalid")?;
    let targets = problem["targets"]
        .as_array()
        .ok_or("math_team_plan_targets_mismatch")?;
    if goals.len() != targets.len() || goals.is_empty() {
        return Err("math_team_plan_targets_mismatch".into());
    }
    let mut objectives = HashMap::new();
    for goal in goals {
        if goal.as_object().is_none_or(|fields| fields.len() != 2) {
            return Err("math_team_arguments_invalid".into());
        }
        let name = bounded(&goal["theoremName"], 512)?;
        let objective = bounded(&goal["objective"], 2000)?;
        if objectives.insert(name, objective).is_some() {
            return Err("math_team_plan_targets_mismatch".into());
        }
    }
    let pending = |task| json!({"status":"pending","attempts":0,"task":task});
    let mut tasks = Vec::new();
    for (index, target) in targets.iter().enumerate() {
        let name = target["theoremName"]
            .as_str()
            .ok_or("math_team_plan_targets_mismatch")?;
        let objective = objectives
            .get(name)
            .ok_or("math_team_plan_targets_mismatch")?;
        tasks.push(pending(json!({"id":format!("goal_{}",index+1),"kind":"goal",
            "theoremName":name,"proofPath":target["proofPath"],"objective":objective,"dependsOn":[],"revision":1})));
    }
    if let Some(raw) = request.get("investigations") {
        let inputs = raw
            .as_array()
            .filter(|items| items.len() <= 32)
            .ok_or("math_team_arguments_invalid")?;
        for (index, input) in inputs.iter().enumerate() {
            tasks.push(pending(
                json!({"id":format!("research_{}", index+1),"kind":"research",
                "objective":bounded(input,2000)?,"dependsOn":[],"revision":1}),
            ));
        }
    }
    let brief: Vec<_> = tasks
        .iter()
        .map(|record| {
            let task = &record["task"];
            let mut brief = json!({"objective":task["objective"]});
            if let Some(name) = task.get("theoremName") {
                brief["theoremName"] = name.clone();
            }
            brief
        })
        .collect();
    if canonical(&json!(brief)).len() > 24 * 1024 {
        return Err("math_team_plan_too_large".into());
    }
    let version = digest(canonical(
        &json!({"receipt":problem["receiptDigest"],"tasks":tasks}),
    ));
    if cooperation.is_null() {
        *cooperation = json!({"tasks":tasks,"planVersion":version,
            "planApproval":{"requestedAt":millis(),"requestedVersion":version}});
    } else if cooperation["planVersion"] != version || approved(cooperation) {
        return Err("math_team_plan_already_published".into());
    }
    Ok(json!({"ok":true,"status":"pending","planVersion":version,
        "hint":"Return now. The host waits for the owner to approve this plan version before dispatch."}))
}

/// Hold the same journal lease as `edit` while reading the complete entries.
pub(super) fn consume(run: &mut Run<'_>) -> Result<bool> {
    let path = run.dir.join("plan-approvals.jsonl");
    if !path.try_exists()? {
        return Ok(false);
    }
    let _lease = match Lease::acquire(run.dir, "plan-approvals.lock") {
        Ok(lease) => lease,
        Err(error) if error.to_string() == "math_runtime_lease_busy" => return Ok(false),
        Err(error) => return Err(error),
    };
    let data = edit::read(&path, 1024 * 1024)?;
    let mut changed = false;
    for line in data
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| line.ends_with(b"\n"))
    {
        let Ok(entry) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        let Some(id) = entry["id"].as_str().filter(|id| {
            (1..=64).contains(&id.len())
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        }) else {
            continue;
        };
        let Some(version) = entry["planVersion"]
            .as_str()
            .filter(|v| (1..=128).contains(&v.encode_utf16().count()))
        else {
            continue;
        };
        if entry.as_object().is_none_or(|object| object.len() != 2) {
            continue;
        };
        let plan = &mut run.state["cooperation"];
        if plan["planVersion"] == version {
            let record = &mut plan["planApproval"];
            record["approvedId"] = id.into();
            record["approvedVersion"] = version.into();
            record["approvedAt"] = millis().into();
            run.save()?;
            emit(
                "plan_approved",
                run.state,
                json!({"id":id,"planVersion":version}),
            );
            return Ok(true);
        }
        let record = &mut plan["planApproval"];
        if record["rejections"].is_null() {
            record["rejections"] = json!([]);
        }
        let rows = record["rejections"]
            .as_array_mut()
            .ok_or("math_plan_approval_invalid")?;
        if !rows.iter().any(|row| row["id"] == id) && rows.len() < 16 {
            rows.push(json!({"id":id,"planVersion":version,"reason":"math_plan_approval_version_conflict","at":millis()}));
            changed = true;
        }
    }
    if changed {
        run.save()?;
    }
    Ok(false)
}
