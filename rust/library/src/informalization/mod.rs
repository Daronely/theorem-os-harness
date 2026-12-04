//! Freeze and re-read the sources given to the proof explanation roles.
use crate::{formalization, io, knowledge::schema::parse_root, lean_task::current_environment};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{self, Mode, whitespace},
    image::hash,
    sources,
};

mod alignment;
pub mod evidence;
pub mod markdown;
pub mod report;
pub mod roles;

const LIMIT: usize = 16_000_000;
type Result<T> = std::result::Result<T, String>;
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "informalization_request_invalid".into())
}
fn parse(v: &Value) -> Result<Value> {
    parse_root("informalizationRequest", v).ok_or_else(|| "informalization_request_invalid".into())
}

pub fn read_run_state(directory: &Path) -> Result<Option<Value>> {
    let file = io::resolve(&directory.join("state.json"))?;
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let state = serde_json::from_str(&io::text(&file, 64_000_000)?).map_err(|e| e.to_string())?;
    parse_root("informalizationState", &state)
        .map(Some)
        .ok_or_else(|| "informalization_state_invalid".into())
}
pub fn validate_outline(outline: &Value) -> Result<Value> {
    parse_root("informalOutline", outline)
        .ok_or_else(|| "informalization_extraction_report_invalid".into())
}
fn utf8(path: &Path) -> Result<String> {
    String::from_utf8(io::bytes(path, LIMIT)?)
        .map_err(|_| "The encoded data was not valid for encoding utf-8".into())
}
fn directory(path: &Path, recursive: bool) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(recursive)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
fn freeze(path: &Path, s: &str) -> Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o400)
        .open(path)
        .map_err(|e| e.to_string())?;
    f.write_all(s.as_bytes())
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())
}
fn decls(source: &str) -> HashMap<String, (&'static str, String, String)> {
    let clean = declarations::without_comments(source);
    let regions = declarations::scan(&clean, Mode::Named);
    declarations::qualified_names(&clean, &regions)
        .into_iter()
        .zip(regions)
        .map(|(name, r)| {
            let body = clean[r.start..r.end]
                .split(whitespace)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            (name, (r.kind, r.declaration_type, body))
        })
        .collect()
}
fn binding(evidence: &Value, target: &Value, env: &Value, proof: &str) -> Result<Value> {
    let req = &evidence["request"];
    if req["environment"] != env["id"] || req["environmentDigest"] != env["dependencyDigest"] {
        return Err("informalization_formalization_environment_mismatch".into());
    }
    if !array(&evidence["targets"])?
        .iter()
        .any(|t| &t["name"] == target)
    {
        return Err("informalization_formalization_target_missing".into());
    }
    let declarations = decls(proof);
    for (name, (kind, header, body)) in decls(text(&evidence["candidate"]["source"])) {
        let found = declarations.get(&name);
        if !found.is_some_and(|(k, h, b)| {
            *k == kind && *h == header && (kind == "theorem" || *b == body)
        }) {
            return Err(format!(
                "informalization_formalization_declaration_changed: {name}"
            ));
        }
    }
    Ok(
        json!({"problemId":req["problemId"],"evidenceSha256":hash(canonical_json(evidence)),"statementSha256":evidence["sourceSha256"],"originalSha256":req["statementSha256"]}),
    )
}
const FORM_FILES: [&str; 3] = ["Statement.lean", "original.txt", "evidence.json"];

