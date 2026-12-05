use super::*;
use crate::role_host::{self, cli_harness};
use std::sync::LazyLock;
use theoremos_library::lean_task::current_environment;
pub(super) static CONTRACT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("legacy.json")).unwrap());
const CHANGED: &str = "formalization_review_receipt_changed";

pub(super) fn schema(input: &Value) -> Value {
    let mut schema = CONTRACT["outputSchema"].clone();
    schema["properties"]["caseId"] = json!({"const":input["caseId"]});
    schema["properties"]["inputDigest"] = json!({"const":digest(input)});
    schema
}
pub(super) fn request(
    prepared: &Prepared,
    cases: &[String],
    config: &Value,
    binding: &str,
    adapter: &str,
    instructions: &str,
) -> Result<Value> {
    let input_digests=cases.iter().map(|id| {
        let input=&prepared.inputs[id];
        json!({"caseId":id,"inputDigest":digest(input),"outputSchemaDigest":digest(&schema(input))})
    }).collect::<Vec<_>>();
    Ok(
        json!({"schema":"theorem-os.formalization-review-run.v1","bundleDirectory":prepared.directory,"outputDelivery":"native-schema",
        "bundleDigest":prepared.digest,"configuration":config,"adapter":adapter,
        "executionBinding":binding,"environmentDigest":current_environment(s(&config["environment"])).ok_or("lean_task_environment_unavailable")?["dependencyDigest"],
        "instructionsSha256":hash(instructions),"inputDigests":input_digests,"timeoutMs":0,"protocol":"direct-semantic-blind-review-v1"}),
    )
}
pub(super) fn presets(v: &Value, prepared: &Prepared) -> Result<HashMap<String, Value>> {
    if v.as_object().is_none_or(|o| o.len() != 3)
        || v["schema"] != "theorem-os.formalization-review-replay.v1"
    {
        return Err("formalization_review_replay_invalid".into());
    }
    if v["bundleDigest"] != prepared.digest {
        return Err("formalization_review_replay_bundle_mismatch".into());
    }
    let mut outputs = HashMap::new();
    for v in v["outputs"]
        .as_array()
        .filter(|a| a.len() <= 50_000)
        .ok_or("formalization_review_replay_invalid")?
    {
        let id = s(&v["caseId"]);
        let input = prepared
            .inputs
            .get(id)
            .ok_or("formalization_review_replay_case_invalid")?;
        if outputs
            .insert(id.to_owned(), review_state::legacy_output(input, v)?)
            .is_some()
        {
            return Err("formalization_review_replay_case_invalid".into());
        }
    }
    Ok(outputs)
}
pub(super) fn workspace_files(input: &Value, instructions: &str) -> [(&'static str, String); 3] {
    [
        ("INPUT.json", canonical_json(input) + "\n"),
        ("ROLE.md", instructions.to_owned()),
        ("OUTPUT.schema.json", canonical_json(&schema(input)) + "\n"),
    ]
}
pub(super) fn workspace_check(dir: &Path, input: &Value, instructions: &str) -> Result<()> {
    for (file, expected) in workspace_files(input, instructions) {
        if review_state::read_frozen(&dir.join(file), 1_000_000)? != expected {
            return Err("formalization_review_protocol_changed".into());
        }
    }
    Ok(())
}
pub(super) fn recover(
    run: &Path,
    p: &Prepared,
    state: &mut Value,
    req: &str,
    instructions: &str,
    production_env: Option<(&Value, &Value)>,
) -> Result<HashMap<String, Value>> {
    let mut completed = HashMap::new();
    for entry in fs::read_dir(run.join("receipts")).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let id = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .ok_or("formalization_review_receipt_case_invalid")?;
        let input = p
            .inputs
            .get(id)
            .ok_or("formalization_review_receipt_case_invalid")?;
        let raw = review_state::read_frozen(&entry.path(), 1_000_000)?;
        let sum = hash(&raw);
        let receipt = review_state::receipt(1, &decode(&raw)?)?;
        let a = &receipt["attempt"];
        if receipt["requestDigest"] != req
            || receipt["caseId"] != id
            || receipt["inputDigest"] != digest(input)
            || state["receipts"].get(id).is_some_and(|old| old != &sum)
            || a["caseId"] != id
            || a["status"] != "completed"
            || s(&a["threadId"]).is_empty()
            || s(&a["turnId"]).is_empty()
            || !matches!(a["sessionStatus"].as_str(), Some("completed" | "submitted"))
        {
            return Err(CHANGED.into());
        }
        let work = run.join(s(&a["workspace"]));
        workspace_check(&work, input, instructions)?;
        let raw = review_state::read_frozen(&work.join("OUTPUT.json"), 1_000_000)?;
        let output = review_state::legacy_output(input, &decode(&raw)?)?;
        if receipt["outputFileSha256"] != hash(&raw) || receipt["outputDigest"] != digest(&output) {
            return Err(CHANGED.into());
        }
        if let Some((env, config)) = production_env {
            let [(_, input), (_, instructions), (_, schema)] = workspace_files(input, instructions);
            model::check_sandbox(a, env, config, input, instructions, schema)?;
        }
        let attempts = state["attempts"].as_array_mut().unwrap();
        if let Some(old) = attempts.iter_mut().find(|old| old["id"] == a["id"]) {
            old.as_object_mut()
                .unwrap()
                .extend(a.as_object().unwrap().clone());
        } else {
            attempts.push(a.clone());
        }
        state["receipts"][id] = json!(sum);
        completed.insert(id.to_owned(), output);
    }
    if state["receipts"]
        .as_object()
        .unwrap()
        .keys()
        .any(|id| !completed.contains_key(id))
    {
        return Err("formalization_review_receipt_missing".into());
    }
    review_state::unique_threads(&state["attempts"])?;
    Ok(completed)
}
pub(super) fn decisions(
    p: &Prepared,
    cases: &[String],
    completed: &HashMap<String, Value>,
    model: Option<&str>,
) -> Value {
    let rows=cases.iter().map(|id|json!({"caseId":id,"inputDigest":digest(&p.inputs[id]),"verdict":completed.get(id).map_or("unknown",|v|s(&v["verdict"])),"compileStatus":"unknown"})).collect::<Vec<_>>();
    let reviewer = "TheoremOS direct blind semantic reviewer v1";
    let origin = match model {
        Some(model) => {
            json!({"kind":"model","reviewer":reviewer,"model":model,"protocol":"Fresh isolated session per candidate; input-bound host receipts. Compilation remains unobserved."})
        }
        None => {
            json!({"kind":"preset","reviewer":reviewer,"protocol":"Offline preset session replay; integration evidence only, no model accuracy measured."})
        }
    };
    json!({"schema":"theorem-os.formalization-review-decisions.v1","bundleDigest":p.digest,
        "origin":origin,"decisions":rows})
}
pub(super) fn execute(
    binding: (&Path, &str),
    input: &Value,
    preset: Option<&Value>,
    state: &mut Value,
    completed: &mut HashMap<String, Value>,
    save: &impl Fn(&Value, &HashMap<String, Value>) -> Result<()>,
    current: &impl Fn() -> Result<()>,
) -> Result<()> {
    let (run, req) = binding;
    let instructions = s(&CONTRACT["instructions"]);
    let case = s(&input["caseId"]);
    let id = uuid()?;
    let relative = format!("roles/{id}");
    let dir = run.join(&relative);
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| e.to_string())?;
    for (file, text) in workspace_files(input, instructions) {
        formal_eval::frozen(&dir.join(file), &text)?;
    }
    let attempts = state["attempts"].as_array_mut().unwrap();
    let i = attempts.len();
    attempts.push(json!({"id":id,"caseId":case,"workspace":relative,"status":"opening","usage":{},"usageIncomplete":false}));
    save(state, completed)?;
    state["attempts"][i]["threadId"] = json!(format!("preset-{id}"));
    state["attempts"][i]["status"] = json!("running");
    save(state, completed)?;
    state["attempts"][i]["turnId"] = json!(format!("preset-turn-{id}"));
    save(state, completed)?;
    let file = dir.join("OUTPUT.json");
    if let Some(output) = preset {
        formal_eval::frozen(&file, &(canonical_json(output) + "\n"))?;
    }
    state["attempts"][i]["sessionStatus"] = json!("completed");
    current()?;
    workspace_check(&dir, input, instructions)?;
    if STOPPED.load(Ordering::Relaxed) {
        state["attempts"][i]["status"] = json!("interrupted");
        state["attempts"][i]["error"] = json!("This operation was aborted");
        return save(state, completed);
    }
    if !file.exists() {
        state["attempts"][i]["status"] = json!("failed");
        state["attempts"][i]["error"] = json!(format!(
            "ENOENT: no such file or directory, open '{}'",
            file.display()
        ));
        return save(state, completed);
    }
    let raw = review_state::read_frozen(&file, 1_000_000)?;
    let output = review_state::legacy_output(input, &decode(&raw)?)?;
    state["attempts"][i]["status"] = json!("completed");
    let receipt = json!({"schema":"theorem-os.formalization-review-receipt.v1","requestDigest":req,"caseId":case,
        "inputDigest":digest(input),"attempt":state["attempts"][i],"outputDigest":digest(&output),"outputFileSha256":hash(&raw)});
    let raw = canonical_json(&review_state::receipt(1, &receipt)?);
    formal_eval::frozen(&run.join("receipts").join(format!("{case}.json")), &raw)?;
    state["receipts"][case] = json!(hash(&raw));
    completed.insert(case.to_owned(), output);
    save(state, completed)
}

