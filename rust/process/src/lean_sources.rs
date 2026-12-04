use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_lean::{formalization_source, header, sources};

// Read the actual UTF-16 code units, since a lossy JS-to-UTF-8 conversion would admit a lone surrogate.
fn formalization_text(source: napi::JsString) -> Result<String> {
    if source.utf16_len()? > formalization_source::MAX_BYTES {
        return Err(Error::from_reason("formalization_source_invalid"));
    }
    source
        .into_utf16()?
        .as_str()
        .map_err(|_| Error::from_reason("formalization_source_invalid"))
}

#[napi]
pub fn formalization_targets(source: napi::JsString) -> Result<Value> {
    formalization_source::targets(&formalization_text(source)?).map_err(Error::from_reason)
}

#[napi]
pub fn erase_formalization_proofs(source: napi::JsString) -> Result<String> {
    formalization_source::erase(&formalization_text(source)?).map_err(Error::from_reason)
}

#[napi]
pub fn has_erased_formalization_proofs(source: napi::JsString) -> Result<bool> {
    formalization_source::has_erased(&formalization_text(source)?).map_err(Error::from_reason)
}

#[napi]
pub fn lean_import_header(source: String) -> Result<Value> {
    serde_json::to_value(header::header(&source).map_err(Error::from_reason)?)
        .map_err(|e| Error::from_reason(e.to_string()))
}

#[napi]
pub fn lean_module_graph(root: String, files: Vec<String>) -> Result<Value> {
    serde_json::to_value(sources::graph(&root, &files).map_err(Error::from_reason)?)
        .map_err(|e| Error::from_reason(e.to_string()))
}

#[napi]
pub fn check_lean_sources(root: String, files: Vec<String>) -> Result<()> {
    sources::validate(&root, &files).map_err(Error::from_reason)
}

#[napi]
pub fn lean_module_file(name: String) -> Result<String> {
    sources::module_file(&name).map_err(Error::from_reason)
}

#[napi]
pub fn allowed_lean_source(file: String) -> bool {
    sources::allowed(&file)
}

#[napi]
pub fn proof_environment_configuration(root: String) -> Result<Value> {
    theoremos_lean::configuration::configuration(root.as_ref()).map_err(Error::from_reason)
}
#[napi]
pub fn verify_sealed_proof_environment(
    project: String,
    descriptor: Value,
    path: String,
    mapped: bool,
) -> Result<()> {
    theoremos_lean::sealed::verify(project.as_ref(), &descriptor, path.as_ref(), mapped)
        .map_err(Error::from_reason)
}

#[napi]
pub fn lean_artifact_digest(output: String) -> Result<String> {
    theoremos_lean::artifacts::outputs(&output).map_err(Error::from_reason)
}
#[napi]
pub fn retain_lean_diagnostics(project: String, context: Value, process: Value) -> Result<Value> {
    theoremos_lean::artifacts::retain(project.as_ref(), context, &process)
        .map_err(Error::from_reason)
}
#[napi]
pub fn captured_lean_diagnostics(project: String, reference: Value, environment: String) -> bool {
    theoremos_lean::artifacts::captured(project.as_ref(), &reference, &environment)
}
#[napi]
pub fn save_latest_lean_diagnostics(project: String, record: Value) -> Result<()> {
    theoremos_lean::artifacts::latest(project.as_ref(), record).map_err(Error::from_reason)
}

#[napi]
pub fn verifier_elan_home(source: Value, host: Value, home: String) -> Option<String> {
    theoremos_lean::tools::trusted_home(&source, &host, home.as_ref())
        .map(|p| p.to_string_lossy().into_owned())
}
#[napi]
pub fn verifier_toolchain_bin(project: String, env: Value, home: String) -> Option<String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?;
    runtime
        .block_on(theoremos_lean::tools::selected_bin(
            project.as_ref(),
            &env,
            home.as_ref(),
        ))
        .map(|p| p.to_string_lossy().into_owned())
}
#[napi]
pub fn verifier_tool_identity(
    project: String,
    source: Value,
    host: Value,
    home: String,
) -> Option<String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(theoremos_lean::tools::identity(
            project.as_ref(),
            &source,
            &host,
            home.as_ref(),
        ))
}

#[napi]
pub fn harvest_lean_module(
    store: String,
    key: String,
    root: String,
    stem: String,
) -> Result<Value> {
    serde_json::to_value(theoremos_lean::module_store::harvest(
        store.as_ref(),
        &key,
        root.as_ref(),
        &stem,
    ))
    .map_err(|e| Error::from_reason(e.to_string()))
}
#[napi]
pub fn restore_lean_module(
    directory: String,
    secret: String,
    store: String,
    key: String,
) -> Result<Value> {
    serde_json::to_value(theoremos_lean::module_store::restore(
        directory.as_ref(),
        &secret,
        store.as_ref(),
        &key,
    ))
    .map_err(|e| Error::from_reason(e.to_string()))
}
#[napi]
pub fn persist_lean_module(
    directory: String,
    secret: String,
    store: String,
    key: String,
    files: Value,
) -> Result<()> {
    let files: Vec<theoremos_lean::module_store::Artifact> =
        serde_json::from_value(files).map_err(|e| Error::from_reason(e.to_string()))?;
    // Publishing is optional. A full disk or concurrent writer costs a later compilation.
    let _ = theoremos_lean::module_store::persist(
        directory.as_ref(),
        &secret,
        store.as_ref(),
        &key,
        &files,
    );
    Ok(())
}

