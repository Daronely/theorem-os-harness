//! Freeze a catalog identity and install the explicitly imported source closure.
use super::Result;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path};
use theoremos_lean::{image::hash, sources::module_file};
use theoremos_library::{author::OpenRelease, formal_eval::frozen, io};

fn identity(file: &Path, digest: &str, release: &OpenRelease) -> Value {
    let catalog = release.manifest();
    let modules = catalog
        .modules
        .iter()
        .map(|module| json!({"file": module.file, "digest": module.sha256}))
        .collect::<Vec<_>>();
    json!({"file":file,"digest":digest,"id":catalog.id,"revision":catalog.revision,
        "environmentDigest":catalog.environment_digest,"modules":modules})
}

pub(super) fn prepare(file: &Path, digest: &str, request: &Value) -> Result<Value> {
    let file = io::resolve(file)?;
    let release = OpenRelease::open(&file, digest)?;
    if request["environment"] != "mathlib"
        || request["environmentDigest"] != release.manifest().environment_digest
    {
        return Err("formalization_library_environment_changed".into());
    }
    Ok(identity(&file, digest, &release))
}

pub(super) fn select(request: &Value, sources: &[&str]) -> Result<Option<Value>> {
    let Some(config) = request.get("library") else {
        return Ok(None);
    };
    let file = Path::new(config["file"].as_str().unwrap());
    let digest = config["digest"].as_str().unwrap();
    let release = OpenRelease::open(file, digest)?;
    if identity(file, digest, &release) != *config {
        return Err("formalization_library_changed".into());
    }
    let mut required_files = Vec::new();
    for source in sources {
        for module in theoremos_lean::header::header(source)?.imports {
            let name = module.name.replace(['«', '»'], "");
            if name.starts_with("Submission.Library.") {
                required_files.push(module_file(&name)?);
            }
        }
    }
    required_files.sort_unstable();
    required_files.dedup();
    let lock = release
        .select(
            json!({"source":"","task":"","automatic":false,"requiredFiles": required_files,
            "environmentDigest":config["environmentDigest"]}),
        )
        .map_err(|error| format!("formalization_library_selection_failed: {error}"))?;
    release.materialize(&lock)
}

pub(super) fn install(project: &Path, pack: Option<&Value>) -> Result<Value> {
    let mut digests = serde_json::Map::new();
    if let Some(pack) = pack {
        for module in pack["modules"].as_array().unwrap() {
            let file = module["file"].as_str().unwrap();
            let source = module["source"].as_str().unwrap();
            let path = project.join(file);
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(path.parent().unwrap())
                .map_err(|error| error.to_string())?;
            frozen(&path, source)?;
            digests.insert(file.to_owned(), hash(source).into());
        }
    }
    Ok(Value::Object(digests))
}

pub(super) fn instruction(request: &Value, instructions: &mut String) {
    if let Some(modules) = request["library"]["modules"].as_array() {
        instructions.push_str("\nA project library is available. Import only modules needed for the formulation. Available imports include:");
        for module in modules.iter().take(48) {
            let file = module["file"].as_str().unwrap();
            instructions.push_str("\nimport ");
            instructions.push_str(&file.trim_end_matches(".lean").replace('/', "."));
        }
    }
}