pub(super) struct ModelCase<'a> {
    pub run: &'a Path,
    pub request_digest: &'a str,
    pub input: &'a Value,
    pub config: &'a Value,
    pub environment: &'a Value,
    pub instructions: &'a str,
    pub native_output: bool,
}

pub(super) fn execute_model(
    case: ModelCase<'_>,
    state: &mut Value,
    save: &impl Fn(&Value) -> Result<()>,
    current: &impl Fn() -> Result<()>,
) -> Result<Option<Value>> {
    let id = uuid()?;
    let case_id = s(&case.input["caseId"]);
    let relative = format!("roles/{id}");
    let dir = case.run.join(&relative);
    let [(_, input_text), (_, instructions), (_, schema_text)] =
        workspace_files(case.input, case.instructions);
    formal_eval::role_workspace::prepare(&dir, &input_text, &instructions, &schema_text)?;
    let index = state["attempts"].as_array().unwrap().len();
    state["attempts"].as_array_mut().unwrap().push(json!({
        "id":id,"caseId":case_id,"workspace":relative,"status":"opening","usage":{},"usageIncomplete":false
    }));
    save(state)?;
    let schema = schema(case.input);
    let prompt = model::role_instructions(
        "Read INPUT.json, ROLE.md and OUTPUT.schema.json. Review this statement and submit OUTPUT.json using the exact contract.",
        case.native_output,
    );
    let role = crate::role_host::RoleInput {
        role: case.config,
        workspace: &dir,
        environment: s(&case.config["environment"]),
        instructions: case.instructions,
        prompt: &prompt,
        output_schema: case.native_output.then_some(&schema),
        deadline: model::deadline(),
    };
    let result = model::runtime()?.block_on(async {
        let observe = |method: &str, data: &Value| {
            if model::observe_attempt(state, index, method, data)? {
                save(state)?;
            }
            Ok(())
        };
        if cli_harness::selected(case.config) {
            model::cancellable(|cancel| cli_harness::run(role, None, cancel, observe)).await
        } else {
            tokio::select! {
                biased;
                _ = model::cancelled() => Err("This operation was aborted".to_owned()),
                result = role_host::run(role, observe) => result,
            }
        }
    });
    current()?;
    workspace_check(&dir, case.input, case.instructions)?;
    let outcome: Result<Option<String>> = (|| {
        let result = result?;
        let attempt = &mut state["attempts"][index];
        attempt["sessionStatus"] = json!(result.status);
        attempt["isolationReceipt"] = result.isolation;
        model::check_sandbox(
            attempt,
            case.environment,
            case.config,
            input_text,
            instructions,
            schema_text,
        )?;
        if !matches!(s(&attempt["sessionStatus"]), "completed" | "submitted")
            || attempt["turnId"] != result.turn_id
            || attempt["threadId"] != result.thread_id
        {
            return Err("formalization_review_session_incomplete".into());
        }
        if result.usage.is_none() {
            *attempt = review_state::usage(attempt, None, None)?;
        }
        Ok(result.response)
    })();
    let output_file = dir.join("OUTPUT.json");
    let candidate = outcome.and_then(|response| {
        let raw = if case.native_output {
            response
                .filter(|s| s.len() <= 1_000_000)
                .ok_or("math_workflow_final_response_missing")?
        } else {
            io::canonical(&output_file)?;
            io::text(&output_file, 1_000_000)?
        };
        let output = review_state::legacy_output(case.input, &decode(&raw)?)?;
        Ok((raw, output))
    });
    let (raw, output) = match candidate {
        Ok(result) => result,
        Err(error) => {
            state["attempts"][index]["status"] = json!(if STOPPED.load(Ordering::Relaxed) {
                "interrupted"
            } else {
                "failed"
            });
            state["attempts"][index]["error"] = json!(error);
            save(state)?;
            if error.starts_with("formalization_review_thread_reused")
                || error.starts_with("formalization_review_isolation_invalid")
            {
                return Err(error);
            }
            return Ok(None);
        }
    };
    model::freeze_output(&output_file, &raw, case.native_output)?;
    state["attempts"][index]["status"] = json!("completed");
    let receipt = json!({"schema":"theorem-os.formalization-review-receipt.v1","requestDigest":case.request_digest,"caseId":case_id,
        "inputDigest":digest(case.input),"attempt":state["attempts"][index],"outputDigest":digest(&output),"outputFileSha256":hash(&raw)});
    let receipt = canonical_json(&review_state::receipt(1, &receipt)?);
    formal_eval::frozen(
        &case.run.join("receipts").join(format!("{case_id}.json")),
        &receipt,
    )?;
    state["receipts"][case_id] = json!(hash(&receipt));
    Ok(Some(output))
}
