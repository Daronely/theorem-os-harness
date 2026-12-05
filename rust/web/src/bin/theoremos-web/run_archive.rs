//! The existing v2 export format references each distinct source once and hashes canonical JSON
//! including its generated identity. Historical archive downloads verify the same digest.
use super::{
    community::ReadError,
    record_file::{ensure_directory, page, read_record as record},
    run_observations::{items, map_sources, observations, project},
};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, io, io::Write, path::Path};
use theoremos_lean::configuration::canonical_json;

pub fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}
fn hash(value: &Value) -> String {
    digest(&(canonical_json(value) + "\n"))
}
fn compact(frame: &mut Value, blobs: &mut Value) -> Result<(), ReadError> {
    project(frame)?;
    let mut cache = |v: &mut Value| {
        let text = v
            .as_str()
            .ok_or_else(|| ReadError::Invalid("invalid archived source".into()))?;
        let sha = digest(text);
        if blobs.get(&sha).is_none() {
            blobs[&sha] = v.clone();
        }
        *v = json!({"sha256":sha});
        Ok(())
    };
    map_sources(frame, &mut cache)?;
    if let Some(team) = frame["inspection"].get_mut("nativeTeam") {
        for (kind, via) in [
            ("tasks", "rejection"),
            ("deliveries", "proof"),
            ("adoptions", "proof"),
        ] {
            let entries = team[kind]
                .as_array_mut()
                .ok_or_else(|| ReadError::Invalid("invalid archived team".into()))?;
            for proof in entries
                .iter_mut()
                .filter_map(|v| v.get_mut(via))
                .filter(|v| !v.is_null())
            {
                for (kind, field) in [("sources", "source"), ("declarations", "checkedSource")] {
                    let list = proof[kind]
                        .as_array_mut()
                        .ok_or_else(|| ReadError::Invalid("invalid archived proof".into()))?;
                    for file in list {
                        if let Some(v) = file.get_mut(field) {
                            cache(v)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}
fn unique(frames: &[Value], key: &str) -> Vec<Value> {
    let mut seen = HashSet::new();
    frames
        .iter()
        .flat_map(|frame| items(frame, key))
        .filter(|v| seen.insert(hash(v)))
        .cloned()
        .collect()
}
fn records(dir: &Path) -> Result<Vec<Value>, ReadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    let mut files = entries
        .map(|e| e.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    files.sort();
    files
        .iter()
        .map(|p| record(p)?.ok_or_else(|| ReadError::Invalid("missing run record".into())))
        .collect()
}
fn redact(v: &mut Value) {
    if let Some(array) = v.as_array_mut() {
        for item in array {
            redact(item);
        }
    } else if let Some(obj) = v.as_object_mut() {
        obj.retain(|k, _| {
            !matches!(
                k.as_str(),
                "apiKey" | "api_key" | "access_token" | "refresh_token" | "authorization"
            )
        });
        for value in obj.values_mut() {
            redact(value);
        }
    }
}
fn complete(records: &[Value], count: u64) -> bool {
    records.len() as u64 == count
        && records
            .iter()
            .enumerate()
            .all(|(i, v)| v["sequence"].as_u64() == Some(i as u64 + 1))
}
fn last(records: &[Value]) -> u64 {
    records
        .last()
        .and_then(|v| v["sequence"].as_u64())
        .unwrap_or(0)
}
pub fn bundle(
    run: &Value,
    dir: &Path,
    sample: Option<&Value>,
    catalog: Option<&str>,
) -> Result<Value, ReadError> {
    if sample.is_none() && record(&dir.join("run.json"))?.is_none() {
        return Err(ReadError::Http(404, "运行不存在或不属于当前会话。"));
    }
    let mut blobs = json!({});
    let mut observations = observations(dir, sample)?;
    for frame in &mut observations {
        compact(frame, &mut blobs)?;
    }
    let mut archived = run.clone();
    if let Some(frame) = archived.get_mut("observation").filter(|v| !v.is_null()) {
        compact(frame, &mut blobs)?;
    }
    let (events, actions, mut commands) = if let Some(sample) = sample {
        (
            items(sample, "events").to_vec(),
            items(sample, "actions").to_vec(),
            vec![],
        )
    } else {
        let mut events = records(&dir.join("events"))?;
        events.sort_by_key(|v| v["sequence"].as_u64());
        (
            events,
            page(&dir.join("actions"), 0, usize::MAX)?.0,
            records(&dir.join("commands"))?,
        )
    };
    for command in &mut commands {
        if let Some(frame) = command.get_mut("observation").filter(|v| !v.is_null()) {
            compact(frame, &mut blobs)?;
        }
    }
    let sources = unique(&observations, "sources");
    let checks = unique(&observations, "checks");
    let coverage = |ok| if ok { "complete" } else { "partial" };
    let recorded = |kind: &str| {
        if !observations.is_empty()
            && observations
                .iter()
                .all(|v| v["coverage"][kind] == "recorded")
        {
            "recorded"
        } else {
            "partial"
        }
    };
    let dropped = run["actions"]["dropped"].as_u64().unwrap_or(0);
    let mut identity = json!({
        "id":fs::read_to_string("/proc/sys/kernel/random/uuid")?.trim(),"runId":run["id"],"createdAt":Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        "evidence":"recorded-not-replayed","requiresFreshCheck":true,
        "events":events.len(),"observations":observations.len(),"actions":actions.len(),"commands":commands.len(),
        "droppedActions":dropped,"sources":sources.len(),"checks":checks.len(),
        "coverage":{"events":coverage(complete(&events,last(&events).max(last(items(run,"events"))))),
                    "observations":coverage(complete(&observations,last(&observations).max(run["observation"]["sequence"].as_u64().unwrap_or(0)))),
                    "actions":coverage(complete(&actions,run["actions"]["count"].as_u64().unwrap_or(actions.len() as u64))&&dropped==0),
                    "commands":"recorded","sources":recorded("sources"),"checks":recorded("checks")}
    });
    if let Some(catalog) = catalog.filter(|s| !s.is_empty()) {
        identity["catalogDigest"] = catalog.into();
    }
    let mut payload = json!({"schema":"theorem-os.web-archive.v2","run":archived,"observations":observations,"sources":sources,"sourceBlobs":blobs,"checks":checks,"events":events,"actions":actions,"commands":commands});
    redact(&mut payload);
    payload["identity"] = identity;
    let digest = hash(&payload);
    let mut summary = payload
        .as_object_mut()
        .unwrap()
        .shift_remove("identity")
        .unwrap();
    summary["digest"] = digest.into();
    payload["summary"] = summary;
    Ok(payload)
}

pub fn store(run: &Value, dir: &Path, catalog: Option<&str>) -> Result<Value, ReadError> {
    let bundle = bundle(run, dir, None, catalog)?;
    let summary = &bundle["summary"];
    let archives = dir.join("archives");
    ensure_directory(&archives)?;
    let mut temp = tempfile::NamedTempFile::new_in(&archives)?;
    serde_json::to_writer(&mut temp, &bundle)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    let name = format!("{}.json", summary["id"].as_str().unwrap());
    temp.persist_noclobber(archives.join(name))
        .map_err(|e| e.error)?;
    fs::File::open(archives)?.sync_all()?;
    Ok(summary.clone())
}

pub fn merge_summaries(run: &mut Value, summaries: &[Value]) -> bool {
    let mut changed = false;
    for summary in summaries {
        let Some(id) = summary["id"].as_str() else {
            continue;
        };
        if run["archives"].is_null() {
            run["archives"] = json!([]);
        }
        if let Some(current) = run["archives"].as_array_mut()
            && !current.iter().any(|item| item["id"] == id)
        {
            current.push(summary.clone());
            changed = true;
        }
    }
    changed
}

pub fn saved(dir: &Path, id: &str) -> Result<Value, ReadError> {
    let mut bundle = record(&dir.join("archives").join(format!("{id}.json")))?
        .ok_or(ReadError::Http(404, "归档不存在。"))?;
    let mut summary = bundle
        .as_object_mut()
        .and_then(|o| o.shift_remove("summary"))
        .ok_or_else(|| ReadError::Invalid("missing archive summary".into()))?;
    let expected = summary
        .as_object_mut()
        .and_then(|o| o.shift_remove("digest"));
    bundle["identity"] = summary;
    if expected != Some(hash(&bundle).into()) {
        return Err(ReadError::Invalid("web_archive_identity_changed".into()));
    }
    let mut summary = bundle
        .as_object_mut()
        .unwrap()
        .shift_remove("identity")
        .unwrap();
    summary["digest"] = expected.unwrap();
    bundle["summary"] = summary;
    Ok(bundle)
}
