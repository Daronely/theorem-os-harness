//! Run one independent semantic audit of an already compiled Web statement.
use super::{Result, web_worker::send, web_worker_input::Audit};
use crate::role_host::{RoleInput, WebProvider};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use theoremos_lean::{configuration::canonical_json, environment::Env, image::hash};
use theoremos_library::{
    formal_eval::{isolation, role_workspace},
    formalization::audit::{ASPECTS, check_review},
    lean_task,
};
use tokio::time::{Instant, timeout_at};

const INLINE_LIMIT: usize = 128 * 1024;

fn schema() -> Value {
    let text = json!({"type":"string","minLength":1,"maxLength":32_000});
    let checks: serde_json::Map<String, Value> = ASPECTS
        .iter()
        .map(|aspect| ((*aspect).into(), json!({"type":"boolean"})))
        .collect();
    json!({
        "type":"object","additionalProperties":false,
        "required":["verdict","summary","checks","issues"],
        "properties":{
            "verdict":{"type":"string","enum":["approved","changes_requested","unknown"]},
            "summary":text,
            "checks":{"type":"object","additionalProperties":false,"required":ASPECTS,"properties":checks},
            "issues":{"type":"array","maxItems":256,"items":{
                "type":"object","additionalProperties":false,
                "required":["aspect","originalFragment","leanFragment","explanation"],
                "properties":{"aspect":{"type":"string","enum":ASPECTS},
                    "originalFragment":text,"leanFragment":text,"explanation":text}
            }}
        }
    })
}

fn reading_view(input: &Value, input_text: &str) -> String {
    let mut input = input.clone();
    for (index, target) in input["snapshot"]["targets"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        let context = target["context"].as_object_mut().unwrap();
        let base = format!("$.snapshot.targets[{index}].context");
        let constants = context.remove("constants").unwrap_or_default();
        let mut imported = json!({
            "constants":{"inputPath":format!("{base}.constants"),"count":constants.as_array().map_or(0, Vec::len)},
        });
        if let Some(structures) = context.remove("structures") {
            imported["structures"] = json!({"schema":structures["schema"],"inputPath":format!("{base}.structures.entries"),
                "count":structures["entries"].as_array().map_or(0, Vec::len)});
        }
        if let Some(semantic) = context.remove("semantic") {
            context.insert("elaboratedType".into(), semantic["rawType"].clone());
            context.insert(
                "kernelInputPath".into(),
                format!("{base}.semantic.kernelType").into(),
            );
            let declarations = semantic["localMeaningClosure"].as_array().unwrap().iter().enumerate()
                .map(|(index, entry)| {
                    let path = format!("{base}.semantic.localMeaningClosure[{index}]");
                    let mut entry_view = json!({"name":entry["name"],"kind":entry["kind"],"type":entry["rawType"],"kernelInputPath":path});
                    if let Some(value) = entry["rawValue"].as_str() {
                        entry_view["value"] = if value.len() <= 4096 { value.into() } else {
                            json!({"inputPath":format!("{path}.rawValue"),"bytes":value.len()})
                        };
                    }
                    entry_view
                })
                .collect::<Vec<_>>();
            context.insert("localDeclarations".into(), declarations.into());
        }
        context.insert("importedLibrary".into(), imported);
    }
    canonical_json(
        &json!({"schema":"theorem-os.formalization-audit-reading-view.v2",
        "frozenInputSha256":hash(input_text),"input":input}),
    )
}

fn turn(
    input: &Value,
    input_text: &str,
    schema: &str,
    mathlib: bool,
    library: bool,
) -> (String, String) {
    let base = include_str!("audit_instructions.md").trim_end();
    let reading = include_str!("audit_reading.md").trim_end();
    let mut instructions = base.to_owned();
    if mathlib {
        instructions.push_str("\nThe pinned Mathlib source is at /opt/lean-packages/mathlib.");
    }
    if library {
        instructions.push_str(
            "\nThe project library catalog is at /opt/theoremos-library/release/catalog.json.",
        );
    }
    let prompt = if input_text.len() + schema.len() <= INLINE_LIMIT {
        format!(
            "Perform the independent audit using the complete frozen input and schema below. Follow the developer protocol. Return only the final review JSON matching the native output schema.\nBEGIN INPUT.json\n{input_text}\nEND INPUT.json\nBEGIN OUTPUT.schema.json\n{schema}\nEND OUTPUT.schema.json"
        )
    } else {
        let view = reading_view(input, input_text);
        if view.len() + schema.len() + reading.len() <= INLINE_LIMIT {
            instructions.push('\n');
            instructions.push_str(reading);
            format!(
                "Perform the independent audit using the complete original, source and actual types in the reading view below. Use INPUT.json for specific unresolved expanded meanings. Return only the final review JSON matching the native output schema.\nBEGIN AUDIT READING VIEW\n{view}\nEND AUDIT READING VIEW\nBEGIN OUTPUT.schema.json\n{schema}\nEND OUTPUT.schema.json"
            )
        } else {
            "Read the full INPUT.json and OUTPUT.schema.json for this audit, then follow the developer protocol and return only the final review JSON matching the native output schema.".into()
        }
    };
    (instructions, prompt)
}

fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::from(std::time::SystemTime::now())
}

