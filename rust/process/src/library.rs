use napi::{Error, Result, bindgen_prelude::Buffer};
use napi_derive::napi;
use serde_json::Value;
use std::collections::HashMap;

#[napi]
pub fn prepare_formal_evaluation(options: Value, root: String) -> Result<Value> {
    theoremos_library::formal_eval::prepare(&options, root.as_ref()).map_err(Error::from_reason)
}
#[napi]
pub fn read_formal_evaluation(directory: String, root: String) -> Result<Value> {
    let prepared = theoremos_library::formal_eval::read(directory.as_ref(), root.as_ref())
        .map_err(Error::from_reason)?;
    Ok(
        serde_json::json!({"directory":prepared.directory,"bundle":prepared.bundle,"bundleDigest":prepared.digest,"inputs":prepared.inputs}),
    )
}
#[napi]
pub fn score_formal_evaluation(
    directory: String,
    root: String,
    decisions: String,
) -> Result<Value> {
    let prepared = theoremos_library::formal_eval::read(directory.as_ref(), root.as_ref())
        .map_err(Error::from_reason)?;
    theoremos_library::formal_eval::score(&prepared, decisions.as_ref(), None)
        .map_err(Error::from_reason)
}
#[napi]
pub fn validate_formalization_evidence(evidence: Value) -> Result<bool> {
    theoremos_library::formalization::validate(&evidence)
        .map(|()| true)
        .map_err(Error::from_reason)
}
#[napi]
pub fn formalization_reference_files(
    input: Value,
    version: u8,
    environment_digest: String,
) -> Result<Value> {
    theoremos_library::formalization::reference::source_files(&input, version, &environment_digest)
        .map(|files| serde_json::json!(files))
        .map_err(Error::from_reason)
}
#[napi]
pub fn validate_formalization_reference(
    input: Value,
    receipt: Value,
    environment_digest: Option<String>,
) -> Result<()> {
    theoremos_library::formalization::reference::validate(
        &input,
        &receipt,
        environment_digest.as_deref(),
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn parse_lean_statement_contexts(
    raw: String,
    ids: Vec<String>,
    bounded_library: bool,
) -> Result<String> {
    theoremos_library::formalization::parse_statement_contexts(&raw, &ids, bounded_library)
        .map_err(Error::from_reason)
}
#[napi]
pub struct FormalizationRoleWorkspace(theoremos_library::formalization::role::Protocol);

#[napi]
impl FormalizationRoleWorkspace {
    #[napi(constructor)]
    pub fn new(input: String, instructions: String, schema: String) -> Self {
        Self(theoremos_library::formalization::role::Protocol::new(
            input,
            instructions,
            schema,
        ))
    }

    #[napi]
    pub fn contract(&self) -> Value {
        self.0.contract()
    }

    #[napi]
    pub fn prepare(&self, round: String, name: String) -> Result<String> {
        self.0
            .prepare(round.as_ref(), &name)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn check(&self, workspace: String, repairing: bool) -> Result<()> {
        self.0
            .check(workspace.as_ref(), repairing)
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn restore(&self, round: String, workspace: String, contract: Value) -> Result<String> {
        self.0
            .restore(round.as_ref(), workspace.as_ref(), &contract)
            .map_err(Error::from_reason)
    }
}

#[napi]
pub fn read_formalization_state(directory: String) -> Result<Option<Value>> {
    theoremos_library::formalization::run::read(directory.as_ref()).map_err(Error::from_reason)
}
#[napi]
pub fn summarize_formalization_run(directory: String, request: Value, state: Value) -> Value {
    theoremos_library::formalization::run::summarize(directory.as_ref(), &request, &state)
}
#[napi]
pub fn read_formalization_artifact(directory: String) -> Result<String> {
    theoremos_library::formalization::read_artifact_text(directory.as_ref())
        .map_err(Error::from_reason)
}
#[napi]
pub fn publish_formalization_round(
    directory: String,
    staging: String,
    request_digest: String,
    round: f64,
    evidence_digest: String,
) -> Result<()> {
    theoremos_library::formalization::publish_round(
        directory.as_ref(),
        staging.as_ref(),
        &request_digest,
        round as u64,
        &evidence_digest,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn write_formalization_artifact(directory: String, evidence: String) -> Result<String> {
    theoremos_library::formalization::write_artifact(directory.as_ref(), &evidence)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(Error::from_reason)
}
#[napi]
pub fn bootstrap_formalized_problem(
    directory: String,
    library_pack: Option<Value>,
    env: HashMap<String, String>,
) -> Result<Value> {
    theoremos_library::formalization::seed::bootstrap(
        directory.as_ref(),
        library_pack.as_ref(),
        &env,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn formalization_context_query(options: Value, targets: Value) -> Result<String> {
    theoremos_library::formalization::elaboration::query(&options, &targets)
        .map_err(Error::from_reason)
}
#[napi]
pub fn finish_formalization_elaboration(
    directory: String,
    source: String,
    environment: String,
    library_files: Value,
    options: Value,
    diagnostics: Value,
    library_pack: Option<Value>,
) -> Result<String> {
    theoremos_library::formalization::elaboration::finish(
        directory.as_ref(),
        &source,
        &environment,
        &library_files,
        &options,
        &diagnostics,
        library_pack.as_ref(),
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn check_formalization_compilation(evidence: Value) -> Result<()> {
    theoremos_library::formalization::check_compilation(&evidence).map_err(Error::from_reason)
}
#[napi]
pub fn build_library_pack(
    command: String,
    input: Value,
    env: HashMap<String, String>,
) -> Result<Value> {
    theoremos_library::packing::build(&command, input, &env).map_err(Error::from_reason)
}
#[napi]
pub struct LibraryRelease(theoremos_library::author::OpenRelease);
#[napi]
impl LibraryRelease {
    #[napi]
    pub fn select(&self, input: Value) -> Result<Value> {
        self.0.select(input).map_err(Error::from_reason)
    }
    #[napi]
    pub fn materialize(&self, lock: Value) -> Result<Option<Value>> {
        self.0.materialize(&lock).map_err(Error::from_reason)
    }
}
#[napi]
pub fn open_library_release(file: String, text: String, digest: String) -> Result<LibraryRelease> {
    theoremos_library::author::OpenRelease::from_text(file, &text, &digest)
        .map(LibraryRelease)
        .map_err(Error::from_reason)
}
#[napi]
pub fn write_library_release(output: String, input: Value) -> Result<Value> {
    theoremos_library::author::write_release(&output, input).map_err(Error::from_reason)
}

#[napi]
pub fn inspect_knowledge_objects(file: String, directory: String, sources: Value) -> Result<()> {
    let sources = serde_json::from_value(sources)
        .map_err(|_| Error::from_reason("math_knowledge_packed_schema_invalid"))?;
    theoremos_library::knowledge::inspect_objects(&file, &directory, &sources)
        .map_err(Error::from_reason)
}
#[napi]
pub fn read_knowledge_object(
    file: String,
    directory: String,
    hash: String,
    bytes: u32,
) -> Result<String> {
    theoremos_library::knowledge::read_object(&file, &directory, &hash, bytes as usize)
        .map_err(Error::from_reason)
}
#[napi]
pub fn write_knowledge_objects(
    file: String,
    directory: String,
    manifest: String,
    sources: std::collections::BTreeMap<String, String>,
) -> Result<()> {
    theoremos_library::knowledge::write_objects(&file, &directory, &manifest, &sources)
        .map_err(Error::from_reason)
}

#[napi]
pub fn search_archived_knowledge(
    base: Value,
    requests: Value,
    options: Value,
) -> Result<Vec<String>> {
    let rows = requests
        .as_array()
        .ok_or_else(|| Error::from_reason("math_knowledge_invalid_query"))?;
    let requests = rows
        .iter()
        .map(|r| {
            let query = r["query"]
                .as_str()
                .ok_or_else(|| Error::from_reason("math_knowledge_invalid_query"))?;
            Ok((
                query.to_owned(),
                r["goal"].as_str().unwrap_or("").to_owned(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    theoremos_library::knowledge::search_archived(&base, &requests, &options)
        .map_err(Error::from_reason)
}

#[napi]
pub fn build_authorized_knowledge(config: String, problem: Value) -> Result<Value> {
    theoremos_library::knowledge::authorized::reconstruct(std::path::Path::new(&config), &problem)
        .map_err(Error::from_reason)
}
#[napi]
pub fn verify_authorized_knowledge(file: String, digest: String, expected: Value) -> Result<()> {
    theoremos_library::knowledge::authorized::verify(&file, &digest, &expected)
        .map_err(Error::from_reason)
}

#[napi]
pub fn install_library_pack(
    project: String,
    pack: Value,
    trusted: Vec<String>,
    owned: Vec<String>,
) -> Result<Value> {
    let pack: theoremos_library::author::LibraryPack =
        serde_json::from_value(pack).map_err(|e| Error::from_reason(e.to_string()))?;
    pack.install(std::path::Path::new(&project), &trusted, &owned)
        .map_err(Error::from_reason)
}

#[napi]
pub fn prepare_enrichment_request(
    file: String,
    problem: String,
    retry: Option<String>,
) -> Result<Value> {
    theoremos_library::knowledge::enrichment::operation::prepare(&file, &problem, retry.as_deref())
        .map_err(Error::from_reason)
}
#[napi]
pub fn finish_enrichment_request(request: Value, collection: Value) -> Result<Value> {
    theoremos_library::knowledge::enrichment::operation::finish(&request, &collection)
        .map_err(Error::from_reason)
}
#[napi]
pub fn write_knowledge_enrichment(file: String, value: Value) -> Result<Value> {
    theoremos_library::knowledge::enrichment::operation::write(&file, &value)
        .map_err(Error::from_reason)
}
#[napi]
pub fn validate_knowledge_enrichment(value: Value) -> Result<Value> {
    theoremos_library::knowledge::enrichment::validate(&value).map_err(Error::from_reason)
}
#[napi]
pub fn knowledge_collector_query(
    root: Value,
    modules: Vec<Value>,
    index: u32,
    version: String,
) -> Result<Value> {
    theoremos_library::knowledge::enrichment::query(&root, &modules, index as usize, &version)
        .map_err(Error::from_reason)
}
#[napi]
pub fn knowledge_collector_identity(version: String) -> Result<Value> {
    theoremos_library::knowledge::enrichment::identity(&version).map_err(Error::from_reason)
}

fn checked_artifacts(
    mut files: HashMap<String, Buffer>,
    limits: &[(&str, usize)],
    error: &str,
) -> Result<theoremos_library::host_release::Artifacts> {
    limits
        .iter()
        .map(|&(name, limit)| {
            let bytes = files
                .remove(name)
                .filter(|b| b.len() <= limit)
                .ok_or_else(|| Error::from_reason(error))?;
            Ok((name.to_string(), bytes.to_vec()))
        })
        .collect()
}

fn release_artifacts(
    files: HashMap<String, Buffer>,
) -> Result<theoremos_library::host_release::Artifacts> {
    checked_artifacts(
        files,
        &theoremos_library::host_release::LIMITS,
        "library_release_artifact_size",
    )
}

#[napi]
pub fn bootstrap_lean_task(
    workspace: String,
    input: String,
    env: HashMap<String, String>,
    files: Option<HashMap<String, Buffer>>,
    policy: Option<Value>,
) -> Result<Value> {
    let input =
        serde_json::from_str(&input).map_err(|_| Error::from_reason("lean_task_input_invalid"))?;
    let artifacts = files.map(release_artifacts).transpose()?;
    theoremos_library::lean_task::bootstrap(
        workspace.as_ref(),
        &input,
        &env,
        artifacts.as_ref().zip(policy.as_ref()),
    )
    .map_err(Error::from_reason)
}

#[napi(object)]
pub struct LegacyRelease {
    pub artifacts: HashMap<String, Buffer>,
    pub normalized_pin: String,
    pub release: Value,
}

#[napi]
pub fn validate_legacy_release(
    files: HashMap<String, Buffer>,
    bytes: Buffer,
    pin: String,
) -> Result<LegacyRelease> {
    use theoremos_library::host_release::{LIMITS, legacy};
    let inputs = checked_artifacts(files, &LIMITS[..3], "library_legacy_artifact_size")?;
    let normalized = legacy::normalize(&inputs, &bytes, &pin).map_err(Error::from_reason)?;
    Ok(LegacyRelease {
        artifacts: normalized
            .artifacts
            .into_iter()
            .map(|(k, v)| (k, Buffer::from(v)))
            .collect(),
        normalized_pin: normalized.manifest_pin,
        release: normalized.release,
    })
}

fn host_target(value: &Value) -> theoremos_library::host_release::Target<'_> {
    // Preserve resolution order: source authority and task selection are checked before the target.
    theoremos_library::host_release::Target {
        toolchain: value["toolchain"].as_str().unwrap_or(""),
        lake_manifest: value["lakeManifest"].as_str().unwrap_or("").as_bytes(),
        runtime_digest: value["runtimeEnvironmentDigest"].as_str().unwrap_or(""),
    }
}

#[napi]
pub fn resolve_host_library(
    config: String,
    workspace: String,
    task: String,
    target: Value,
    parent_only: bool,
    commit: Option<String>,
) -> Result<Value> {
    use theoremos_library::host_release::{resolve_host, resolve_mapped};
    let resolve = if parent_only {
        resolve_mapped
    } else {
        resolve_host
    };
    resolve(
        config.as_ref(),
        workspace.as_ref(),
        &task,
        commit.as_deref(),
        host_target(&target),
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn authorize_child_library(
    config: String,
    workspace: String,
    target: Value,
    contents: String,
) -> Result<()> {
    theoremos_library::host_release::authorize_task(
        config.as_ref(),
        workspace.as_ref(),
        host_target(&target),
        &contents,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn host_registry_evidence(
    config: String,
    workspace: String,
    kind: String,
    key: String,
    contents: String,
    publish: bool,
) -> Result<bool> {
    theoremos_library::host_release::registry::evidence(
        config.as_ref(),
        workspace.as_ref(),
        &kind,
        &key,
        &contents,
        publish,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn validate_host_release(
    files: HashMap<String, napi::bindgen_prelude::Buffer>,
    pin: String,
) -> Result<Value> {
    theoremos_library::host_release::validate(&release_artifacts(files)?, &pin)
        .map_err(Error::from_reason)
}
#[napi]
pub fn effective_host_release(
    files: HashMap<String, napi::bindgen_prelude::Buffer>,
    policy: Value,
) -> Result<Value> {
    theoremos_library::host_release::effective(&release_artifacts(files)?, &policy)
        .map_err(Error::from_reason)
}
#[napi]
pub fn host_dependency_lock_digest(bytes: napi::bindgen_prelude::Buffer) -> Result<String> {
    theoremos_library::host_release::lock_digest(&bytes).map_err(Error::from_reason)
}

#[napi]
pub fn inspect_auto_module(
    name: String,
    source: String,
    modules: Vec<String>,
    allow_sorry: bool,
) -> Vec<String> {
    theoremos_library::host_release::auto_source::inspect(
        &name,
        &source,
        &modules.into_iter().collect(),
        allow_sorry,
    )
}
#[napi]
pub fn recover_evaluation_review(
    version: u8,
    state: Value,
    digest: String,
    cases: Vec<String>,
) -> Result<Value> {
    theoremos_library::formal_eval::review_state::recover(version, &state, &digest, &cases)
        .map_err(Error::from_reason)
}
#[napi]
pub fn check_evaluation_turns(directory: String, attempt: Value) -> Result<()> {
    theoremos_library::formal_eval::review_state::completed_attempt(
        std::path::Path::new(&directory),
        &attempt,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_review_usage(
    attempt: Value,
    current_message: Option<String>,
    usage: Option<Value>,
) -> Result<Value> {
    theoremos_library::formal_eval::review_state::usage(&attempt, current_message.as_deref(), usage)
        .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_review_thread(attempts: Value, attempt_id: String, thread: String) -> Result<()> {
    theoremos_library::formal_eval::review_state::attach_thread(&attempts, &attempt_id, &thread)
        .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_recheck_reasons(input: Value, review: Value) -> Vec<String> {
    theoremos_library::formal_eval::structured::recheck_reasons(&input, &review)
}
#[napi]
pub fn evaluation_review_agreement(reviews: Vec<Value>) -> Result<Value> {
    theoremos_library::formal_eval::structured::agreement(&reviews).map_err(Error::from_reason)
}
#[napi]
pub fn recover_evaluation_role(
    directory: String,
    binding: Value,
    payload: Value,
    instructions: String,
    output_schema: Value,
) -> Result<Value> {
    theoremos_library::formal_eval::review_state::recover_role(
        std::path::Path::new(&directory),
        &binding,
        &payload,
        &instructions,
        &output_schema,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_observation(
    input: Value,
    environment: Value,
    observation: Value,
    protocol: Option<String>,
) -> Result<()> {
    theoremos_library::formal_eval::structured::observation::validate(
        &input,
        &environment,
        &observation,
        protocol.as_deref(),
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_structured_output(input: Value, output: Value) -> Result<Value> {
    theoremos_library::formal_eval::structured::output::review(&input, &output)
        .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_translation(observation: Value, output: Value) -> Result<Value> {
    theoremos_library::formal_eval::structured::output::translation(&observation, &output)
        .map_err(Error::from_reason)
}

#[napi]
pub fn evaluation_role_workspace(
    workspace: String,
    input: String,
    instructions: String,
    schema: String,
    write: bool,
    limit: u32,
) -> Result<()> {
    use theoremos_library::formal_eval::role_workspace::{check, prepare};
    let path = std::path::Path::new(&workspace);
    if write {
        prepare(path, &input, &instructions, &schema)
    } else {
        check(path, &input, &instructions, &schema, limit as usize)
    }
    .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_role_feedback(directory: String, attempt: Value, turn: Value) -> Result<Value> {
    theoremos_library::formal_eval::role_workspace::feedback(
        std::path::Path::new(&directory),
        &attempt,
        &turn,
    )
    .map_err(Error::from_reason)
}
#[napi]
pub fn evaluation_legacy_output(input: Value, output: Value) -> Result<Value> {
    theoremos_library::formal_eval::review_state::legacy_output(&input, &output)
        .map_err(Error::from_reason)
}

#[napi]
pub fn auto_library_planner_input(data: String) -> Result<Value> {
    theoremos_library::auto::planner::input(&data).map_err(Error::from_reason)
}
