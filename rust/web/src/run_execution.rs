use serde_json::{Value, json};

pub fn project_run_event(
    run: Value,
    kind: String,
    message: String,
    now: String,
    details: Option<Value>,
) -> Value {
    let sequence = run["lastSequence"].as_u64().unwrap_or(0) + 1;
    let mut event = json!({
        "sequence":sequence, "at":now, "type":kind,
        "message":String::from_utf16_lossy(&message.encode_utf16().take(2_000).collect::<Vec<_>>()),
    });
    let details = crate::run_telemetry::clean_details(&details.unwrap_or_default());
    if details.as_object().is_some_and(|fields| !fields.is_empty()) {
        event["details"] = details;
    }
    let mut patch = json!({"updatedAt":now});
    let timing = match kind.as_str() {
        "preparing" => Some("preparing"),
        "solve_started" => Some("solving"),
        "evaluation_started" => Some("evaluating"),
        _ => None,
    };
    if let Some(timing) = timing
        && run["timings"][timing].is_null()
    {
        patch["timings"] = run["timings"].clone();
        patch["timings"][timing] = json!(now);
    }
    let passed = event["details"]["passed"] == true;
    let reused = event["details"]["reused"] == true;
    if kind == "task_integrated"
        || (passed && matches!(kind.as_str(), "task_checked" | "task_recheck_finished"))
        || (passed && !reused && kind == "proof_checked")
    {
        patch["progressAt"] = json!(now);
    }
    crate::run_telemetry::project(&run, &event, &mut patch);
    json!({"patch":patch,"event":event})
}

pub fn project_run_worker_message(
    mut message: Value,
    has_result: bool,
    now: String,
) -> std::io::Result<Option<Value>> {
    let patch = match message["type"].as_str() {
        Some("artifact") if has_result => return Ok(None),
        Some("artifact") => json!({"artifact":message["artifact"].take(),"updatedAt":now}),
        Some("result") => {
            let result = message["result"].take();
            let phase = &result["status"];
            let mut patch = json!({"result":result,"phase":phase,"updatedAt":now});
            if crate::proof_message::failure(&result["report"]["failure"]) {
                patch["failure"] = result["report"]["failure"].clone();
            }
            patch
        }
        Some("error") => json!({
            "error":message["message"],
            "failure":message.get("failure").cloned().unwrap_or_else(|| json!({"kind":"environment"})),
            "updatedAt":now,
        }),
        _ => return Err(std::io::Error::other("Invalid run worker update")),
    };
    Ok(Some(patch))
}

pub fn project_run_action(
    tally: Option<Value>,
    mut action: Value,
    now: String,
    limit: u32,
) -> Value {
    let mut tally = tally.unwrap_or_else(|| json!({"count":0}));
    let count = tally["count"].as_u64().unwrap_or(0);
    if count >= u64::from(limit) {
        tally["dropped"] = json!(tally["dropped"].as_u64().unwrap_or(0) + 1);
        return json!({"tally":tally});
    }
    tally["count"] = json!(count + 1);
    action["sequence"] = tally["count"].clone();
    action["at"] = json!(now);
    json!({"tally":tally,"record":action})
}

pub fn project_run_end(state: Value, phase: String, now: String) -> Value {
    let patch = json!({
        "status":if phase == "runtime_error" {"error"} else {"completed"},
        "phase":phase,
        "finishedAt":state.get("finishedAt").cloned().unwrap_or_else(|| json!(now)),
    });
    let formalization = &state["formalization"];
    let message = if phase != "evaluated_passed" {
        "运行结束，请查看验收状态"
    } else if formalization.is_null() {
        "完整原题通过独立 Lean 验收"
    } else {
        let confirmation = formalization["confirmation"].as_str();
        let reviewed = ["evidenceSha256", "confirmedAt"].into_iter().all(|key| {
            formalization[key]
                .as_str()
                .is_some_and(|value| !value.is_empty())
        }) && (formalization.get("confirmation").is_none()
            || matches!(confirmation, Some("manual" | "automatic")));
        match (reviewed, confirmation) {
            (false, _) => "候选 Lean 陈述通过独立验收；原题含义尚未审核通过。",
            (true, Some("manual")) => {
                "Lean 陈述通过独立 Lean 验收；原题含义已由你确认。Lean 验收不能替代自然语言原意核对。"
            }
            (true, Some("automatic")) => {
                "Lean 陈述通过独立 Lean 验收；原题含义仅经模型审核，未经人工确认。Lean 验收不能替代自然语言原意核对。"
            }
            _ => {
                "Lean 陈述通过独立 Lean 验收；原题含义未记录确认方式，请核对 Lean 陈述。Lean 验收不能替代自然语言原意核对。"
            }
        }
    };
    json!({"patch":patch,"message":message})
}
