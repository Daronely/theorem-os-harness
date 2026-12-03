//! Project historical checkpoints and nested attachment frames into advisory records.
use super::{digest_string, seed::pick};
use serde_json::Value;
use sha2::{Digest, Sha256};
use theoremos_lean::configuration::canonical_json;
const HISTORY: &str = "theorem-os.single-continuation-history.v1";
const FRAME: &str = "theorem-os.continuation-text-record.v1";
const INVALID: &str = "math_continuation_archive_record_invalid";
pub(super) fn sha(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn count(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| n >= 0. && n.fract() == 0.)
}
fn activity(state: &Value) -> Result<Value, String> {
    if !count(&state["turns"]) {
        return Err(INVALID.into());
    }
    let mut row = pick(state, &["turns"]);
    for (name, keys, required) in [
        (
            "usage",
            &[
                "inputTokens",
                "outputTokens",
                "totalTokens",
                "cachedInputTokens",
                "reasoningOutputTokens",
            ][..],
            false,
        ),
        (
            "usageBeforeThread",
            &[
                "inputTokens",
                "outputTokens",
                "totalTokens",
                "cachedInputTokens",
                "reasoningOutputTokens",
            ][..],
            false,
        ),
        (
            "dispatchCounts",
            &["planning", "research", "proof", "review"][..],
            false,
        ),
        (
            "usageAccounting",
            &["startedTurns", "reportedTurns", "pending", "incomplete"][..],
            true,
        ),
        (
            "requestUsageAccounting",
            &[
                "startedRequests",
                "reportedRequests",
                "pendingRequests",
                "incomplete",
            ][..],
            true,
        ),
    ] {
        if let Some(data) = state.get(name) {
            if !data.is_object()
                || keys.iter().any(|k| {
                    data.get(k).map_or(required, |v| {
                        if matches!(*k, "pending" | "incomplete") {
                            !v.is_boolean()
                        } else {
                            !count(v)
                        }
                    })
                })
            {
                return Err(INVALID.into());
            }
            row[name] = pick(data, keys)
        }
    }
    Ok(row)
}
fn workers(state: &Value) -> Result<Value, String> {
    let values = state["workers"].as_array().ok_or(INVALID)?;
    values
        .iter()
        .map(|w| {
            if !w["id"].is_string() || !w["role"].is_string() {
                return Err(INVALID.into());
            }
            let mut item = activity(w)?;
            item["id"] = w["id"].clone();
            item["role"] = w["role"].clone();
            Ok(item)
        })
        .collect()
}
pub fn sanitized(state: &Value, hash: &str) -> Result<String, String> {
    if !digest_string(hash)
        || ![
            "runId",
            "taskDigest",
            "buildDigest",
            "environmentDigest",
            "phase",
        ]
        .iter()
        .all(|k| state[k].is_string())
        || state.get("methodDigest").is_some_and(|v| !v.is_string())
    {
        return Err(INVALID.into());
    }
    let mut out = activity(state)?;
    for (k, v) in pick(
        state,
        &[
            "runId",
            "taskDigest",
            "buildDigest",
            "environmentDigest",
            "phase",
            "methodDigest",
        ],
    )
    .as_object()
    .unwrap()
    {
        out[k] = v.clone()
    }
    if state.get("workers").is_some() {
        out["workers"] = workers(state)?
    }
    if let Some(c) = state.get("cooperation") {
        if !c.is_object()
            || ["planVersion", "canonicalCommit"]
                .iter()
                .any(|k| c.get(k).is_some_and(|s| !s.is_string()))
        {
            return Err(INVALID.into());
        }
        out["cooperation"] = pick(c, &["planVersion", "canonicalCommit"])
    }
    out["schema"] = HISTORY.into();
    out["stateDigest"] = hash.into();
    Ok(canonical_json(&out))
}
fn frame(text: &str, depth: usize) -> Result<String, String> {
    if depth >= 64 {
        return Err("math_continuation_archive_nesting_invalid".into());
    }
    let mut rest = text;
    let mut result = String::new();
    while !rest.is_empty() {
        let (header, payload) = rest.split_once('\n').ok_or(INVALID)?;
        let h: Value = serde_json::from_str(header).map_err(|_| INVALID)?;
        let p = &h["provenance"];
        if h["schema"] != FRAME
            || !h["id"].is_string()
            || !h["kind"].is_string()
            || !matches!(
                p["evidence"].as_str(),
                Some("unverified" | "recorded-not-replayed")
            )
            || ["source", "runId", "commit"]
                .iter()
                .any(|k| p.get(k).is_some_and(|v| !v.is_string()))
            || !h["textSha256"].as_str().is_some_and(digest_string)
        {
            return Err(INVALID.into());
        }
        let len = h["textBytes"].as_u64().ok_or(INVALID)? as usize;
        let units = h["textLength"].as_u64().ok_or(INVALID)? as usize;
        let changed = "math_continuation_archive_record_changed";
        let body = payload.get(..len).ok_or(changed)?;
        rest = payload[len..].strip_prefix('\n').ok_or(changed)?;
        if body.encode_utf16().count() != units || sha(body) != h["textSha256"] {
            return Err(changed.into());
        }
        let clean = inherited(h["kind"].as_str().unwrap(), body, depth + 1)?;
        let mut header = pick(&h, &["schema", "id", "kind"]);
        header["provenance"] = pick(p, &["source", "runId", "commit", "evidence"]);
        header["textBytes"] = clean.len().into();
        header["textLength"] = clean.encode_utf16().count().into();
        header["textSha256"] = sha(&clean).into();
        result.push_str(&canonical_json(&header));
        result.push('\n');
        result.push_str(&clean);
        result.push('\n');
    }
    Ok(result)
}
pub fn inherited(kind: &str, text: &str, depth: usize) -> Result<String, String> {
    if kind != "diagnostics" {
        return Ok(text.to_owned());
    }
    let first = text.split('\n').next().unwrap_or("");
    if serde_json::from_str::<Value>(first).is_ok_and(|v| v["schema"] == FRAME) {
        return frame(text, depth);
    }
    let Ok(mut data) = serde_json::from_str::<Value>(text) else {
        return Ok(text.to_owned());
    };
    if data["schema"] == "deepscientist.math.solver.v1" {
        return sanitized(&data, &sha(text));
    }
    if data["schema"] == HISTORY {
        return sanitized(&data, data["stateDigest"].as_str().ok_or(INVALID)?);
    }
    if data["capture"] == "canonical-commit-and-individually-stable-advisory-worker-files"
        && super::seed::truth(&data["history"]["activity"])
    {
        let old = &data["history"]["activity"];
        let mut cleaned = activity(old)?;
        cleaned["workers"] = workers(old)?;
        data["history"]["activity"] = cleaned;
        return Ok(canonical_json(&data));
    }
    Ok(text.to_owned())
}
