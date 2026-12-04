//! Structured nominations and adoption requests for the Rust Lead and members.
use super::*;
use theoremos_solver::proof::team_delivery;

type Reply<T> = std::result::Result<T, String>;

pub(super) fn definition(lead: bool, approval: bool) -> Value {
    let mut operations = if lead {
        vec!["inspect", "adopt"]
    } else {
        vec!["submit", "inspect"]
    };
    if lead && approval {
        operations.push("publish_plan");
    }
    json!({
        "name":"theoremos_team",
        "description":if lead {
            "Inspect a checked delivery via deliveryId, or adopt it into your saved draft and return for the stopped-writer check. With --plan-approval, publish_plan needs goals [{theoremName,objective}] and optional investigations."
        } else {
            "Submit checked handoff candidates with summary and declarations [{file,name,type}]. Only new helper theorems in Submission.lean are supported. Use the fully qualified name and complete closed type. Return so the host can stop your writer. Inspect a checked delivery via deliveryId."
        },
        "inputSchema":{"type":"object","properties":{
            "operation":{"type":"string","enum":operations},
            "summary":{"type":"string"},
            "declarations":{"type":"array","items":{"type":"object","properties":{
                "file":{"type":"string"},"name":{"type":"string"},"type":{"type":"string"}
            },"required":["file","name","type"],"additionalProperties":false}},
            "deliveryId":{"type":"string"},
            "goals":{"type":"array","items":{"type":"object","properties":{"theoremName":{"type":"string"},"objective":{"type":"string"}},"required":["theoremName","objective"],"additionalProperties":false}},
            "investigations":{"type":"array","items":{"type":"string"}}
        },"required":["operation"],"additionalProperties":false}
    })
}

pub(super) fn persist(
    dir: &Path,
    lease: &Lease,
    run_id: &Value,
    problem: &Value,
    ownership: (&str, &str),
    summary: &str,
    mut proof: Value,
) -> Reply<Value> {
    let (agent, task) = ownership;
    proof["schema"] = "theorem-os.rust-team-helper-delivery.v1".into();
    proof["runId"] = run_id.clone();
    proof["problemReceiptDigest"] = problem["receiptDigest"].clone();
    proof["agentId"] = agent.into();
    proof["taskId"] = task.into();
    let id = digest(canonical(&proof));
    let folder = dir.join("agent-team/deliveries");
    directory(&folder).map_err(|error| error.to_string())?;
    let path = folder.join(format!("{id}.json"));
    let declaration_count = proof["declarations"].as_array().unwrap().len();
    write(&path, &proof, 0o400, lease).map_err(|error| error.to_string())?;
    Ok(
        json!({"id":id,"agentId":agent,"taskId":task,"path":path,"kind":"helpers",
        "declarationCount":declaration_count,"summary":summary.chars().take(100).collect::<String>()}),
    )
}

fn retained(
    dir: &Path,
    run_id: &Value,
    problem: &Value,
    archive: &Value,
    id: &str,
) -> Reply<Value> {
    if id.len() != 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("math_team_delivery_id_invalid".into());
    }
    let path = dir.join("agent-team/deliveries").join(format!("{id}.json"));
    let reference = archive["deliveries"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|reference| reference["id"] == id && reference["path"] == json!(path))
        .ok_or("math_team_delivery_unknown")?;
    let record = json_file(&path).map_err(|error| error.to_string())?;
    if digest(canonical(&record)) != id
        || record["runId"] != *run_id
        || record["problemReceiptDigest"] != problem["receiptDigest"]
        || record["agentId"] != reference["agentId"]
        || record["taskId"] != reference["taskId"]
        || record["schema"] != "theorem-os.rust-team-helper-delivery.v1"
        || record["verification"]["status"] != "kernel_verified"
    {
        return Err("math_team_delivery_identity_changed".into());
    }
    Ok(record)
}

