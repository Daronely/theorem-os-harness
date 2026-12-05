//! An admitted run is visible before it enters the worker queue. Its request digest excludes
//! the transient provider key, while cancellation never overwrites an accepted Lean result.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};
use theoremos_lean::configuration::canonical_json;

pub fn initial_run(mut visible: Value, now: String) -> io::Result<Value> {
    let obj = visible
        .as_object_mut()
        .ok_or_else(|| io::Error::other("Invalid run input"))?;
    obj.shift_remove("apiKey");
    let title = visible["formalization"]["original"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .or_else(|| visible["task"].as_str())
        .unwrap_or("");
    let title = title.split('\n').next().unwrap_or("");
    let title = if title.is_empty() {
        "Lean 研究".into()
    } else {
        String::from_utf16_lossy(&title.encode_utf16().take(60).collect::<Vec<_>>())
    };
    let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?;
    visible["id"] = id.trim().into();
    visible["title"] = title.into();
    visible["status"] = "queued".into();
    visible["phase"] = "queued".into();
    visible["createdAt"] = now.clone().into();
    visible["updatedAt"] = now.clone().into();
    visible["timings"] = json!({});
    visible["modules"] = json!({});
    visible["events"] = json!([{"sequence":1,"at":now,"type":"queued","message":"任务已进入队列"}]);
    Ok(visible)
}
pub fn cancel_run(mut run: Value, now: String, event_limit: u32) -> io::Result<Option<Value>> {
    if matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    ) || run["result"]["status"] == "evaluated_passed"
    {
        return Ok(None);
    }
    let events = run["events"]
        .as_array_mut()
        .ok_or_else(|| io::Error::other("Invalid run events"))?;
    let seq = events
        .last()
        .and_then(|event| event["sequence"].as_u64())
        .unwrap_or(0)
        + 1;
    events.push(json!({"sequence":seq,"at":now,"type":"cancelled","message":"运行已取消"}));
    if events.len() > event_limit as usize {
        events.remove(0);
    }
    run["status"] = "cancelled".into();
    run["phase"] = "cancelled".into();
    run["updatedAt"] = now.clone().into();
    run["finishedAt"] = now.into();
    run.as_object_mut().unwrap().shift_remove("queue");
    if let Some(modules) = run["modules"].as_object_mut() {
        for module in modules.values_mut() {
            module["activeWorkers"] = json!([]);
        }
    }
    Ok(Some(run))
}

