//! Read a saved build under the policy and base pack that authorized its request.
use super::{Result, pack::Host, s};
use crate::{
    author::pack,
    catalog::{self, hash},
    host_release::{self, Target},
    io,
    knowledge::{archive::arr, schema::parse_root},
};
use serde_json::{Value, json};
use std::path::Path;
use theoremos_lean::configuration::canonical_library_json;

pub(super) fn saved(path: &Path, root: &str, limit: usize) -> Result<Value> {
    let raw = io::text(path, limit)?;
    let data = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    parse_root(root, &data).ok_or_else(|| format!("auto_library_schema_invalid: {root}"))
}

pub(super) struct Request {
    pub value: Value,
    pub base: Option<pack::Pack>,
    pub config: Option<std::path::PathBuf>,
}
pub(super) fn validate_request(dir: &Path) -> Result<Request> {
    let request = saved(&dir.join("request.json"), "autoRequest", 8 << 20)?;
    let env = s(&request["environment"]);
    let (_, version, digest) = catalog::ENVS
        .iter()
        .find(|(id, _, _)| *id == env)
        .ok_or("lean_task_environment_unavailable")?;
    if request["environmentDigest"] != *digest {
        return Err("auto_library_environment_changed".into());
    }
    let mut effective_digest = None;
    let config = std::env::var_os("THEOREMOS_LIBRARY_HOST_CONFIG").map(std::path::PathBuf::from);
    if let Some(config) = config.as_deref() {
        if !config.is_absolute() {
            return Err("library_host_config_path_invalid".into());
        }
        let host = Host {
            config,
            workspace: dir,
            challenge_id: s(&request["challengeId"]),
            version,
            environment: env,
        };
        let manifest = host.lake_manifest();
        let target = Target {
            toolchain: &format!("leanprover/lean4:v{version}"),
            lake_manifest: manifest.as_bytes(),
            runtime_digest: digest,
        };
        let effective =
            host_release::resolve_host(host.config, dir, host.challenge_id, None, target)?;
        if effective["binding"] != request["libraryBinding"]
            || !host_release::registry::evidence(
                host.config,
                dir,
                "builds",
                dir.to_str().ok_or("math_path_invalid")?,
                &canonical_library_json(&request),
                false,
            )?
        {
            return Err("auto_library_host_binding_changed".into());
        }
        effective_digest = effective["binding"]["effectivePackDigest"]
            .as_str()
            .map(str::to_owned);
    } else if request.get("libraryBinding").is_some() {
        return Err("auto_library_host_binding_changed".into());
    }
    let base = if request["basePackDigest"].is_null() {
        None
    } else {
        let text = io::text(&dir.join("base-pack.json"), 64 << 20)?;
        let pack: pack::Pack =
            serde_json::from_str(&text).map_err(|e| format!("math_library_pack_invalid: {e}"))?;
        pack::validate(&pack)?;
        Some(pack)
    };
    let digest = base.as_ref().map(pack::Pack::digest);
    if request["basePackDigest"] != json!(digest)
        || effective_digest.is_some_and(|p| p != digest.unwrap_or_else(|| hash("null")))
    {
        return Err("auto_library_base_pack_changed".into());
    }
    Ok(Request {
        value: request,
        base,
        config,
    })
}

fn reported(usage: &Value) -> Option<f64> {
    let count = |n: f64| n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.).contains(&n);
    let get = |k: &str| usage[k].as_f64().filter(|n| count(*n));
    get("totalTokens").or_else(|| {
        let total = get("inputTokens")? + get("outputTokens")?;
        count(total).then_some(total)
    })
}
fn fields(from: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&key| Some((key.to_owned(), from.get(key)?.clone())))
            .collect(),
    )
}
pub(super) fn report(dir: &Path) -> Result<Value> {
    let file = dir.join("state.json");
    let state = file
        .exists()
        .then(|| saved(&file, "autoState", 64 << 20))
        .transpose()?;
    validate_request(dir)?;
    let Some(state) = state else {
        return Ok(json!({"status":"prepared","directory":dir}));
    };
    Ok(summarize(dir, &state))
}

pub(super) fn summarize(dir: &Path, state: &Value) -> Value {
    let mut model_turns = 0.;
    let mut planner_tokens = Some(0.);
    for session in arr(&state["sessions"]) {
        let turns = session["turns"].as_f64().unwrap();
        model_turns += turns;
        let accounting = &session["usageAccounting"];
        if turns != 0. || accounting["startedTurns"].as_f64() != Some(0.) {
            planner_tokens = planner_tokens.and_then(|total| {
                if accounting["incomplete"] == true {
                    None
                } else {
                    Some(total + reported(&session["usage"])?)
                }
            });
        }
    }
    let mut published = Vec::new();
    let mut modules = Vec::new();
    let mut prover_tokens = Some(0.);
    for module in arr(&state["modules"]) {
        let mut item = fields(module, &["index", "status", "published"]);
        if let Some(name) = module["published"].as_str().filter(|n| !n.is_empty()) {
            published.push(name);
        }
        let mut rounds = Vec::new();
        for round in arr(&module["rounds"]) {
            if let Some(proof) = round.get("proof") {
                model_turns += proof["turns"].as_f64().unwrap_or_default();
                prover_tokens =
                    prover_tokens.and_then(|total| Some(total + proof["tokens"].as_f64()?));
            }
            rounds.push(fields(
                round,
                &[
                    "round",
                    "phase",
                    "name",
                    "outcome",
                    "proof",
                    "applicationCheck",
                ],
            ));
        }
        item["rounds"] = json!(rounds);
        modules.push(item);
    }
    let mut summary = json!({"status":state["status"],"directory":dir,"published":published,"modules":modules,
        "plannerTokens":planner_tokens,"proverTokens":prover_tokens,"modelTurns":model_turns,"elapsedMs":state["elapsedMs"]});
    if let Some(message) = state["error"].as_str().filter(|m| !m.is_empty()) {
        summary["error"] = message.into();
    }
    summary
}