pub(super) async fn run(
    audit: Audit,
    scratch: &Path,
    provider: WebProvider,
    env: Env,
    executable: String,
) -> Result<Value> {
    let started_at = now();
    let deadline = Instant::now()
        + Duration::from_secs(match audit.common.max_run_seconds {
            0 => 100 * 365 * 24 * 3600,
            seconds => seconds,
        });
    timeout_at(
        deadline,
        audit_turn(
            audit, scratch, provider, env, executable, started_at, deadline,
        ),
    )
    .await
    .map_err(|_| "formalization_audit_time_limit")?
}

async fn audit_turn(
    audit: Audit,
    scratch: &Path,
    provider: WebProvider,
    env: Env,
    executable: String,
    started_at: chrono::DateTime<chrono::Utc>,
    deadline: Instant,
) -> Result<Value> {
    let common = &audit.common;
    let evidence = &audit.evidence;
    let request = &evidence["request"];
    let library = request.get("library");
    let source = evidence["candidate"]["source"].as_str().unwrap();
    let snapshot = &evidence["snapshot"];
    let input = json!({"schema":"theorem-os.formalization-audit-input.v1",
        "model":common.model,"effort":common.effort,"original":common.original,"source":source,"snapshot":snapshot});
    let input_text = canonical_json(&input);
    let schema = schema();
    let schema_text = canonical_json(&schema);
    let (instructions, prompt) = turn(
        &input,
        &input_text,
        &schema_text,
        common.environment == "mathlib",
        library.is_some(),
    );
    let workspace = scratch.join("audit");
    role_workspace::prepare(&workspace, &input_text, &instructions, &schema_text)?;
    let config = json!({"model":common.model,"effort":common.effort,"executable":executable});
    let role_input = RoleInput {
        role: &config,
        workspace: &workspace,
        environment: &common.environment,
        instructions: &instructions,
        prompt: &prompt,
        output_schema: Some(&schema),
        deadline,
    };
    let key = common.api_key.clone();
    let limit = common.max_total_tokens;
    let (budget, mut exhausted) = tokio::sync::watch::channel(false);
    let mut session = provider
        .open_audit(&role_input, &env, library, limit, move |tokens| {
            let _ = send(&json!({"type":"audit-progress","tokens":tokens}), &key);
            if limit != 0 && tokens >= limit {
                budget.send_replace(true);
            }
        })
        .await?;
    if evidence["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|author| author["threadId"] == session.thread_id())
    {
        session.stop()?;
        return Err("formalization_audit_generation_thread_reused".into());
    }
    let environment = lean_task::current_environment(&common.environment)
        .ok_or("formalization_audit_binding_mismatch")?;
    isolation::check(
        &isolation::ReviewRole {
            toolchain: environment["toolchain"].as_str().unwrap().into(),
            dependency_digest: environment["dependencyDigest"].as_str().unwrap().into(),
            mathlib: common.environment == "mathlib",
            allow_source_packages: true,
            input: input_text.clone(),
            instructions: instructions.clone(),
            schema: schema_text.clone(),
            library_digest: library.map(|value| value["digest"].as_str().unwrap().into()),
            cli_profile_digest: None,
        },
        Some(session.isolation()),
    )?;
    let result = tokio::select! {
        biased;
        _ = exhausted.wait_for(|stopped| *stopped) => Err("formalization_audit_token_limit".into()),
        result = session.turn(&prompt, Some(&schema), deadline, |_, _| Ok(())) => result,
    };
    session.stop()?;
    let (accounting, usage) = session.metered_usage();
    let usage = usage.unwrap_or_else(|| json!({}));
    let tokens = usage["totalTokens"].as_u64();
    if *exhausted.borrow() {
        return Err("formalization_audit_token_limit".into());
    }
    if Instant::now() >= deadline {
        return Err("formalization_audit_time_limit".into());
    }
    if limit > 0 && (accounting["incomplete"] != false || (result.is_ok() && tokens.is_none())) {
        return Err("math_model_usage_unavailable".into());
    }
    let result = result?;
    if result.status != "completed" || result.turn_id.is_empty() {
        return Err("formalization_audit_session_incomplete".into());
    }
    role_workspace::check(
        &workspace,
        &input_text,
        &instructions,
        &schema_text,
        8_000_000,
    )?;
    let output = result
        .response
        .filter(|text| text.len() <= 4_000_000)
        .ok_or("formalization_audit_final_response_missing")?;
    let review: Value =
        serde_json::from_str(&output).map_err(|_| "formalization_audit_review_invalid")?;
    let types = snapshot["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|target| target["context"]["type"].as_str());
    check_review(&common.original, source, types, &review)?;
    let timestamp =
        |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    Ok(json!({"type":"audit-result","result":{
        "schema":"theorem-os.formalization-audit.v1",
        "evidenceSha256":hash(canonical_json(evidence)), "sourceSha256":hash(source),
        "snapshotDigest":hash(canonical_json(snapshot)), "originalSha256":hash(&common.original),
        "environmentDigest":request["environmentDigest"], "model":common.model,"effort":common.effort,
        "review":review,"startedAt":timestamp(started_at),"finishedAt":timestamp(now().max(started_at)),
        "session":{"threadId":result.thread_id,"turnId":result.turn_id,"status":"completed",
            "inputDigest":hash(input_text),"outputDigest":hash(canonical_json(&review)),"usage":usage}
    }}))
}