fn canonical_file(path: &Path, value: &Value, immutable: bool) -> io::Result<()> {
    use std::{
        fs::{self, File},
        io::{self, Write},
    };
    let name = path.parent().unwrap();
    crate::record_file::ensure_directory(name)?;
    let bytes = canonical_json(value) + "\n";
    let check = |previous: Vec<u8>| {
        if previous == bytes.as_bytes() {
            Ok(())
        } else {
            Err(io::Error::other("web_storage_immutable_record_changed"))
        }
    };
    if immutable {
        match fs::read(path) {
            Ok(old) => return check(old),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    let mut tmp = tempfile::NamedTempFile::new_in(name)?;
    tmp.write_all(bytes.as_bytes())?;
    tmp.as_file().sync_all()?;
    if immutable {
        match tmp.persist_noclobber(path) {
            Ok(_) => {}
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                return check(fs::read(path)?);
            }
            Err(e) => return Err(e.error),
        }
    } else {
        tmp.persist(path).map_err(|e| e.error)?;
    }
    File::open(name)?.sync_all()
}

fn visible(value: &mut Value) {
    if let Some(obj) = value.as_object_mut() {
        obj.retain(|k, _| {
            !matches!(
                k.as_str(),
                "apiKey" | "api_key" | "access_token" | "refresh_token" | "authorization"
            )
        });
        obj.values_mut().for_each(visible);
    } else if let Some(items) = value.as_array_mut() {
        items.iter_mut().for_each(visible);
    }
}

fn save_observation(dir: &Path, id: &str, mut frame: Value) -> io::Result<u64> {
    use crate::{community::ReadError, record_file::read_record, run_observations};

    let seq = frame["sequence"]
        .as_u64()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
        .ok_or_else(|| io::Error::other("web_storage_invalid_observation_sequence"))?;
    if frame["webRunId"] != id {
        return Err(io::Error::other("web_storage_invalid_observation_run"));
    }
    visible(&mut frame);
    let invalid = |error| io::Error::other(format!("{error:?}"));
    let path = dir.join("observations").join(format!("{seq}.json"));
    if let Some(stored) = read_record(&path).map_err(invalid)? {
        // Legacy observations are immutable too. Compare their hydrated projection before reuse.
        let mut previous = run_observations::hydrate(dir, vec![stored]).map_err(invalid)?;
        run_observations::project(&mut frame).map_err(invalid)?;
        return if canonical_json(&previous.remove(0)) == canonical_json(&frame) {
            Ok(seq)
        } else {
            Err(io::Error::other("web_storage_immutable_record_changed"))
        };
    }
    run_observations::map_sources(&mut frame, |source| {
        let text = source
            .as_str()
            .ok_or_else(|| ReadError::Invalid("invalid observation source".into()))?;
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        let path = dir.join("source-blobs").join(format!("{hash}.json"));
        if !path.exists() {
            canonical_file(&path, source, true)?;
        }
        *source = json!({"sha256":hash});
        Ok(())
    })
    .map_err(invalid)?;
    canonical_file(&path, &frame, true)?;
    Ok(seq)
}

pub(super) fn run_id(id: &Value) -> io::Result<&str> {
    id.as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 128
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .ok_or_else(|| io::Error::other("Invalid run id"))
}

pub(super) fn owner_home(root: &Path, owner: &str) -> std::path::PathBuf {
    root.join("owners")
        .join(format!("{:x}", Sha256::digest(owner.as_bytes())))
}

pub fn persist_run_action(root: &Path, owner: &str, id: &str, mut action: Value) -> io::Result<()> {
    let id_value = Value::String(id.to_owned());
    let id = run_id(&id_value)?;
    let sequence = action["sequence"]
        .as_u64()
        .filter(|n| (1..=9_007_199_254_740_991).contains(n))
        .ok_or_else(|| io::Error::other("web_storage_invalid_action_sequence"))?;
    visible(&mut action);
    let path = owner_home(root, owner)
        .join("runs")
        .join(id)
        .join("actions")
        .join(format!("{sequence}.json"));
    canonical_file(&path, &action, true)
}

pub enum Observation {
    Keep,
    Replace(Value),
    Clear,
}

pub fn persist_run(
    root: &Path,
    owner: &str,
    mut summary: Value,
    observation: Observation,
    creation: Option<Value>,
    native_dispatch: bool,
) -> io::Result<()> {
    visible(&mut summary);
    let id = run_id(&summary["id"])?;
    let home = owner_home(root, owner);
    let dir = home.join("runs").join(id);
    let path = dir.join("run.json");
    let previous = match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Value::Null,
        Err(e) => return Err(e),
    };
    let observation = match observation {
        Observation::Keep => previous["observationSequence"].as_u64(),
        Observation::Replace(frame) => Some(save_observation(&dir, id, frame)?),
        Observation::Clear => None,
    };
    canonical_file(&home.join("owner.json"), &json!({"owner":owner}), true)?;
    let events = summary["events"]
        .as_array()
        .ok_or_else(|| io::Error::other("Invalid run events"))?;
    for event in events {
        let seq = event["sequence"]
            .as_u64()
            .ok_or_else(|| io::Error::other("Invalid run event sequence"))?;
        let event_path = dir.join("events").join(format!("{seq}.json"));
        if native_dispatch
            && previous["run"]["events"].as_array().is_some_and(|events| {
                events
                    .binary_search_by_key(&seq, |v| v["sequence"].as_u64().unwrap_or(0))
                    .is_ok_and(|offset| &events[offset] == event)
            })
            && event_path.is_file()
        {
            continue;
        }
        canonical_file(&event_path, event, true)?;
    }
    if let Some(archives) = previous["run"]["archives"].as_array() {
        crate::run_archive::merge_summaries(&mut summary, archives);
    }
    let creation = creation.or_else(|| previous.get("creation").cloned());
    let mut record = json!({"owner":owner,"run":summary});
    if let Some(creation) = creation {
        record["creation"] = creation;
    }
    if let Some(sequence) = observation {
        record["observationSequence"] = sequence.into();
    }
    if native_dispatch || previous["nativeDispatch"] == true {
        record["nativeDispatch"] = true.into();
    }
    canonical_file(&path, &record, false)
}

#[allow(dead_code)] // Shared source, standalone service only.
pub fn persist_native_run(
    root: &Path,
    owner: &str,
    summary: Value,
    creation: Option<Value>,
) -> io::Result<()> {
    persist_run(root, owner, summary, Observation::Keep, creation, true)
}
