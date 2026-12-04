//! Hosted bindings for the solver's checked source edits and source projections.
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;

#[napi]
pub fn compact_task_sources(
    originals: Value,
    entries: Value,
    task: Value,
    retained: Vec<String>,
    preserved: Vec<Value>,
) -> Result<Value> {
    let sources = entries
        .as_object()
        .ok_or_else(|| Error::from_reason("math_task_source_invalid"))?;
    theoremos_solver::projection::compact(&originals, sources, &task, &retained, &preserved)
        .map(Value::Object)
        .map_err(Error::from_reason)
}

#[napi]
pub fn task_file_changes(
    file: String,
    project: String,
    originals: Vec<Value>,
    before: String,
    after: String,
    seed: String,
    task: Option<Value>,
) -> Result<Vec<Value>> {
    theoremos_solver::projection::changes::changes(
        &file,
        &project,
        &originals,
        &before,
        &after,
        task.as_ref(),
        &seed,
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn merge_task_changes(
    project: String,
    problem: Value,
    changes: Value,
    imports: Value,
    conditions: Vec<Value>,
    delivery: Option<Value>,
) -> Result<Value> {
    use theoremos_solver::projection::merge;
    let failure = |e: merge::Error| -> Result<Value> {
        match e {
            merge::Error::Missing(missing) => Ok(serde_json::json!({"missing":missing})),
            merge::Error::File(error) => Ok(serde_json::json!({"io": error})),
            merge::Error::Message(message) => Err(Error::from_reason(message)),
        }
    };
    let invalid = |e: serde_json::Error| Error::from_reason(e.to_string());
    if conditions.is_empty()
        && let Some(delivery) = delivery
    {
        let revisions: Vec<_> =
            serde_json::from_value(delivery["sources"].clone()).map_err(invalid)?;
        match merge::exact_delivery(
            project.as_ref(),
            &problem,
            delivery["seed"]
                .as_str()
                .ok_or_else(|| Error::from_reason("math_task_source_invalid"))?,
            &revisions,
            &changes,
            &imports,
        ) {
            Ok(Some(files)) => return Ok(serde_json::json!({"files": files})),
            Ok(None) => (),
            Err(error) => return failure(error),
        }
    }
    let changes: Vec<_> = serde_json::from_value(changes).map_err(invalid)?;
    let imports: Vec<_> = serde_json::from_value(imports).map_err(invalid)?;
    match merge::merge(project.as_ref(), &problem, &changes, &imports, &conditions) {
        Ok(files) => Ok(serde_json::json!({"files":files})),
        Err(error) => failure(error),
    }
}

#[napi]
pub fn solver_proof_imports(problem: Value, source: String) -> Result<Vec<String>> {
    theoremos_lean::constraints::proof_imports(&problem, &source).map_err(Error::from_reason)
}

#[napi]
pub fn omit_task_helpers(source: String, originals: Vec<Value>, names: Vec<String>) -> String {
    theoremos_solver::projection::merge::omit_helpers(source, &originals, &names)
}

#[napi]
pub fn task_declaration_start(source: String, offset: u32, floor: Option<u32>) -> Result<u32> {
    use theoremos_lean::declarations::{self, Mode};
    let byte = |position: u32| {
        let mut units = 0;
        for (byte, c) in source.char_indices() {
            if units == position {
                return Ok(byte);
            }
            units += c.len_utf16() as u32;
        }
        if units == position {
            Ok(source.len())
        } else {
            Err(Error::from_reason("math_task_source_offset_invalid"))
        }
    };
    let start = byte(offset)?;
    let floor = if let Some(floor) = floor {
        byte(floor)?
    } else {
        let line = source[..start].rfind('\n').map_or(0, |i| i + 1);
        declarations::scan(&source, Mode::Named)
            .iter()
            .filter(|r| r.end <= line)
            .map(|r| r.end)
            .max()
            .unwrap_or(0)
    };
    let start = theoremos_solver::projection::merge::start_with_doc(&source, start, floor);
    Ok(source[..start].encode_utf16().count() as u32)
}

#[napi]
pub fn conditional_task_source(input: Value) -> Result<String> {
    theoremos_solver::projection::syntax::conditional_source(&input).map_err(Error::from_reason)
}
#[napi]
pub fn conditional_task_expected(
    theorem: String,
    task_type: String,
    dependencies: Value,
) -> String {
    theoremos_solver::projection::syntax::conditional_expected(&theorem, &task_type, &dependencies)
}
#[napi]
pub fn task_source_references(source: String, offset: u32) -> Result<Value> {
    serde_json::to_value(theoremos_solver::projection::syntax::tokens(
        &source,
        offset as usize,
    ))
    .map_err(|e| Error::from_reason(e.to_string()))
}
#[napi]
pub fn task_binding_info(header: String, relative: u32, offset: u32) -> Result<Value> {
    theoremos_solver::projection::syntax::binding_info(&header, relative, offset)
        .map_err(Error::from_reason)
}

#[napi]
pub fn lean_projection_scopes(source: String) -> Vec<Value> {
    theoremos_lean::projection_scope::index(&source)
}

#[napi]
pub struct TaskSourceSnapshot(theoremos_solver::projection::lookup::snapshot::Snapshot);
#[napi]
impl TaskSourceSnapshot {
    #[napi(constructor)]
    pub fn new(problem: Value, commit: String, entries: Value) -> Result<Self> {
        let entries =
            serde_json::from_value(entries).map_err(|e| Error::from_reason(e.to_string()))?;
        theoremos_solver::projection::lookup::snapshot::Snapshot::new(problem, commit, entries)
            .map(Self)
            .map_err(Error::from_reason)
    }
    #[napi]
    pub fn needs_base(&self, task: Value) -> Result<bool> {
        self.0.needs_base(&task).map_err(Error::from_reason)
    }
    #[napi]
    pub fn project(&self, request: Value, original: Option<String>) -> Result<Value> {
        self.0
            .project(&request, original.as_deref())
            .map_err(Error::from_reason)
    }
    #[napi]
    pub fn expected(&self, task: Value, conditions: Vec<Value>) -> Option<String> {
        self.0.expected(&task, &conditions)
    }
}

#[napi]
pub fn render_task_file(problem: Value, source: String, edits: Value) -> Result<String> {
    let edits = serde_json::from_value(edits).map_err(|e| Error::from_reason(e.to_string()))?;
    theoremos_solver::projection::render::render(&problem, source, edits)
        .map_err(Error::from_reason)
}

#[napi]
pub fn lean_projection_notations(source: String, regions: Value) -> Result<Vec<Value>> {
    let regions: Vec<_> =
        serde_json::from_value(regions).map_err(|e| Error::from_reason(e.to_string()))?;
    theoremos_lean::projection_notation::index(&source, &regions).map_err(Error::from_reason)
}

#[napi]
pub fn projection_opens(sources: Value, declarations: Value) -> Result<Value> {
    let invalid = |e: serde_json::Error| Error::from_reason(e.to_string());
    let items: Vec<_> = serde_json::from_value(declarations).map_err(invalid)?;
    let index = theoremos_solver::projection::opens::build(
        sources
            .as_object()
            .ok_or_else(|| Error::from_reason("math_task_source_invalid"))?,
        &items,
    )
    .map_err(Error::from_reason)?;
    serde_json::to_value(index).map_err(invalid)
}

#[napi]
pub struct ProofReferenceSnapshot(theoremos_solver::projection::fingerprints::Snapshot);
#[napi]
impl ProofReferenceSnapshot {
    #[napi(constructor)]
    pub fn new(entries: Value) -> Result<Self> {
        let entries =
            serde_json::from_value(entries).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(Self(
            theoremos_solver::projection::fingerprints::Snapshot::new(entries),
        ))
    }
    #[napi(getter)]
    pub fn bytes(&self) -> f64 {
        self.0.bytes as f64
    }
    #[napi(getter)]
    pub fn context_digest(&self) -> String {
        self.0.context_digest.clone()
    }
    #[napi]
    pub fn inputs(
        &self,
        root: Value,
        references: Value,
        statement_only: bool,
        typed_root: bool,
    ) -> Result<Option<Vec<Value>>> {
        let invalid = |e: serde_json::Error| Error::from_reason(e.to_string());
        let root = serde_json::from_value(root).map_err(invalid)?;
        let references: Vec<_> = serde_json::from_value(references).map_err(invalid)?;
        Ok(self
            .0
            .inputs(&root, &references, statement_only, typed_root))
    }
}

#[napi]
pub fn has_task_connection(task: Value, assignment: Value) -> bool {
    theoremos_solver::projection::assignment::connection(&task, &assignment)
}
#[napi]
pub fn check_task_inputs(
    task: Value,
    assignment: Value,
    conditions: Vec<Value>,
    environment: String,
    problem: String,
) -> Result<()> {
    theoremos_solver::projection::assignment::authorize(
        &task,
        &assignment,
        &conditions,
        &environment,
        &problem,
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn lean_reference_report(
    stdout: String,
    marker: String,
    files: Vec<String>,
    options: Value,
) -> Result<Value> {
    let files = files.iter().map(String::as_str).collect::<Vec<_>>();
    theoremos_library::knowledge::enrichment::parse_reference_report(
        &stdout, &marker, &files, &options,
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn lean_declaration_exports(
    stdout: String,
    queries: Vec<Value>,
    options: Value,
) -> Result<Value> {
    theoremos_library::knowledge::enrichment::declaration_exports(&stdout, &queries, &options)
        .map_err(Error::from_reason)
}

#[napi]
pub fn lean_receipt_id(row: Value) -> String {
    theoremos_solver::receipts::receipt_id(&row)
}
#[napi]
pub fn classify_lean_verification(
    result: Value,
    command: String,
    root: String,
    expired: bool,
    packages: Option<String>,
    export_error: Option<String>,
) -> Value {
    theoremos_lean::verification::classify(
        &result,
        &command,
        &root,
        packages.as_deref(),
        expired,
        export_error.as_deref(),
    )
}

#[napi]
pub fn lean_reference_commands(
    name: String,
    modules: Vec<Value>,
    marker: String,
    options: Option<Value>,
) -> Result<Vec<String>> {
    theoremos_library::knowledge::enrichment::reference_commands(
        &name,
        &modules,
        &marker,
        options.as_ref(),
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn parse_lean_declaration_type(source: String, names: Vec<String>) -> Value {
    theoremos_lean::declaration_type::parse(
        &source,
        &names.iter().map(String::as_str).collect::<Vec<_>>(),
    )
}

#[napi]
pub fn lean_declaration_query(
    source: String,
    queries: Vec<Value>,
    options: Option<Value>,
) -> Result<String> {
    theoremos_library::knowledge::enrichment::declaration_query(&source, &queries, options.as_ref())
        .map_err(Error::from_reason)
}
