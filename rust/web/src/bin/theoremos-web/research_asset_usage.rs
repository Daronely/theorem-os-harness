//! Project recorded Lean references without exposing runs outside the viewer's access.
use crate::{
    ReadError, identity::digest, research_projects::asset_bindings, run_list::read_owned_runs,
    run_observations::items,
};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

pub(super) fn uses(data: &Path, viewer: &str, release: &Value) -> Result<Vec<Value>, ReadError> {
    if viewer == "public" || !release["mathematics"].is_object() {
        return Ok(Vec::new());
    }
    let mut candidates: Vec<(Value, Option<String>)> = read_owned_runs(data, viewer)?
        .into_iter()
        .map(|run| (run, None))
        .collect();
    let mut positions: HashMap<String, usize> = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, (run, _))| Some((run["id"].as_str()?.to_owned(), index)))
        .collect();
    for binding in asset_bindings(data, viewer, None, true)? {
        if let Some(id) = binding.run["id"].as_str() {
            let index = *positions.entry(id.to_owned()).or_insert(candidates.len());
            let candidate = (binding.run, Some(binding.project_id));
            if index == candidates.len() {
                candidates.push(candidate);
            } else {
                candidates[index] = candidate;
            }
        }
    }
    let modules = pack_modules(&release["mathematics"]["pack"]);
    let mut results = Vec::new();
    for (run, project) in candidates {
        let mut tasks = task_uses(&run, release, &modules);
        let accepted = accepted_uses(&run, release, &modules);
        let other = accepted
            .into_iter()
            .filter(|record| {
                !tasks
                    .iter()
                    .any(|task| task["theorem"] == record["theorem"])
            })
            .collect::<Vec<_>>();
        tasks.extend(other);
        for mut item in tasks {
            if let Some(project) = &project {
                item["projectId"] = project.as_str().into();
            }
            results.push(item);
        }
    }
    Ok(results)
}

fn pack_modules(pack: &Value) -> HashMap<&str, String> {
    items(pack, "modules")
        .iter()
        .filter_map(|module| Some((module["file"].as_str()?, digest(module["source"].as_str()?))))
        .collect()
}

fn record(run: &Value, release: &Value) -> Value {
    json!({
        "assetId": release["assetId"], "version": release["version"], "digest": release["digest"],
        "runId": run["id"], "status": "checked-reference", "evidence": "recorded-not-replayed",
    })
}

fn task_uses(run: &Value, release: &Value, modules: &HashMap<&str, String>) -> Vec<Value> {
    let observation = &run["observation"];
    let declarations = items(&release["mathematics"], "declarations");
    items(&observation["inspection"], "tasks")
        .iter()
        .filter_map(|task| {
            let proof = &task["proof"];
            let refs = &proof["actualReferences"];
            if refs["sourceCommit"].as_str().is_none() || refs["sourceCommit"] != proof["commit"] {
                return None;
            }
            let references: Vec<_> = items(refs, "proof")
                .iter()
                .filter(|reference| {
                    let Some(file) = reference["file"].as_str() else {
                        return false;
                    };
                    modules.get(file).is_some_and(|hash| {
                        items(refs, "inputs")
                            .iter()
                            .any(|input| input["file"] == file && input["digest"] == *hash)
                    }) && declarations.iter().any(|declaration| {
                        declaration["file"] == file && declaration["name"] == reference["name"]
                    })
                })
                .collect();
            if references.is_empty() {
                return None;
            }
            let checks: Vec<_> = items(observation, "checks")
                .iter()
                .filter(|check| {
                    check["taskId"] == task["id"]
                        && check["taskVersion"] == task["version"]
                        && check["commit"] == refs["sourceCommit"]
                        && check["sourceDigest"] == proof["sourceDigest"]
                        && check["environmentDigest"] == refs["environmentDigest"]
                        && check["record"]["passed"] == true
                })
                .filter_map(|check| check["id"].as_str())
                .collect();
            if checks.is_empty() {
                return None;
            }
            let mut row = record(run, release);
            row["taskId"] = task["id"].clone();
            row["taskVersion"] = task["version"].clone();
            if let Some(theorem) = task.get("theorem") {
                row["theorem"] = theorem.clone();
            }
            row["scope"] = "task".into();
            row["proofStatus"] = proof["status"].clone();
            row["references"] = json!(references);
            row["checkRefs"] = json!(checks);
            Some(row)
        })
        .collect()
}

