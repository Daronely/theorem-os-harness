//! Compile the proof-erased declarations and archive the sandbox worker's actual outputs.
use super::{
    Result,
    replay::{durable, frozen_json, mkdir},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use theoremos_lean::{
    configuration::canonical_json,
    environment::Env,
    formalization_source,
    image::hash,
    readiness_async,
    worker::{self, Cancellation},
};
use theoremos_library::formal_eval::frozen;
use theoremos_library::{formalization::elaboration, lean_task};

pub(super) fn error_text(record: &Value) -> String {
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

pub(super) fn project(dir: &Path, name: &str) -> Result<PathBuf> {
    let environment =
        lean_task::current_environment(name).ok_or("formalization_environment_invalid")?;
    let project = dir.join("project");
    mkdir(dir)?;
    mkdir(&project)?;
    for (name, bytes) in lean_task::bytes_for(environment)? {
        frozen(&project.join(name), bytes.as_str().unwrap())?;
    }
    Ok(project)
}

pub(super) fn time_left(deadline: Option<Instant>, stage: &str) -> Result<Option<Duration>> {
    deadline
        .map(|time| {
            time.checked_duration_since(Instant::now())
                .filter(|duration| !duration.is_zero())
                .ok_or_else(|| format!("{stage}_timeout"))
        })
        .transpose()
}

pub(super) async fn prepare_runtime(
    dir: &Path,
    project: &Path,
    name: &str,
    env: &Env,
    deadline: Option<Instant>,
    cancel: Cancellation,
    stage: &str,
) -> Result<(Env, Option<theoremos_lean::image::Mounted>)> {
    let ready = readiness_async(
        project.to_str().ok_or("math_path_invalid")?,
        &Value::Object(env.clone()),
        Some(
            time_left(deadline, stage)?
                .map_or(10_000, |time| time.as_millis().clamp(1, 10_000) as u32),
        ),
    )
    .await
    .map_err(|e| e.to_string())?;
    frozen_json(&dir.join("toolchain-readiness.json"), &ready)?;
    if ready["status"] != "ready" {
        return Err(format!(
            "{stage}_lean_toolchain_unavailable: {}",
            ready["diagnostics"].as_str().unwrap_or("")
        ));
    }
    let mut runtime = env.clone();
    let environment =
        lean_task::current_environment(name).ok_or("formalization_environment_invalid")?;
    let _mount = if environment["mathlibRevision"].is_string() {
        let trusted = runtime["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
            .as_str()
            .unwrap_or("");
        let packages = theoremos_lean::packages::verified_cache(project, project, trusted)
            .ok_or_else(|| format!("{stage}_lake_packages_unavailable"))?;
        mkdir(&project.join(".lake"))?;
        std::os::unix::fs::symlink(&packages, project.join(".lake/packages"))
            .map_err(|e| e.to_string())?;
        let image = theoremos_lean::image::open_bounded(
            project.to_owned(),
            packages,
            theoremos_lean::image::cache_root(),
            Value::Object(runtime.clone()),
            time_left(deadline, stage)?,
            cancel.clone(),
        )
        .await
        .map_err(|error| format!("{stage}_sandbox_packages_failed: {error}"))?;
        runtime.insert(
            "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT".into(),
            canonical_json(&image.descriptor).into(),
        );
        theoremos_lean::type_worker::write_overrides(project)?;
        Some(image)
    } else {
        None
    };
    Ok((runtime, _mount))
}

pub(crate) async fn compile(
    dir: &Path,
    source: &str,
    request: &Value,
    env: &Env,
    deadline: Option<Instant>,
    cancel: Cancellation,
) -> Result<Value> {
    let source = formalization_source::erase(source)?;
    let name = request["environment"]
        .as_str()
        .ok_or("formalization_environment_invalid")?;
    let environment =
        lean_task::current_environment(name).ok_or("formalization_environment_invalid")?;
    let project = project(dir, name)?;
    let library_pack = super::library::select(request, &[&source])?;
    let library_files = super::library::install(&project, library_pack.as_ref())?;
    let protocol = request["contextProtocol"].as_str();
    let options = json!({
        "detailedContext":request["schema"] == "theorem-os.formalization-request.v3",
        "semanticContext":protocol.is_some(),
        "structureContext":matches!(protocol,Some("kernel-v2"|"kernel-v3")),
        "boundedLibraryContext":protocol == Some("kernel-v3")
    });
    let targets = formalization_source::targets(&source)?;
    let query = elaboration::query(&options, &targets)?;
    frozen(&project.join("Formalization.lean"), &source)?;
    frozen(&project.join("FormalizationContext.lean"), &query)?;
    let mut diagnostics = None;
    let result = async {
        let (runtime, _mount) = prepare_runtime(
            dir,
            &project,
            name,
            env,
            deadline,
            cancel.clone(),
            "formalization",
        )
        .await?;
        let report = worker::files_with_output_limit(
            &project,
            &["FormalizationContext.lean".into()],
            runtime,
            time_left(deadline, "formalization_elaboration")?,
            cancel.clone(),
            |_| {},
            1_000_000,
        )
        .await?;
        frozen_json(&dir.join("diagnostics.json"), &report)?;
        diagnostics = Some(report);
        let report = diagnostics.as_ref().unwrap();
        if report["exitCode"].as_f64() != Some(0.)
            || report["timedOut"] == true
            || report["aborted"] == true
            || cancel.stopped()
        {
            let kind = if report["failedFile"].is_null() && report["exitCode"].is_null()
                || report["errorCode"] == "SANDBOX_UNAVAILABLE"
                || report["stderr"]
                    .as_str()
                    .is_some_and(|s| s.contains("Lean verification capability unavailable"))
            {
                "formalization_sandbox_unavailable"
            } else {
                "formalization_elaboration_failed"
            };
            return Err(format!(
                "{kind}: {}",
                error_text(report).chars().take(2000).collect::<String>()
            ));
        }
        let compiled = elaboration::finish(
            dir,
            &source,
            name,
            &library_files,
            &options,
            report,
            library_pack.as_ref(),
        )?;
        frozen(&dir.join("elaboration.json"), &(compiled.clone() + "\n"))?;
        theoremos_library::formalization::with_archive_json(&compiled, Ok)
    }
    .await;
    if let Err(message) = &result {
        let mut failure = json!({"schema":"theorem-os.formalization-elaboration-failure.v1","authority":"advisory-lean-process",
            "sourceSha256":hash(&source),"environment":name,"environmentDigest":environment["dependencyDigest"],"error":message});
        if let Some(report) = diagnostics {
            failure["diagnostics"] = report;
        }
        frozen_json(&dir.join("failure.json"), &failure)?;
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
