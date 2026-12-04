//! Reload the public Lean-Eval receipt and its installed library against the selected benchmark.
mod contract;
mod installed;
use crate::{catalog, io, knowledge::schema::parse_root, trim};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};
use theoremos_lean::lean_eval::history;

type Result<T> = std::result::Result<T, String>;
type Env = HashMap<String, String>;
pub const CURRENT: &str = "38361be884302c7edce1908c4aef8296eb2cb27e";
pub const BOARD: &str = "https://leanprover.github.io/lean-eval-leaderboard/site-data/v2/groups/formalization-evaluation.json";
const INVALID: &str = "LeanEval bootstrap receipt is invalid or not pinned";
fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn hash(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn optional(v: &Value, k: &str, f: impl FnOnce(&Value) -> bool) -> bool {
    v.get(k).is_none_or(f)
}
fn validate(r: &Value, current: &str) -> Result<()> {
    let nonblank = |v: &Value| v.as_str().is_some_and(|s| !trim(s).is_empty());
    let time = |v: &Value| v.as_f64().is_some_and(|n| n > 0.);
    let slot = |v: &Value| {
        v.as_f64()
            .is_some_and(|n| (1.0..=64.).contains(&n) && n.fract() == 0.)
    };
    if r["schema"] != "deepscientist.mathematics.lean-eval-bootstrap-receipt.v1"
        || !nonblank(&r["receiptId"])
        || !r["problemId"].as_str().is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        || !hash(&r["catalogHash"])
        || !nonblank(&r["leaderboardSource"])
        || !optional(r, "evaluationMode", |v| {
            matches!(v.as_str(), Some("official" | "benchmark"))
        })
        || !optional(r, "benchmarkProfile", |v| v == history::PROFILE)
        || !optional(r, "leaderboardHash", hash)
        || !optional(r, "leaderboardGeneratedAt", time)
        || !time(&r["createdAt"])
        || !["workspaceRoot", "projectRoot", "activeProblemPath"]
            .iter()
            .all(|k| r[k].is_string())
        || !optional(r, "sourceProjectRoot", Value::is_string)
        || !optional(r, "verifierProjectRoot", Value::is_string)
        || !r["contract"].is_object()
        || !r["solverOwnedFiles"].is_array()
        || !r["trustedFiles"].is_array()
        || !optional(r, "theoryModules", slot)
        || !optional(r, "certificateSlots", slot)
        || !optional(r, "libraryBinding", |v| {
            parse_root("effectiveLibraryBinding", v).is_some()
        })
        || !optional(r, "libraryPack", |v| {
            v.as_object().is_some_and(|o| o.len() == 2)
                && hash(&v["digest"])
                && v["files"]
                    .as_object()
                    .is_some_and(|files| files.values().all(hash))
        })
        || (r["leaderboardSource"] == BOARD
            && (!hash(&r["leaderboardHash"]) || !time(&r["leaderboardGeneratedAt"])))
    {
        return Err(INVALID.into());
    }
    let pin = if r.get("benchmarkProfile").is_some() {
        if r["evaluationMode"] != "benchmark" {
            return Err("lean_eval_historical_benchmark_mode_required".into());
        }
        history::COMMIT
    } else {
        current
    };
    if r["benchmarkCommit"] != pin {
        return Err(INVALID.into());
    }
    let mut names = HashSet::new();
    if !optional(r, "publicObligations", |v| {
        v.as_array().is_some_and(|items| {
            items.iter().all(|item| {
                nonblank(&item["name"])
                    && item["declarationHash"]
                        .as_str()
                        .is_some_and(catalog::digest)
                    && names.insert(item["name"].as_str().unwrap().to_owned())
            })
        })
    }) {
        return Err("LeanEval public obligations are invalid".into());
    }
    Ok(())
}
fn ownership(r: &Value) -> Result<()> {
    let owned = r["solverOwnedFiles"].as_array().unwrap();
    let mut all = HashSet::new();
    for v in owned.iter().chain(r["trustedFiles"].as_array().unwrap()) {
        if !v.as_str().is_some_and(|s| {
            catalog::relative_path(s)
                && !matches!(
                    s.rsplit('/').next(),
                    Some("Solution.lean" | "WorkspaceTest.lean" | "README.md")
                )
                && all.insert(s)
        }) {
            return Err("LeanEval bootstrap receipt contains an unsafe file ownership path".into());
        }
    }
    if !owned.iter().any(|v| v == "Submission.lean") {
        return Err("LeanEval bootstrap receipt has no solver-owned Submission.lean".into());
    }
    let certificates = r["certificateSlots"].as_f64().unwrap_or(0.) as usize;
    if certificates > 0
        && (!owned
            .iter()
            .any(|v| v == "Submission/Certificates/Kernel.lean")
            || (1..=certificates).any(|i| {
                !owned.contains(&json!(format!("Submission/Certificates/Part{i:02}.lean")))
            }))
    {
        return Err("LeanEval bootstrap receipt does not own its certificate slots".into());
    }
    if (1..=r["theoryModules"].as_f64().unwrap_or(0.) as usize)
        .any(|i| !owned.contains(&json!(format!("Submission/Theory/T{i:02}.lean"))))
    {
        return Err("LeanEval bootstrap receipt does not own its theory modules".into());
    }
    if let Some(files) = r["libraryPack"]["files"].as_object()
        && (files.is_empty()
            || files
                .keys()
                .any(|s| !catalog::module_file(s) || !owned.contains(&json!(s))))
    {
        return Err("LeanEval bootstrap receipt does not own its library modules".into());
    }
    Ok(())
}
pub fn read(file: &Path, current: &str, env: &Env) -> Result<Value> {
    let file = io::absolute(file)?;
    let raw = io::text(&file, usize::MAX - 1)?;
    let mut r: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    validate(&r, current)?;
    r["contract"] = contract::verify(&r["contract"], &r["problemId"])?;
    let path = |k: &str| PathBuf::from(r[k].as_str().unwrap());
    let workspace = io::absolute(&path("workspaceRoot"))?;
    let project = io::absolute(&path("projectRoot"))?;
    if !path("workspaceRoot").is_absolute()
        || !path("projectRoot").is_absolute()
        || io::absolute(&path("activeProblemPath"))? != file
        || !file.starts_with(&workspace)
        || file.file_name().and_then(|s| s.to_str()) != Some("active-problem.json")
        || project == workspace
        || !project.starts_with(&workspace)
    {
        return Err("LeanEval bootstrap receipt paths are invalid or inconsistent".into());
    }
    for p in [&workspace, &project, &file] {
        io::canonical(p)?;
    }
    ownership(&r)?;
    for k in ["verifierProjectRoot", "sourceProjectRoot"] {
        if let Some(s) = r[k].as_str() {
            let path = Path::new(s);
            let suffix = if r["verifierProjectRoot"] == s {
                "git"
            } else {
                "source"
            };
            if !path.is_absolute()
                || io::absolute(path)? != Path::new(&format!("{}.{suffix}", workspace.display()))
            {
                return Err(
                    "LeanEval bootstrap receipt contains an unsafe detached worktree path".into(),
                );
            }
            io::canonical(&io::absolute(path)?)?;
        }
    }
    installed::check(&r, &workspace, &project, env)?;
    r["workspaceRoot"] = json!(workspace);
    r["projectRoot"] = json!(project);
    r["activeProblemPath"] = json!(file);
    Ok(r)
}
pub fn problem(workspace: &Path, receipt_file: &Path, env: &Env) -> Result<Value> {
    let receipt = read(receipt_file, CURRENT, env)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let workspace = fs::canonicalize(workspace).map_err(|e| e.to_string())?;
    rt.block_on(theoremos_solver::problem::from_authenticated_receipt(
        &workspace, &receipt, env,
    ))
}