pub fn prepare(path: &Path, input: &Value) -> Result<Value> {
    let output = io::resolve(path)?;
    if output.try_exists().map_err(|e| e.to_string())? {
        return Err("informalization_directory_exists".into());
    }
    let real = |key: &str| fs::canonicalize(text(&input[key])).map_err(|e| e.to_string());
    let project = real("projectRoot")?;
    let proof = real("proofFile")?;
    let relative = proof
        .strip_prefix(&project)
        .ok()
        .and_then(Path::to_str)
        .filter(|s| !s.is_empty())
        .ok_or("informalization_proof_outside_project")?;
    let graph = sources::graph(
        project.to_str().ok_or("math_path_invalid")?,
        &[relative.to_owned()],
    )?;
    let mut total = 0;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let mut frozen = Vec::new();
    for item in graph {
        let file = sources::module_file(&item.module)?;
        if !sources::allowed(&file)
            || !sources::allowed(&item.file)
            || !crate::first_proof::simple_name(&item.module)
        {
            return Err(format!("informalization_source_excluded: {}", item.file));
        }
        let contents = utf8(&project.join(&item.file))?;
        if hash(&contents) != item.source_digest {
            return Err(format!("informalization_source_changed: {}", item.file));
        }
        if declarations::without_comments(&contents)
            .trim_start_matches(whitespace)
            .strip_prefix("module")
            .is_some_and(|s| s.is_empty() || s.starts_with(whitespace))
        {
            return Err(format!(
                "informalization_module_system_unsupported: {}",
                item.file
            ));
        }
        total += contents.len();
        if total > LIMIT {
            return Err("informalization_sources_too_large".into());
        }
        if !seen.insert(file.clone()) {
            return Err("informalization_source_graph_invalid".into());
        }
        files.push(json!({"module":item.module,"file":file,"origin":item.file,"bytes":contents.len(),"sha256":item.source_digest}));
        frozen.push((file, contents));
    }
    let last = files
        .last()
        .filter(|last| last["origin"] == relative)
        .ok_or("informalization_source_graph_invalid")?;
    let env = current_environment(text(&input["environment"]))
        .ok_or("informalization_environment_changed")?;
    let manifest = io::resolve(Path::new(text(&input["buildManifestRef"])))?;
    let mut req = json!({"schema":"theorem-os.informalization-request.v1","protocol":"lean-proof-informalization-v1","outputDelivery":input.get("outputDelivery").cloned().unwrap_or(json!("native-schema")),"environmentDigest":env["dependencyDigest"],"toolchain":env["toolchain"],"mathlibRevision":env["mathlibRevision"],"rootModule":last["module"],"sources":files,"buildManifestRef":manifest,"buildDigest":hash(io::text(&manifest,8_000_000)?)});
    for k in [
        "proofId",
        "target",
        "environment",
        "statement",
        "alignment",
        "explanationPolicy",
        "outlinePolicy",
        "language",
        "writer",
        "auditors",
        "batching",
        "maxRoundsPerBatch",
        "maxRunSeconds",
        "maxTurnSeconds",
        "maxCompileSeconds",
        "maxTotalTokens",
    ] {
        if let Some(v) = input.get(k) {
            req[k] = v.clone()
        }
    }
    let artifact = input
        .get("formalizationArtifact")
        .and_then(Value::as_str)
        .map(Path::new);
    if let Some(artifact) = artifact {
        if !req["statement"].is_null() {
            return Err("informalization_formalization_statement_conflict".into());
        }
        let evidence = formalization::read_artifact(artifact)?;
        req["statement"] = evidence["request"]["statement"].clone();
        req["formalization"] = binding(&evidence, &req["target"], env, &frozen.last().unwrap().1)?;
    }
    req["statementSha256"] = json!(req["statement"].as_str().map(hash));
    let req = parse(&req)?;
    let mut auditors = HashSet::new();
    if !array(&req["auditors"])?
        .iter()
        .all(|a| auditors.insert(text(&a["id"])))
    {
        return Err("informalization_auditor_id_duplicate".into());
    }
    directory(&output, false)?;
    for (file, contents) in frozen {
        let path = output.join("sources").join(file);
        directory(path.parent().unwrap(), true)?;
        freeze(&path, &contents)?;
    }
    if let Some(artifact) = artifact {
        let dest = output.join("formalization");
        directory(&dest, false)?;
        for name in FORM_FILES {
            freeze(&dest.join(name), &utf8(&artifact.join(name))?)?;
        }
        let copied = formalization::read_artifact(&dest)?;
        if req["formalization"]["evidenceSha256"] != hash(canonical_json(&copied)) {
            return Err("informalization_formalization_mismatch".into());
        }
    }
    freeze(&output.join("request.json"), &canonical_json(&req))?;
    fs::File::open(&output)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(req)
}
pub fn read(path: &Path) -> Result<Value> {
    let directory = io::resolve(path)?;
    let file = io::resolve(&directory.join("request.json"))?;
    let req = parse(&serde_json::from_str(&io::text(&file, LIMIT)?).map_err(|e| e.to_string())?)?;
    let env = current_environment(text(&req["environment"]))
        .ok_or("informalization_environment_changed")?;
    if req["environmentDigest"] != env["dependencyDigest"]
        || req["toolchain"] != env["toolchain"]
        || req["mathlibRevision"] != env["mathlibRevision"]
    {
        return Err("informalization_environment_changed".into());
    }
    let files = array(&req["sources"])?;
    if req["statementSha256"] != json!(req["statement"].as_str().map(hash))
        || files
            .last()
            .is_none_or(|s| s["module"] != req["rootModule"])
    {
        return Err("informalization_request_invalid".into());
    }
    let mut seen = HashSet::new();
    let mut frozen = Vec::new();
    for record in files {
        let file = text(&record["file"]);
        if !seen.insert(file)
            || sources::module_file(text(&record["module"]))? != file
            || !sources::allowed(file)
        {
            return Err("informalization_request_invalid".into());
        }
        let contents = utf8(&io::resolve(&directory.join("sources").join(file))?)?;
        if record["bytes"] != contents.len() || record["sha256"] != hash(&contents) {
            return Err(format!("informalization_source_changed: {file}"));
        }
        frozen.push(json!({"module":record["module"],"file":file,"text":contents}));
    }
    let mut result = json!({"request":req,"sources":frozen});
    if req.get("formalization").is_some() {
        let evidence = formalization::read_artifact(&directory.join("formalization"))?;
        let record = binding(
            &evidence,
            &req["target"],
            env,
            text(&frozen.last().unwrap()["text"]),
        )?;
        if req["formalization"] != record
            || req["statement"] != evidence["request"]["statement"]
            || req["statementSha256"] != record["originalSha256"]
        {
            return Err("informalization_formalization_mismatch".into());
        }
        result["formalization"] = evidence;
    }
    Ok(result)
}
