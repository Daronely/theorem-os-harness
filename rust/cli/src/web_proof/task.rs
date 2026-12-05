//! Freeze the task, library dependencies and statement evidence for the Web proof worker.
use super::library::{self, Access};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{author::OpenRelease, formal_eval::frozen, formalization, io, lean_task};

type Result<T> = std::result::Result<T, String>;

fn bundled_library(release: &OpenRelease, source: &str, task: &str) -> Result<Option<Value>> {
    let digest = &release.manifest().environment_digest;
    let lock = release
        .select(json!({"source":source,"task":task,"environmentDigest":digest}))
        .map_err(|error| {
            if let Some(module) = error.strip_prefix("math_library_catalog_module_missing:") {
                format!("web_library_module_unavailable:{module}")
            } else if let Some(declaration) =
                error.strip_prefix("math_library_catalog_declaration_conflict:")
            {
                format!("web_library_declaration_conflict:{declaration}")
            } else {
                error
            }
        })?;
    release.materialize(&lock)
}

fn combine_library(compiled: &Value, configured: &Value) -> Result<Value> {
    let mut merged = compiled.clone();
    for (key, field, conflict) in [
        ("modules", "source", "math_library_pack_source_conflict"),
        (
            "requires",
            "digest",
            "math_library_pack_requirement_conflict",
        ),
    ] {
        let Some(incoming) = configured.get(key) else {
            continue;
        };
        let incoming = incoming.as_array().ok_or("math_library_pack_invalid")?;
        if merged.get(key).is_none() {
            merged[key] = json!([]);
        }
        let rows = merged[key]
            .as_array_mut()
            .ok_or("math_library_pack_invalid")?;
        for row in incoming {
            let file = row["file"].as_str().ok_or("math_library_pack_invalid")?;
            if let Some(previous) = rows.iter().find(|previous| previous["file"] == file) {
                if previous[field] != row[field] {
                    return Err(format!("{conflict}: {file}"));
                }
            } else {
                rows.push(row.clone());
            }
        }
    }
    Ok(merged)
}

fn task_library(
    request: &Value,
    evidence: Option<&Value>,
    source: &str,
    task: &str,
    release: Option<&OpenRelease>,
) -> Result<Option<Value>> {
    let compiled = evidence.and_then(|e| e["compilation"]["diagnostics"].get("libraryPack"));
    let configured = request["researchConfiguration"]
        .get("libraryPack")
        .filter(|pack| !pack.is_null());
    match (compiled, configured) {
        (Some(compiled), Some(configured)) => {
            // The merged pack is fully checked by bootstrap. Check the second packet's shape before merging.
            let pack: theoremos_library::author::LibraryPack =
                serde_json::from_value(configured.clone())
                    .map_err(|_| "math_library_pack_invalid")?;
            if pack.schema != compiled["schema"] || pack.modules.is_empty() {
                return Err("math_library_pack_invalid".into());
            }
            combine_library(compiled, configured).map(Some)
        }
        (Some(pack), None) | (None, Some(pack)) => Ok(Some(pack.clone())),
        (None, None) => match release {
            Some(release) => bundled_library(release, source, task),
            None => Ok(None),
        },
    }
}

pub(super) fn prepare(directory: &Path, request: &Value) -> Result<(Value, Option<Access>)> {
    let environment = request["input"]["environment"]
        .as_str()
        .unwrap_or("standard");
    let release = library::release(environment)?;
    let receipt = seed(
        directory,
        request,
        release.as_ref().map(|(release, _)| release),
        None,
    )?;
    Ok((receipt, release.map(|(_, access)| access)))
}

