//! Bind a continuation capture to the fixed source and the fresh destination.
use crate::io;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path};
use theoremos_lean::configuration::canonical_json;

pub(super) fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| v.get(*k).map(|value| (k.to_string(), value.clone())))
            .collect(),
    )
}
pub(super) fn digest(v: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical_json(v)))
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn truth(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
        _ => true,
    }
}
pub fn source_policy(problem: &Value) -> String {
    digest(&pick(
        problem,
        &[
            "workspace",
            "projectRelative",
            "baseCommit",
            "receiptDigest",
            "contract",
            "targets",
            "ownedFiles",
            "trustedFiles",
            "declarations",
            "sourceStructure",
            "sourceImports",
            "frozenFiles",
        ],
    ))
}
pub fn configuration(state: &Value) -> String {
    digest(&pick(
        state,
        &[
            "runId",
            "taskDigest",
            "buildDigest",
            "environmentDigest",
            "methodDigest",
            "model",
            "effort",
            "providerProfileDigest",
            "researchMode",
            "researchSkill",
            "commonResearchSkill",
            "researchDelegation",
            "workerCount",
            "coordination",
        ],
    ))
}
pub fn ownership_extension(source: &Value, destination: &Value) -> Option<Vec<Value>> {
    let frozen = |p: &Value, file: &str| {
        canonical_json(&json!([
            p["declarations"][file],
            p["sourceStructure"][file],
            p["sourceImports"][file],
            p["frozenFiles"][file]
        ]))
    };
    let identity =
        |p: &Value| canonical_json(&json!([p["contract"], p["targets"], p["trustedFiles"]]));
    if source.get("kind") != destination.get("kind")
        || source.get("projectRelative") != destination.get("projectRelative")
        || identity(source) != identity(destination)
    {
        return None;
    }
    let original = rows(&source["ownedFiles"]);
    let owned = rows(&destination["ownedFiles"]);
    if original.iter().any(|v| {
        !owned.contains(v)
            || v.as_str()
                .is_none_or(|f| frozen(source, f) != frozen(destination, f))
    }) {
        return None;
    }
    let added: Vec<_> = owned
        .iter()
        .filter(|v| !original.contains(v))
        .cloned()
        .collect();
    (!added.is_empty()).then_some(added)
}
pub fn source_identity(
    archived: &Value,
    state: &Value,
    source_file: &Path,
) -> Result<Option<Vec<Value>>, String> {
    let old = &archived["problem"];
    let new = &state["problem"];
    let same =
        old["receiptDigest"] == new["receiptDigest"] && source_policy(old) == source_policy(new);
    let added = (!same).then(|| ownership_extension(old, new)).flatten();
    if archived.get("runId") == state.get("runId")
        || archived.get("taskDigest") != state.get("taskDigest")
        || !same && added.is_none()
    {
        return Err("math_continuation_seed_identity_changed".into());
    }
    let worktree = source_file
        .parent()
        .ok_or("math_path_invalid")?
        .join("worktree");
    if archived["worktree"].as_str() != worktree.to_str() {
        return Err("math_continuation_seed_repository_changed".into());
    }
    io::canonical(&worktree)?;
    Ok(added)
}
pub fn prepared(state: &Value, file: &Path, seeded: bool) -> Result<(), String> {
    let directory = file.parent().ok_or("math_path_invalid")?;
    if state["phase"] != "prepared"
        || state["turns"].as_f64() != Some(0.)
        || ["solveStartedAt", "solveFinishedAt"]
            .iter()
            .any(|k| state.get(k).is_some())
        || [
            "threadId",
            "cooperation",
            "check",
            "candidate",
            "winningWorker",
            "writerStopUnconfirmed",
            "lastActivity",
            "lastFailure",
            "lastContextManifest",
            "usage",
            "usageBeforeThread",
            "usageAccounting",
            "requestUsageAccounting",
        ]
        .iter()
        .any(|k| truth(&state[k]))
        || ["previousThreadIds", "workers", "failures"]
            .iter()
            .any(|k| !rows(&state[k]).is_empty())
        || state["workerCount"].as_f64().unwrap_or(1.) != 1.
        || state["coordination"] != "independent"
        || ((state["researchMode"] != "skill" || native_owner(state))
            && (!native_owner(state)
                || !state["writerProcess"].is_null()
                || (!state["agentTeam"].is_null()
                    && (state["agentTeam"]["transport"] != "native-agent-control"
                        || state["agentTeam"].get("nativeControl").is_some()
                        || ["workers", "events", "deliveries", "adoptions", "operations"]
                            .iter()
                            .any(|key| !rows(&state["agentTeam"][key]).is_empty())))))
        || state["dispatchCounts"]
            .as_object()
            .is_some_and(|o| o.values().any(|v| v.as_f64() != Some(0.)))
        || state["worktree"].as_str() != directory.join("worktree").to_str()
        || !seeded && truth(&state["continuationDigest"])
    {
        return Err("math_continuation_seed_requires_fresh_prepared_run".into());
    }
    io::canonical(directory)?;
    io::canonical(&directory.join("worktree"))?;
    let meta = fs::metadata(directory).map_err(|e| e.to_string())?;
    // getuid does not access process memory.
    if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::getuid() } {
        return Err("math_state_directory_not_private".into());
    }
    Ok(())
}

pub fn native_owner(state: &Value) -> bool {
    let plan = &state["agentSessionPlan"];
    state["workerCount"] == 1
        && state["coordination"] == "independent"
        && matches!(
            state["problem"]["kind"].as_str(),
            Some("example" | "lean-task")
        )
        && plan["schema"] == "theorem-os.agent-session-plan.v1"
        && plan["harness"] == "codex"
        && plan["roleIsolation"] == "run-workspace"
        && plan["structuredOutput"] == "validated-output-file"
        && plan["continuation"] == "native-session"
        && ((state.get("researchMode").is_none()
            && state.get("researchSkill").is_none()
            && plan["skillLoading"] == "none")
            || (theoremos_solver::direct_context::native_solo_skill(state)
                && state["researchSkill"]["digest"] == crate::team_profiles::skill_digest()))
}
pub fn capture_identity(
    source: &Value,
    state: &Value,
    file: &Path,
    source_file: &Path,
) -> Result<(), String> {
    let fields = source["canonicalSources"]
        .as_object()
        .ok_or("math_continuation_seed_identity_changed")?;
    let mut owned = rows(&state["problem"]["ownedFiles"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    owned.sort_unstable();
    let mut captured = fields.keys().map(String::as_str).collect::<Vec<_>>();
    captured.sort_unstable();
    let valid = source.get("taskDigest") == state.get("taskDigest")
        && source.get("problemReceiptDigest") == state["problem"].get("receiptDigest")
        && source["sourcePolicyDigest"] == source_policy(&state["problem"])
        && source["source"]["stateFile"].as_str() == source_file.to_str()
        && source["destination"].get("runId") == state.get("runId")
        && source["destination"]["stateFile"].as_str() == file.to_str()
        && source["destination"]["configurationDigest"] == configuration(state)
        && owned == captured;
    if valid {
        Ok(())
    } else {
        Err("math_continuation_seed_identity_changed".into())
    }
}
