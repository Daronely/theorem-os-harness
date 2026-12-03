//! Collect the diagnostic records emitted by Lean before the authoring host freezes a candidate.
use super::{Result, compilation, context, text};
use crate::{author, catalog::hash, io, lean_task::current_environment};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path};
use theoremos_lean::{configuration::canonical_json, formalization_source::targets};

const INVALID: &str = "formalization_compilation_evidence_invalid";
const INCOMPLETE: &str = "formalization_compilation_evidence_incomplete";

fn json(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
fn valid_digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
fn successful(record: &Value, schema: &str, diagnostics: &Value) -> bool {
    record["schema"] == schema
        && record["authority"] == "advisory-lean-process"
        && record["exitCode"].as_f64() == Some(0.)
        && record["timedOut"] != true
        && record["aborted"] != true
        && ["environmentDigest", "sourceDigest"]
            .iter()
            .all(|&key| record[key] == diagnostics[key])
}
fn archive(
    directory: &Path,
    project: &Path,
    diagnostics: &Value,
    latest: &Value,
) -> Result<(Vec<Value>, Vec<Value>)> {
    let references = diagnostics["diagnosticArtifacts"]
        .as_array()
        .filter(|refs| !refs.is_empty())
        .ok_or(INVALID)?;
    let mut saved = Vec::with_capacity(references.len());
    let mut records = Vec::with_capacity(references.len());
    let mut bytes_seen = 0;
    for reference in references {
        let digest = text(&reference["digest"]);
        let path = format!(".lake/diagnostic-artifacts/{digest}.json");
        if !valid_digest(&reference["digest"])
            || reference["path"] != path
            || reference["captureComplete"] != true
            || ["environmentDigest", "sourceDigest"]
                .iter()
                .any(|&key| reference[key] != diagnostics[key])
        {
            return Err(INCOMPLETE.into());
        }
        let file = io::resolve(&project.join(&path))?;
        let bytes = io::bytes(&file, 32_000_000)?;
        if theoremos_lean::image::hash(&bytes) != digest {
            return Err("formalization_compilation_evidence_changed".into());
        }
        let raw = String::from_utf8_lossy(&bytes);
        let artifact = json(&raw)?;
        if !successful(&artifact, "theoremos.lean-diagnostics.v1", diagnostics)
            || artifact["toolIdentity"] != latest["toolIdentity"]
            || artifact["sourceCurrent"] != true
            || artifact["captureComplete"] != true
            || artifact["sourceFiles"] != latest["sourceFiles"]
            || ["stdout", "stderr"].iter().any(|&k| {
                artifact[k]
                    .as_str()
                    .is_none_or(|s| artifact[format!("{k}Sha256")] != hash(s))
            })
        {
            return Err(INVALID.into());
        }
        bytes_seen += bytes.len();
        if bytes_seen > 8_000_000 {
            return Err(INCOMPLETE.into());
        }
        let relative = format!("compilation-artifacts/{digest}.json");
        let output = io::resolve(&directory.join(&relative))?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(output.parent().unwrap())
            .map_err(|e| e.to_string())?;
        author::frozen(&output, &raw)?;
        records.push(json!({"digest":digest,"text":raw}));
        let mut archived = reference.clone();
        archived["path"] = relative.into();
        saved.push(archived);
    }
    Ok((saved, records))
}
pub fn capture(
    directory: &Path,
    source: &str,
    query: &str,
    environment: &str,
    library_files: &Value,
    diagnostics: &Value,
) -> Result<Value> {
    let directory = io::resolve(directory)?;
    let project = directory.join("project");
    let latest = json(&io::text(
        &io::resolve(&project.join(".lake/lean-diagnostics-latest.json"))?,
        4_000_000,
    )?)?;
    let source_digest = hash(source);
    if !successful(&latest, "theoremos.lean-diagnostics-latest.v1", diagnostics)
        || !valid_digest(&latest["toolIdentity"])
        || latest["sourceFiles"].as_array().is_none_or(|files| {
            !files
                .iter()
                .any(|f| f["file"] == "Formalization.lean" && f["digest"] == source_digest)
        })
    {
        return Err(INVALID.into());
    }
    let (artifacts, records) = archive(&directory, &project, diagnostics, &latest)?;
    let changed = "formalization_compilation_source_changed";
    let env = current_environment(environment).ok_or(changed)?;
    let read = |name: &str| io::text(&io::resolve(&project.join(name))?, isize::MAX as usize);
    if read("Formalization.lean")? != source || read("FormalizationContext.lean")? != query {
        return Err(changed.into());
    }
    for (file, digest) in library_files
        .as_object()
        .ok_or(changed)?
        .iter()
        .chain(env["files"].as_object().unwrap())
    {
        if library_files.get(file).is_some() && !crate::catalog::module_file(file) {
            return Err(changed.into());
        }
        if hash(&read(file)?) != text(digest) {
            return Err(changed.into());
        }
    }
    let path = ".lake/formalization-context.json";
    let context = io::text(&io::resolve(&project.join(path))?, 4_000_000)?;
    Ok(
        json!({"toolIdentity":latest["toolIdentity"],"latest":latest,"diagnosticArtifacts":artifacts,"artifactRecords":records,"contextExport":{"path":path,"digest":hash(&context),"text":context}}),
    )
}

pub fn query(options: &Value, targets: &Value) -> Result<String> {
    let protocol = if options["structureContext"] == true {
        if options["boundedLibraryContext"] == true {
            "kernel-v3"
        } else {
            "kernel-v2"
        }
    } else if options["semanticContext"] == true {
        "kernel-v1"
    } else if options["detailedContext"] == true {
        "detailed"
    } else {
        "legacy"
    };
    compilation::authoring_query(protocol, targets.as_array().ok_or(INVALID)?)
}

pub fn finish(
    directory: &Path,
    source: &str,
    environment: &str,
    library_files: &Value,
    options: &Value,
    diagnostics: &Value,
    library_pack: Option<&Value>,
) -> Result<String> {
    let targets = targets(source)?;
    let query = query(options, &targets)?;
    let retained = capture(
        directory,
        source,
        &query,
        environment,
        library_files,
        diagnostics,
    )?;
    let raw = retained["contextExport"]["text"].as_str().ok_or(INVALID)?;
    let declarations = targets.as_array().unwrap();
    let names: Vec<_> = declarations
        .iter()
        .map(|t| text(&t["name"]).to_owned())
        .collect();
    context::with_entries(
        raw,
        &names,
        options["boundedLibraryContext"] == true,
        |mut contexts| {
            for (key, required, message) in [
                (
                    "bindings",
                    options["detailedContext"] == true || options["structureContext"] == true,
                    "formalization_detailed_context_missing",
                ),
                (
                    "semantic",
                    options["semanticContext"] == true || options["structureContext"] == true,
                    "formalization_semantic_context_missing",
                ),
                (
                    "structures",
                    options["structureContext"] == true,
                    "formalization_structure_context_missing",
                ),
            ] {
                if required && contexts.values().any(|c| c.get(key).is_none()) {
                    return Err(message.into());
                }
            }
            let mut snapshot_targets = declarations.clone();
            for t in &mut snapshot_targets {
                t["context"] = contexts.shift_remove(text(&t["name"])).ok_or(INVALID)?;
            }
            let environment_digest =
                crate::lean_task::environment_digest(environment).ok_or(INVALID)?;
            let source_digest = hash(source);
            let snapshot = json!({"schema":"theorem-os.formalization-snapshot.v1","source":source,"sourceSha256":source_digest,
            "environment":environment,"environmentDigest":environment_digest,"targets":snapshot_targets});
            let snapshot_digest = hash(&canonical_json(&snapshot));
            let mut evidence = diagnostics.clone();
            let fields = evidence.as_object_mut().ok_or(INVALID)?;
            if let Some(pack) = library_pack {
                fields.insert("libraryPack".into(), pack.clone());
            }
            fields.extend(retained.as_object().unwrap().clone());
            if canonical_json(&evidence).len() > 8_000_000 {
                return Err(INCOMPLETE.into());
            }
            let compiled = json!({"source":source,"sourceSha256":source_digest,"environmentDigest":environment_digest,"targets":targets,
            "snapshot":snapshot,"snapshotDigest":snapshot_digest,"compilation":{"exitCode":0,"timedOut":false,
            "sourceSha256":source_digest,"environmentDigest":diagnostics["environmentDigest"],"diagnostics":evidence}});
            Ok(canonical_json(&compiled))
        },
    )
}