pub(super) fn seed(
    directory: &Path,
    request: &Value,
    release: Option<&OpenRelease>,
    installed: Option<Value>,
) -> Result<Value> {
    let input = &request["input"];
    let source = input["source"].as_str().ok_or("lean_task_input_invalid")?;
    let task = input["task"].as_str().ok_or("lean_task_input_invalid")?;
    let environment = match input.get("environment") {
        Some(value) => value.as_str().ok_or("lean_task_input_invalid")?,
        None => "standard",
    };
    let id = input["formalizationId"].as_str();
    let compiled = request
        .get("compiledFormalization")
        .filter(|e| !e.is_null());
    let approved = request.get("formalization").filter(|e| !e.is_null());
    if (compiled.is_some() && approved.is_some())
        || id.is_some() != (compiled.is_some() || approved.is_some())
    {
        return Err("formalization_binding_missing".into());
    }
    let evidence = match (compiled, approved) {
        (Some(e), _) => Some(formalization::parse_compiled(e)?),
        (_, Some(e)) => Some(formalization::parse(e)?),
        _ => None,
    };
    if let Some(e) = evidence.as_ref()
        && (e["request"]["problemId"].as_str() != id
            || e["candidate"]["source"] != source
            || e["request"]["environment"] != environment)
    {
        return Err("formalization_binding_changed".into());
    }
    let library = match installed {
        Some(pack) => Some(pack),
        None => task_library(request, evidence.as_ref(), source, task, release)?,
    };
    let env = env::vars().collect();
    let task_file = directory.join("task.md");
    let (workspace, receipt, instructions) = if let Some(e) =
        evidence.as_ref().filter(|_| approved.is_some())
    {
        let frozen = directory.join("formalized");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&frozen)
            .map_err(|error| error.to_string())?;
        formalization::write_artifact(&frozen, &canonical_json(e))?;
        let seeded = formalization::seed::bootstrap(&frozen, library.as_ref(), &env)?;
        let seed_file = seeded["taskFile"]
            .as_str()
            .ok_or("formalization_solver_seed_changed")?;
        let instructions = format!(
            "{}\n\nAdditional research instructions:\n{task}\n",
            io::text(Path::new(seed_file), 300_000)?,
        );
        (
            seeded["workspaceRoot"].clone(),
            seeded["receiptFile"].clone(),
            instructions,
        )
    } else {
        let compiled_task = evidence.as_ref().map(|e| {
            let identity = json!({
                "requestDigest":e["requestDigest"],"inputDigest":e["inputDigest"],
                "sourceSha256":e["sourceSha256"],"snapshotDigest":e["snapshotDigest"],"targets":e["targets"],
            });
            format!(
                "Prove every frozen Lean target. Natural-language meaning is still under independent review.\nOriginal problem:\n{}\nOriginal SHA256: {}\nCompiled candidate SHA256: {}\nPreserve all definitions, assumptions and target declarations.\n{task}",
                e["request"]["statement"].as_str().unwrap_or_default(),
                e["request"]["statementSha256"].as_str().unwrap_or_default(),
                hash(canonical_json(&identity)),
            )
        });
        if evidence.as_ref().is_some_and(|e| {
            e["request"]["environmentDigest"].as_str() != lean_task::environment_digest(environment)
        }) {
            return Err("lean_task_environment_changed".into());
        }
        let mut seed = json!({"source":source,"task":compiled_task.as_deref().unwrap_or(task),"environment":environment});
        if let Some(library) = library {
            seed["libraryPack"] = library;
        }
        let receipt = lean_task::bootstrap(&directory.join("workspace"), &seed, &env, None)?;
        let instructions = if let Some(e) = evidence.as_ref() {
            frozen(
                &directory.join("compiled-formalization.json"),
                &canonical_json(e),
            )?;
            let compiled_task = compiled_task
                .as_deref()
                .ok_or("formalization_binding_missing")?;
            format!("{compiled_task}\nProve every target in generated/problem/Submission.lean.\n")
        } else {
            format!(
                "{task}\nOverall run objective: prove every original target in generated/problem/Submission.lean, preserving all original declarations. In cooperative mode, complete only your current assignment and preserve other original goal proofs, including existing sorry placeholders; the host integrates checked tasks and verifies all targets.\n"
            )
        };
        (
            receipt["workspaceRoot"].clone(),
            receipt["activeProblemPath"].clone(),
            instructions,
        )
    };
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&task_file)
        .and_then(|mut file| file.write_all(instructions.as_bytes()))
        .map_err(|error| error.to_string())?;
    Ok(json!({"workspaceRoot":workspace,"activeProblemPath":receipt,"taskFile":task_file}))
}

pub(super) fn continuation(directory: &Path, request: &Value, task: &Value) -> Result<()> {
    let continuation = &request["continuation"];
    let selection = &request["input"]["continueFrom"];
    if selection.is_null() && continuation.is_null() {
        return Ok(());
    }
    let invalid = "math_web_continuation_binding_invalid";
    let text = |field, limit| {
        continuation[field]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= limit && !s.contains('\0'))
            .ok_or(invalid)
    };
    let source = continuation["source"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 16_000_000)
        .ok_or(invalid)?;
    let source_digest = hash(source);
    for field in ["sourceDigest", "environmentDigest", "file", "taskVersion"] {
        if !selection[field].is_null() && selection[field] != continuation[field] {
            return Err(invalid.into());
        }
    }
    // The selected snapshot digest can cover several files. Verify the attachment bytes separately.
    if request["continuationSourceSha256"] != source_digest {
        return Err(invalid.into());
    }
    for field in ["runId", "taskId", "commit", "label"] {
        if selection[field] != continuation[field] {
            return Err(invalid.into());
        }
    }
    let run_id = text("runId", 128)?;
    let label = format!("{} ({})", text("label", 200)?, text("file", 1000)?);
    let mut units = 0;
    let label = label
        .chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= 1000
        })
        .collect::<String>();
    let mut provenance = json!({"source":label,"runId":run_id,"evidence":"recorded-not-replayed"});
    let commit = text("commit", 128)?;
    if matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        provenance["commit"] = commit.into();
    }
    let task_file = Path::new(task["taskFile"].as_str().ok_or(invalid)?);
    let receipt_file = Path::new(task["activeProblemPath"].as_str().ok_or(invalid)?);
    let receipt = super::read_json(receipt_file, 512 * 1024)?;
    let manifest = json!({
        "schema":"theorem-os.continuation-input.v1",
        "taskDigest":hash(io::text(task_file, 500_000)?),
        "problemReceiptDigest":hash(canonical_json(&receipt)),
        "attachments":[{
            "id":"previous-version","kind":"proof-source","path":"continuation-previous.lean",
            "bytes":source.len(),"sha256":source_digest,"provenance":provenance
        }]
    });
    frozen(&directory.join("continuation-previous.lean"), source)?;
    frozen(
        &directory.join("continuation-input.json"),
        &canonical_json(&manifest),
    )
}
