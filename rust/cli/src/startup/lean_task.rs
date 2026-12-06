//! Admit the Lean projects supported by the independent context compiler and verifier.
use super::{Git, RESTRICTED, Result, digest, read};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::{
    constraints,
    declarations::{self, Mode},
};
use theoremos_library::lean_task;

pub(super) fn is_mathlib(receipt: &Value) -> bool {
    matches!(
        receipt["environment"].as_str(),
        Some(
            "mathlib"
                | "openai-math"
                | "openai-math-cartier-reviewed-v1"
                | "openai-math-character-reviewed-v1"
        )
    )
}

pub(super) async fn reference(
    git: &Git,
    workspace: &Path,
    raw: &Value,
    native_build: bool,
) -> Result<Value> {
    let receipt = lean_task::read(&workspace.join("active-problem.json"), &git.env)
        .await
        .map_err(|reason| {
            if reason == "lean_task_environment_changed" {
                "lean_task_identity_changed".to_owned()
            } else {
                reason
            }
        })?;
    if &receipt != raw {
        return Err("lean_task_identity_changed".into());
    }
    let source = receipt["contract"]["formalStatement"]
        .as_str()
        .ok_or(RESTRICTED)?;
    let regions = declarations::scan(source, Mode::Named);
    let names = declarations::qualified_names(source, &regions);
    let mut local = HashSet::new();
    let mathlib = native_build && is_mathlib(&receipt);
    let custom_lake = receipt.get("lakeProject").is_some();
    if (!mathlib && receipt["environment"] != "standard")
        || !receipt["toolchain"]
            .as_str()
            .is_some_and(theoremos_solver::proof::supports_toolchain)
        || (receipt.get("libraryBinding").is_some() && !mathlib)
        || (custom_lake && !native_build)
        || source.len() > 65536
        || regions.len() != receipt["declarations"].as_array().ok_or(RESTRICTED)?.len()
        || names.iter().any(|name| {
            !local.insert(name.rsplit('.').next().unwrap())
                || !name.split('.').all(|s| {
                    !s.is_empty()
                        && s.bytes().enumerate().all(|(i, b)| {
                            b.is_ascii_alphabetic()
                                || b == b'_'
                                || (i > 0 && (b.is_ascii_digit() || b == b'\''))
                        })
                })
        })
    {
        return Err(RESTRICTED.into());
    }
    let problem =
        theoremos_solver::problem::from_authenticated_receipt(workspace, &receipt, &git.env)
            .await?;
    let project = Path::new(receipt["projectRoot"].as_str().unwrap());
    let mut seed = problem["trustedFiles"].clone();
    let mut modules = HashMap::new();
    if let Some(frozen) = problem["frozenFiles"].as_object() {
        for (file, hash) in frozen {
            let bytes = read(&project.join(file))?;
            if digest(&bytes) != *hash {
                return Err("math_library_pack_changed".into());
            }
            seed[file] = hash.clone();
            modules.insert(file.clone(), String::from_utf8(bytes)?);
        }
    }
    if !(mathlib
        || custom_lake
        || theoremos_solver::proof::supports_frozen_imports(source, &modules)?)
    {
        return Err(RESTRICTED.into());
    }
    constraints::check(project, &problem).map_err(|e| e.to_string())?;
    seed["Submission.lean"] = json!(digest(source));
    let mut expected = receipt;
    for key in ["workspaceRoot", "projectRoot", "activeProblemPath"] {
        expected.as_object_mut().unwrap().shift_remove(key);
    }
    Ok(json!({"receipt":expected,"problem":problem,"seed":seed}))
}

pub(super) async fn assert_host_current(
    problem: &Value,
    git_env: &HashMap<String, String>,
) -> Result<()> {
    if problem["libraryBinding"].get("hostConfiguration").is_none() {
        return Ok(());
    }
    let path = Path::new(problem["activeProblemPath"].as_str().ok_or(RESTRICTED)?);
    let receipt = lean_task::read(path, git_env).await?;
    if digest(super::canonical(&receipt)) != problem["receiptDigest"] {
        return Err("library_host_binding_changed".into());
    }
    let project = Path::new(receipt["projectRoot"].as_str().ok_or(RESTRICTED)?);
    if let Some(frozen) = problem["frozenFiles"].as_object() {
        for (file, hash) in frozen {
            if digest(read(&project.join(file))?) != *hash {
                return Err("math_library_pack_changed".into());
            }
        }
    }
    Ok(())
}
