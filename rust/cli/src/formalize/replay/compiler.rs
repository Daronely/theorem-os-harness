//! Compile the proof-erased declarations and archive the sandbox worker's actual outputs.
use super::{Result, durable, frozen, mkdir};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use theoremos_lean::{
    environment::Env,
    formalization_source,
    image::hash,
    readiness_async,
    worker::{self, Cancellation},
};
use theoremos_library::{formalization::elaboration, lean_task};

fn error_text(record: &Value) -> String {
    if let Some(msg) = record.get("firstBlocking") {
        let mut prefix = String::new();
        if let Some(file) = msg["file"].as_str() {
            prefix.push_str(file);
            if let Some(line) = msg["line"].as_u64() {
                prefix.push_str(&format!(
                    ":{line}:{}",
                    msg["column"].as_u64().unwrap_or(0) + 1
                ));
            }
            prefix.push_str(": ");
        }
        let code = msg["code"]
            .as_str()
            .map(|c| format!("({c})"))
            .unwrap_or_default();
        return format!(
            "{prefix}{}{code}: {}",
            msg["severity"].as_str().unwrap_or("error"),
            msg["message"].as_str().unwrap_or("")
        );
    }
    ["stderr", "stdout"]
        .into_iter()
        .filter_map(|k| record[k].as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("Lean did not finish elaborating the declarations.")
        .to_owned()
}

pub(super) async fn compile(
    dir: &Path,
    source: &str,
    env: &Env,
    deadline: Instant,
    cancel: Cancellation,
) -> Result<Value> {
    let source = formalization_source::erase(source)?;
    let environment = lean_task::current_environment("standard").unwrap();
    let project = dir.join("project");
    mkdir(dir)?;
    mkdir(&project)?;
    for (name, bytes) in lean_task::bytes_for(environment)? {
        frozen(&project.join(name), bytes.as_str().unwrap())?;
    }
    let options = json!({"detailedContext":true,"semanticContext":true,"structureContext":true,"boundedLibraryContext":true});
    let targets = formalization_source::targets(&source)?;
    let query = elaboration::query(&options, &targets)?;
    frozen(&project.join("Formalization.lean"), &source)?;
    frozen(&project.join("FormalizationContext.lean"), &query)?;
    let deadline = deadline.min(Instant::now() + Duration::from_secs(120));
    let left = || {
        deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| "formalization_elaboration_timeout".to_owned())
    };
    let mut diagnostics = None;
    let result = async {
        let ready = readiness_async(
            project.to_str().ok_or("math_path_invalid")?,
            &Value::Object(env.clone()),
            Some(left()?.as_millis().clamp(1, 10_000) as u32),
        )
        .await
        .map_err(|e| e.to_string())?;
        super::frozen_json(&dir.join("toolchain-readiness.json"), &ready)?;
        if ready["status"] != "ready" {
            return Err(format!(
                "formalization_lean_toolchain_unavailable: {}",
                ready["diagnostics"].as_str().unwrap_or("")
            ));
        }
        let report = worker::files_with_output_limit(
            &project,
            &["FormalizationContext.lean".into()],
            env.clone(),
            Some(left()?),
            cancel.clone(),
            |_| {},
            1_000_000,
        )
        .await?;
        super::frozen_json(&dir.join("diagnostics.json"), &report)?;
        diagnostics = Some(report);
        let report = diagnostics.as_ref().unwrap();
        if report["exitCode"].as_f64() != Some(0.)
            || report["timedOut"] == true
            || report["aborted"] == true
            || cancel.stopped()
        {
            return Err(format!(
                "formalization_elaboration_failed: {}",
                error_text(report).chars().take(2000).collect::<String>()
            ));
        }
        let compiled =
            elaboration::finish(dir, &source, "standard", &json!({}), &options, report, None)?;
        frozen(&dir.join("elaboration.json"), &(compiled.clone() + "\n"))?;
        serde_json::from_str(&compiled).map_err(|e| e.to_string())
    }
    .await;
    if let Err(message) = &result {
        let mut failure = json!({"schema":"theorem-os.formalization-elaboration-failure.v1","authority":"advisory-lean-process",
            "sourceSha256":hash(&source),"environment":"standard","environmentDigest":environment["dependencyDigest"],"error":message});
        if let Some(report) = diagnostics {
            failure["diagnostics"] = report;
        }
        super::frozen_json(&dir.join("failure.json"), &failure)?;
        return Err(format!(
            "{message}\nElaboration diagnostics: {}",
            dir.display()
        ));
    }
    let compiled = result?;
    durable(
        &dir.parent().unwrap().join("elaboration-result.json"),
        &compiled,
    )?;
    Ok(compiled)
}