/// The legacy host slices its source with JavaScript UTF-16 offsets. Convert all
/// requested byte offsets in a single walk, including overlapping regions.
#[napi]
pub fn scan_lean_declarations(source: String, mode: String) -> Result<Value> {
    use std::collections::BTreeMap;
    use theoremos_lean::declarations::{Mode, scan};
    let mode = match mode.as_str() {
        "named" => Mode::Named,
        "projection" => Mode::Projection,
        "legacy-where" => Mode::LegacyWhere,
        _ => return Err(Error::from_reason("invalid Lean declaration index mode")),
    };
    let regions = scan(&source, mode);
    let mut offsets: BTreeMap<usize, usize> = regions
        .iter()
        .flat_map(|r| [r.start, r.parameters, r.body, r.end, r.first_term])
        .map(|byte| (byte, 0))
        .collect();
    let (mut prev, mut units) = (0, 0);
    for (&byte, offset) in offsets.iter_mut() {
        units += source[prev..byte].encode_utf16().count();
        *offset = units;
        prev = byte;
    }
    Ok(Value::Array(regions.iter().map(|r| serde_json::json!({
        "startOffset": offsets[&r.start], "parametersOffset": offsets[&r.parameters],
        "bodyOffset": offsets[&r.body], "endOffset": offsets[&r.end], "firstTermOffset": offsets[&r.first_term],
        "name":r.name, "kind":r.kind, "canonicalHeader":r.declaration_type,
    })).collect()))
}

#[napi]
pub fn authenticated_lean_eval_receipt(
    file: String,
    current: String,
    env: std::collections::HashMap<String, String>,
) -> Result<Value> {
    theoremos_library::lean_eval::read(file.as_ref(), &current, &env).map_err(Error::from_reason)
}

#[napi]
pub fn authenticated_lean_task_receipt(
    file: String,
    env: std::collections::HashMap<String, String>,
) -> Result<Value> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::from_reason(e.to_string()))?
        .block_on(theoremos_library::lean_task::read(file.as_ref(), &env))
        .map_err(Error::from_reason)
}

#[napi]
pub fn authenticated_solver_problem(
    workspace: String,
    receipt: Value,
    env: std::collections::HashMap<String, String>,
) -> Result<Value> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::from_reason(e.to_string()))?
        .block_on(theoremos_solver::problem::from_authenticated_receipt(
            workspace.as_ref(),
            &receipt,
            &env,
        ))
        .map_err(Error::from_reason)
}

#[napi]
pub fn solver_source_violation(project: String, problem: Value) -> Option<Value> {
    theoremos_lean::constraints::check(project.as_ref(), &problem).err()
}

#[napi]
pub fn lean_type_query_commands(ty: String, output: String, application: Option<String>) -> String {
    theoremos_lean::type_query::commands(&ty, &output, application.as_deref())
}
#[napi]
pub fn lean_type_query_projection(input: Value) -> Result<Value> {
    theoremos_lean::type_query::projection(&input).map_err(Error::from_reason)
}

#[napi]
pub fn lean_eval_obligations(
    id: String,
    config: String,
    holes: String,
    challenge: String,
    submission: String,
    lakefile: String,
    toolchain: String,
) -> Result<Value> {
    theoremos_lean::lean_eval::public_obligations(
        &id,
        &config,
        &holes,
        &challenge,
        &submission,
        &lakefile,
        &toolchain,
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn historical_lean_eval_manifest(
    root_lock: String,
    lakefile: String,
    toolchain: String,
) -> Result<String> {
    theoremos_lean::lean_eval::history::manifest(&root_lock, &lakefile, &toolchain)
        .map_err(Error::from_reason)
}

#[napi]
pub fn list_probe_package_inputs(
    root: String,
    source_only: bool,
    checkpoint: napi::JsFunction,
) -> Result<Value> {
    let inputs = theoremos_lean::snapshot::inputs(root.as_ref(), source_only, &mut || {
        checkpoint
            .call_without_args(None)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
    .map_err(Error::from_reason)?;
    serde_json::to_value(inputs).map_err(|e| Error::from_reason(e.to_string()))
}
#[napi]
pub fn copy_probe_snapshot_file(
    source: String,
    checkpoint: napi::JsFunction,
    size: u32,
    target: Option<String>,
) -> Result<Value> {
    let mut buffer = vec![0u8; (size as usize).min(1024 * 1024)];
    theoremos_lean::snapshot::copy_file(
        source.as_ref(),
        target.as_deref().map(std::path::Path::new),
        &mut buffer,
        &mut || {
            checkpoint
                .call_without_args(None)
                .map(|_| ())
                .map_err(|e| e.to_string())
        },
    )
    .map_err(Error::from_reason)
}