fn hex(value: &Value, bytes: &[usize]) -> bool {
    value.as_str().is_some_and(|text| {
        bytes.contains(&text.len())
            && text
                .bytes()
                .all(|ch| matches!(ch, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn checked_targets(run: &Value) -> Option<(&Value, &[Value], &[Value])> {
    let observed = &run["observation"];
    let problem = &observed["inspection"]["problem"];
    let result = &run["result"];
    let report = &result["report"];
    let evaluator = &report["evaluator"];
    let check = &evaluator["verification"];
    let batch = &check["verification"];
    let commit = &check["commit"];
    let targets = items(problem, "targets");
    let rows = items(batch, "results");
    if run["status"] != "completed"
        || result["status"] != "evaluated_passed"
        || report["status"] != "evaluated_passed"
        || report["runId"] != observed["solverRunId"]
        || report["problemId"] != problem["id"]
        || evaluator["status"] != "passed"
        || evaluator["method"] != "host-lean-kernel-all-targets"
        || check["passed"] != true
        || !hex(commit, &[40, 64])
        || *commit != report["solution_commit"]
        || !hex(&check["sourceDigest"], &[64])
        || batch["schema"] != "deepscientist.mathematics.verification-batch/v1"
        || batch["status"] != "kernel_verified"
        || batch["targetCommit"] != *commit
        || targets.is_empty()
        || rows.len() != targets.len()
    {
        return None;
    }
    rows.iter()
        .zip(targets)
        .all(|(row, target)| {
            row["status"] == "kernel_verified"
                && row["targetCommit"] == *commit
                && row["claim"] == "statement"
                && row["proofPath"] == target["proofPath"]
                && row["theoremName"] == target["theoremName"]
                && row["sourceDeclarationHash"] == target["declarationHash"]
                && target["declarationHash"]
                    .as_str()
                    .is_some_and(|hash| !hash.is_empty())
                && row["receiptId"].as_str().is_some_and(|id| !id.is_empty())
        })
        .then_some((check, rows, targets))
}

fn accepted_uses(run: &Value, release: &Value, modules: &HashMap<&str, String>) -> Vec<Value> {
    let Some((check, rows, targets)) = checked_targets(run) else {
        return Vec::new();
    };
    let config = &run["researchConfiguration"];
    let Some(selected) = items(config, "libraries").iter().find(|selected| {
        ["assetId", "version", "digest"]
            .iter()
            .all(|key| selected["ref"][key] == release[key])
    }) else {
        return Vec::new();
    };
    let installed = pack_modules(&config["libraryPack"]);
    let pinned = pack_modules(&selected["mathematics"]["pack"]);
    if modules
        .iter()
        .any(|(file, hash)| installed.get(file) != Some(hash) || pinned.get(file) != Some(hash))
    {
        return Vec::new();
    }
    rows.iter()
        .zip(targets)
        .filter_map(|(row, target)| {
            let proof = items(&row["declarationReferences"], "proof");
            let references: Vec<_> = items(&release["mathematics"], "declarations")
                .iter()
                .filter(|decl| {
                    proof.iter().any(|reference| {
                        reference["name"] == decl["name"] && reference["file"] == decl["file"]
                    })
                })
                .map(|decl| json!({"name":decl["name"],"file":decl["file"]}))
                .collect();
            if references.is_empty() {
                return None;
            }
            let mut item = record(run, release);
            item["scope"] = "original-proof".into();
            item["theorem"] = target["theoremName"].clone();
            item["proofPath"] = target["proofPath"].clone();
            item["commit"] = check["commit"].clone();
            item["sourceDigest"] = check["sourceDigest"].clone();
            item["proofStatus"] = "checked".into();
            item["references"] = json!(references);
            item["checkRefs"] = json!([row["receiptId"]]);
            Some(item)
        })
        .collect()
}