pub(super) fn request(
    dir: &Path,
    run_id: &Value,
    problem: &Value,
    archive: &mut Value,
    actor: &str,
    request: &Value,
) -> Reply<Value> {
    let op = request["operation"]
        .as_str()
        .ok_or("math_team_arguments_invalid")?;
    let count = request
        .as_object()
        .ok_or("math_team_arguments_invalid")?
        .len();
    match op {
        "submit" if actor != "lead" && count == 3 => {
            let summary = request["summary"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 16_000)
                .ok_or("math_team_arguments_invalid")?;
            let submitted = team_delivery::declarations(&request["declarations"])?;
            let task = archive["workers"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|w| w["id"] == actor)
                .and_then(|w| w["tasks"].as_array_mut())
                .and_then(|tasks| tasks.iter_mut().find(|task| task["status"] == "running"))
                .ok_or("math_team_task_not_running")?;
            if task.get("declarations").is_some()
                && !(task["summary"] == summary && task["declarations"] == json!(submitted))
            {
                return Err("math_team_submission_pending".into());
            }
            task["declarations"] = json!(submitted);
            task["summary"] = summary.into();
            Ok(
                json!({"ok":true,"status":"pending-writer-stop","taskId":task["id"],
                "instruction":"Return now. The host checks the saved declarations after writer shutdown."}),
            )
        }
        "inspect" | "adopt" if count == 2 && (op != "adopt" || actor == "lead") => {
            let id = request["deliveryId"]
                .as_str()
                .ok_or("math_team_arguments_invalid")?;
            let record = retained(dir, run_id, problem, archive, id)?;
            if op == "inspect" {
                return Ok(
                    json!({"ok":true,"id":id,"agentId":record["agentId"],"taskId":record["taskId"],
                    "sourceDigest":record["sourceDigest"],"commit":record["commit"],"declarations":record["declarations"],
                    "verification":record["verification"],"originalProblemAcceptance":"not-assessed"}),
                );
            }
            let queue = archive["adoptions"].as_array_mut().unwrap();
            if let Some(previous) = queue
                .iter()
                .find(|entry| entry["deliveryId"] == id && entry["status"] != "failed")
            {
                return Ok(json!({"ok":true,"adoption":previous}));
            }
            let adoption = json!({"id":uuid().map_err(|error| error.to_string())?,
                "deliveryId":id,"targetId":"lead","status":"queued"});
            queue.push(adoption.clone());
            Ok(
                json!({"ok":true,"adoption":adoption,"instruction":"Save the Lead draft and return. The host rechecks the delivery before adoption."}),
            )
        }
        _ => Err("math_team_operation_unsupported".into()),
    }
}

pub(super) async fn apply(run: &mut Run<'_>, deadline: Deadline) -> Result<Vec<Value>> {
    let mut outcomes = Vec::new();
    let archive = &run.state["agentTeam"];
    let Some(adoptions) = archive["adoptions"].as_array() else {
        return Ok(outcomes);
    };
    for (index, entry) in adoptions
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry["status"] == "queued")
    {
        let id = entry["deliveryId"]
            .as_str()
            .ok_or("math_team_delivery_id_invalid")?;
        let record = retained(
            run.dir,
            &run.state["runId"],
            &run.state["problem"],
            archive,
            id,
        )?;
        let outcome = tokio::time::timeout_at(
            deadline,
            team_delivery::adopt(
                &run.state["problem"],
                run.runtime,
                &record,
                &json!(run.env),
                duration(run.limits, "proofTimeoutMs"),
            ),
        )
        .await
        .map_err(|_| "math_run_stopped")?;
        let receipt = match outcome {
            Ok(mut receipt) => {
                receipt["runId"] = run.state["runId"].clone();
                receipt["deliveryId"] = id.into();
                let receipt_id = digest(canonical(&receipt));
                let folder = run.dir.join("agent-team/adoptions");
                directory(&folder)?;
                write(
                    &folder.join(format!("{receipt_id}.json")),
                    &receipt,
                    0o400,
                    run.lease,
                )?;
                json!({"index":index,"status":"completed","commit":receipt["commit"],"receiptId":receipt_id})
            }
            Err(reason) => json!({"index":index,"status":"failed","error":reason}),
        };
        outcomes.push(receipt);
    }
    Ok(outcomes)
}

pub(super) fn feedback(archive: &Value) -> String {
    let mut items = String::new();
    for adoption in archive["adoptions"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .take(8)
    {
        let Some(id) = adoption["deliveryId"].as_str() else {
            continue;
        };
        let status = adoption["status"].as_str().unwrap_or("unknown");
        let reason: String = adoption["error"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(500)
            .collect();
        items.push_str(&format!("Delivery {id}: {status}. {reason}\n"));
    }
    items
}
