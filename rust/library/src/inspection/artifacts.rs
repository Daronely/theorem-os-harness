//! Read the frozen provenance exactly as it was saved alongside the run state.
use crate::{continuation, io, knowledge};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

const DECLARATION_LIMIT: usize = 32 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;
fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn pick(object: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&key| object.get(key).map(|v| (key.to_owned(), v.clone())))
            .collect(),
    )
}
fn hex(v: &Value, min: usize, max: usize) -> bool {
    v.as_str().is_some_and(|s| {
        (min..=max).contains(&s.len())
            && s.bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
fn optional_strings(o: &Value, keys: &[&str]) -> bool {
    keys.iter()
        .all(|key| o.get(key).is_none_or(Value::is_string))
}
fn strings(o: &Value, keys: &[&str]) -> bool {
    keys.iter().all(|key| o[key].is_string())
}
fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.is_empty())
}
fn timestamp(v: &Value) -> bool {
    v.as_f64().is_some_and(|n| n >= 0. && n.fract() == 0.)
}

pub fn declarations(state_file: &Path, state: &Value) -> Value {
    let dir = state_file.parent().unwrap_or(Path::new("."));
    let file = dir.join("declarations.json");
    let mut description = json!({"evidence":"recorded-not-replayed","acceptance":"not-assessed","requiresFreshCheck":true,"status":"absent"});
    if !file.exists() {
        return description;
    }
    description["file"] = json!(file);
    let read = || -> Result<(Value, String)> {
        let before = hash(io::text(&file, DECLARATION_LIMIT)?);
        let entries = knowledge::selected_records(dir, state)?;
        if hash(io::text(&file, DECLARATION_LIMIT)?) != before {
            return Err("math_inspect_declarations_changed".into());
        }
        let records = entries
            .iter()
            .map(|a| {
                let d = &a["declaration"];
                let v = &a["proof"]["verification"];
                let mut observation = pick(d, &["file", "name", "type"]);
                observation["id"] = a["id"].clone();
                observation["premises"] = d.get("premises").cloned().unwrap_or_else(|| json!([]));
                observation["sourceCommit"] = a["proof"]["commit"].clone();
                observation["checkedCommit"] = v["targetCommit"].clone();
                observation["environmentDigest"] = a["environmentDigest"].clone();
                let receipts = v["results"].as_array().unwrap();
                observation["receiptIds"] =
                    receipts.iter().map(|r| r["receiptId"].clone()).collect();
                if let Some(ty) = receipts
                    .first()
                    .and_then(|r| r.get("elaboratedDeclarationType"))
                {
                    observation["elaboratedType"] = ty.clone();
                }
                observation
            })
            .collect::<Vec<_>>();
        Ok((json!(records), before))
    };
    match read() {
        Ok((records, digest)) => {
            description["status"] = "recorded".into();
            description["digest"] = digest.into();
            description["declarations"] = records;
        }
        Err(reason) => {
            description["status"] = "unknown".into();
            description["reason"] = reason.into();
        }
    }
    description
}

pub fn continuation(state_file: &Path, state: &Value) -> Value {
    let Some(digest) = state["continuationDigest"]
        .as_str()
        .filter(|d| !d.is_empty())
    else {
        return json!({"status":"absent"});
    };
    let dir = state_file.parent().unwrap_or(Path::new("."));
    let file = dir.join("continuation.json");
    let result = (|| -> Result<Value> {
        let snapshot = continuation::load(file.to_str().ok_or("math_path_invalid")?, digest)?;
        if snapshot.task_digest != state["taskDigest"]
            || snapshot.problem_receipt_digest != state["problem"]["receiptDigest"]
        {
            return Err("math_continuation_identity_changed".into());
        }
        let attachment = snapshot
            .attachments
            .iter()
            .find(|i| i.id == "seed-history")
            .ok_or("math_inspect_seed_history_unavailable")?;
        let history: Value = serde_json::from_str(attachment.text.trim_start_matches('\u{feff}'))
            .map_err(|_| "math_inspect_seed_history_invalid")?;
        let source = &history["source"];
        let mut receipt = if nonempty(&source["runId"])
            && nonempty(&source["stateFile"])
            && hex(&source["stateDigest"], 64, 64)
            && nonempty(&source["buildDigest"])
            && hex(&source["canonicalCommit"], 40, 64)
            && optional_strings(source, &["methodDigest", "planVersion"])
            && nonempty(&history["capture"])
            && timestamp(&history["capturedAt"])
        {
            let mut v = pick(&history, &["capturedAt", "capture"]);
            v["source"] = pick(
                source,
                &[
                    "runId",
                    "stateFile",
                    "stateDigest",
                    "buildDigest",
                    "methodDigest",
                    "canonicalCommit",
                    "planVersion",
                ],
            );
            v
        } else {
            if state["researchMode"] != "skill" {
                return Err("math_inspect_seed_history_source_invalid".into());
            }
            single(dir, state_file, state, &history, attachment)?
        };
        receipt["status"] = "recorded".into();
        receipt["file"] = json!(file);
        receipt["snapshotDigest"] = digest.into();
        receipt["evidence"] = "recorded-not-replayed".into();
        receipt["attachment"] =
            json!({"id":"seed-history","sha256":attachment.sha256,"bytes":attachment.bytes});
        Ok(receipt)
    })();
    result.unwrap_or_else(
        |reason| json!({"status":"unknown","file":file,"snapshotDigest":digest,"reason":reason}),
    )
}

fn single(
    dir: &Path,
    state_file: &Path,
    state: &Value,
    archive: &Value,
    attachment: &continuation::Attachment,
) -> Result<Value> {
    let file = dir.join("continuation-single-source.json");
    io::canonical(&file)?;
    if fs::symlink_metadata(&file)
        .map_err(|e| e.to_string())?
        .mode()
        & 0o777
        != 0o400
    {
        return Err("math_inspect_single_source_not_frozen".into());
    }
    let bytes = io::text(&file, 1_000_000)?;
    let record: Value =
        serde_json::from_str(&bytes).map_err(|_| "math_inspect_single_source_invalid")?;
    let source = &record["source"];
    let archived_digest = match archive["schema"].as_str() {
        Some("deepscientist.math.solver.v1") => attachment.sha256.as_str(),
        Some("theorem-os.single-continuation-history.v1")
            if hex(&archive["stateDigest"], 64, 64) =>
        {
            archive["stateDigest"].as_str().unwrap()
        }
        _ => return Err("math_inspect_single_source_invalid".into()),
    };
    if record["schema"] != "theorem-os.single-continuation-source.v1"
        || !strings(
            &record,
            &["taskDigest", "problemReceiptDigest", "sourcePolicyDigest"],
        )
        || !strings(&record["destination"], &["runId", "stateFile"])
        || !strings(source, &["runId", "stateFile", "environmentDigest"])
        || !hex(&source["stateDigest"], 64, 64)
        || !hex(&source["canonicalCommit"], 40, 64)
        || !timestamp(&source["capturedAt"])
        || !nonempty(&archive["runId"])
        || !strings(archive, &["taskDigest", "buildDigest", "environmentDigest"])
        || !optional_strings(archive, &["methodDigest"])
        || archive.get("cooperation").is_some_and(|c| {
            !c.is_object() || !optional_strings(c, &["canonicalCommit", "planVersion"])
        })
    {
        return Err("math_inspect_single_source_invalid".into());
    }
    let problem = &state["problem"];
    if record["taskDigest"] != state["taskDigest"]
        || record["problemReceiptDigest"] != problem["receiptDigest"]
        || record["sourcePolicyDigest"] != crate::continuation::seed::source_policy(problem)
        || record["destination"]["runId"] != state["runId"]
        || record["destination"]["stateFile"] != json!(state_file)
        || source["runId"] == state["runId"]
        || source["runId"] != archive["runId"]
        || source["stateDigest"] != archived_digest
        || archive["taskDigest"] != state["taskDigest"]
        || source["environmentDigest"] != archive["environmentDigest"]
        || attachment.run_id.as_deref() != source["runId"].as_str()
        || attachment.source.as_deref() != source["stateFile"].as_str()
        || nonempty(&archive["cooperation"]["canonicalCommit"])
            && archive["cooperation"]["canonicalCommit"] != source["canonicalCommit"]
    {
        return Err("math_inspect_single_source_identity_mismatch".into());
    }
    if io::text(&file, 1_000_000)? != bytes {
        return Err("math_inspect_single_source_changed".into());
    }
    let mut record = pick(
        source,
        &["runId", "stateFile", "stateDigest", "canonicalCommit"],
    );
    record.as_object_mut().unwrap().extend(
        pick(archive, &["buildDigest", "methodDigest"])
            .as_object()
            .unwrap()
            .clone(),
    );
    if let Some(version) = archive["cooperation"].get("planVersion") {
        record["planVersion"] = version.clone();
    }
    Ok(
        json!({"source":record,"capturedAt":source["capturedAt"],"capture":"single-researcher-frozen-source-and-advisory-history"}),
    )
}
