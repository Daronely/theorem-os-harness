//! Publish a proof workspace only after the complete formalization artifact validates.
use super::{Result, read_artifact, text};
use crate::{
    author::{self, pack},
    catalog::hash,
    io, lean_task,
};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io::Write, path::Path};
use theoremos_lean::configuration::canonical_json;

fn seed_library(
    compiled: Option<&Value>,
    replacement: Option<&Value>,
) -> Result<(Option<Value>, Value)> {
    let Some(selected) = replacement.or(compiled) else {
        return Ok((None, Value::Null));
    };
    let pack: pack::Pack = serde_json::from_value(selected.clone()).map_err(|e| e.to_string())?;
    pack::validate(&pack)?;
    let files = pack
        .modules
        .iter()
        .map(|m| (m.file.clone(), hash(&m.source)))
        .collect::<HashMap<_, _>>();
    if let Some(compiled) = compiled {
        for module in compiled["modules"]
            .as_array()
            .ok_or("formalization_library_source_changed")?
        {
            if files.get(text(&module["file"])) != Some(&hash(text(&module["source"]))) {
                return Err("formalization_library_source_changed".into());
            }
        }
    }
    let expected = json!({"digest":pack.digest(),"files":files});
    Ok((Some(json!(pack)), expected))
}
fn stage(
    directory: &Path,
    workspace: &Path,
    input: &Value,
    env: &HashMap<String, String>,
) -> Result<()> {
    let temporary = tempfile::Builder::new()
        .prefix(".workspace-")
        .tempdir_in(directory)
        .map_err(|e| e.to_string())?;
    let staging = temporary.path().join("workspace");
    let mut receipt = lean_task::bootstrap(&staging, input, env, None)?;
    receipt["workspaceRoot"] = json!(workspace);
    receipt["projectRoot"] = json!(workspace.join("generated/problem"));
    receipt["activeProblemPath"] = json!(workspace.join("active-problem.json"));
    let mut rewritten = tempfile::NamedTempFile::new_in(&staging).map_err(|e| e.to_string())?;
    rewritten
        .write_all(canonical_json(&receipt).as_bytes())
        .and_then(|()| rewritten.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    rewritten
        .persist(staging.join("active-problem.json"))
        .map_err(|e| e.to_string())?;
    author::sync(&staging)?;
    fs::rename(staging, workspace).map_err(|e| e.to_string())?;
    author::sync(directory)
}
pub fn bootstrap(
    directory: &Path,
    replacement: Option<&Value>,
    env: &HashMap<String, String>,
) -> Result<Value> {
    let directory = io::resolve(directory)?;
    let artifact = directory.join("artifact");
    let evidence = read_artifact(&artifact)?;
    let request = &evidence["request"];
    if request["statementOnly"] == true {
        return Err("formalization_statement_only_no_proof_task".into());
    }
    let (pack, expected) = seed_library(
        evidence["compilation"]["diagnostics"].get("libraryPack"),
        replacement,
    )?;
    let authority = if evidence["schema"] == "theorem-os.formalization-evidence.v4" {
        "Statement check authority: compiler. No independent semantic review was performed."
    } else {
        "Statement review authority: model."
    };
    let short = format!(
        "Prove every frozen target of {}.\nOriginal SHA256: {}\nFormalization evidence SHA256: {}\n{authority} Preserve all definitions, assumptions and target declarations.",
        text(&request["problemId"]),
        text(&request["statementSha256"]),
        hash(&canonical_json(&evidence))
    );
    let workspace = io::resolve(&directory.join("workspace"))?;
    if !workspace.try_exists().map_err(|e| e.to_string())? {
        let mut input = json!({"source":evidence["candidate"]["source"],"environment":request["environment"],"task":short});
        if let Some(pack) = pack {
            input["libraryPack"] = pack
        }
        stage(&directory, &workspace, &input, env)?;
    }
    let receipt_file = workspace.join("active-problem.json");
    let receipt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(lean_task::read(&receipt_file, env))?;
    if receipt["contract"]["formalStatement"] != evidence["candidate"]["source"]
        || receipt["contract"]["informalStatement"] != short
        || receipt["environmentDigest"] != request["environmentDigest"]
        || receipt["libraryPack"] != expected
    {
        return Err("formalization_solver_seed_changed".into());
    }
    let task = format!(
        "{short}\n\nOriginal problem (verbatim):\n\n{}\n",
        text(&request["statement"])
    );
    let file = io::resolve(&directory.join("task.md"))?;
    if file.exists() {
        if io::text(&file, 300_000)? != task {
            return Err("formalization_solver_task_changed".into());
        }
    } else {
        let mut pending = tempfile::NamedTempFile::new_in(&directory).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        pending
            .write_all(task.as_bytes())
            .and_then(|()| {
                pending
                    .as_file()
                    .set_permissions(fs::Permissions::from_mode(0o400))
            })
            .and_then(|()| pending.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        pending
            .persist_noclobber(&file)
            .map_err(|e| e.to_string())?;
        author::sync(&directory)?;
    }
    Ok(
        json!({"artifact":artifact,"workspaceRoot":workspace,"receiptFile":receipt_file,"taskFile":file,"runArguments":["--workspace",workspace,"--receipt-file",receipt_file,"--task-file",file,"--build-manifest",request["buildManifestRef"],"--output",directory.join("result.json")]}),
    )
}
