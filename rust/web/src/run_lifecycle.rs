//! An admitted run is visible before it enters the worker queue. Its request digest excludes
//! the transient provider key, while cancellation never overwrites an accepted Lean result.
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use theoremos_lean::configuration::canonical_json;

#[napi]
pub fn run_creation_identity(
    mut input: Value,
    provider: Value,
    request_id: String,
) -> Result<Value> {
    let fields = input
        .as_object_mut()
        .ok_or_else(|| Error::from_reason("Invalid run input"))?;
    fields.shift_remove("apiKey");
    fields.entry("environment").or_insert("standard".into());
    let digest = format!(
        "{:x}",
        Sha256::digest(canonical_json(&json!({"input":input,"provider":provider})).as_bytes())
    );
    Ok(json!({"schema":"theorem-os.web-creation.v1","requestId":request_id,"digest":digest}))
}
#[napi]
pub fn queue_admission(
    closing: bool,
    statuses: Vec<String>,
    owner_count: u32,
    queue_limit: u32,
    owner_limit: u32,
) -> Option<String> {
    if closing {
        return Some("服务正在停止，请稍后重试。".into());
    }
    let active = statuses.iter().filter(|s| s.as_str() == "running").count();
    let waiting = statuses.iter().filter(|s| s.as_str() == "queued").count();
    if active + waiting >= queue_limit as usize {
        return Some(format!(
            "运行队列已满：{active} 个任务正在运行，{waiting} 个在排队。草稿已保留，请等几分钟后再提交。"
        ));
    }
    if owner_count >= owner_limit {
        return Some(format!(
            "已达到 {owner_limit} 条运行记录的上限。请先下载需要的档案，删除已结束的记录后重试。"
        ));
    }
    None
}
#[napi]
pub fn initial_run(mut visible: Value, now: String) -> Result<Value> {
    let obj = visible
        .as_object_mut()
        .ok_or_else(|| Error::from_reason("Invalid run input"))?;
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
    let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| Error::from_reason(e.to_string()))?;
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
#[napi]
pub fn cancel_run(mut run: Value, now: String, event_limit: u32) -> Result<Option<Value>> {
    if matches!(
        run["status"].as_str(),
        Some("completed" | "cancelled" | "error")
    ) || run["result"]["status"] == "evaluated_passed"
    {
        return Ok(None);
    }
    let events = run["events"]
        .as_array_mut()
        .ok_or_else(|| Error::from_reason("Invalid run events"))?;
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

fn canonical_file(path: &std::path::Path, value: &Value, immutable: bool) -> std::io::Result<()> {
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

#[napi]
pub fn persist_run(
    root: String,
    owner: String,
    mut summary: Value,
    observation: Option<f64>,
    creation: Option<Value>,
) -> Result<()> {
    use std::{fs, io, path::Path};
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
    visible(&mut summary);
    let id = summary["id"]
        .as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 128
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
        .ok_or_else(|| Error::from_reason("Invalid run id"))?;
    let home = Path::new(&root)
        .join("owners")
        .join(format!("{:x}", Sha256::digest(owner.as_bytes())));
    let dir = home.join("runs").join(id);
    let store = || -> io::Result<()> {
        canonical_file(&home.join("owner.json"), &json!({"owner":owner}), true)?;
        let events = summary["events"]
            .as_array()
            .ok_or_else(|| io::Error::other("Invalid run events"))?;
        for event in events {
            let seq = event["sequence"]
                .as_u64()
                .ok_or_else(|| io::Error::other("Invalid run event sequence"))?;
            canonical_file(&dir.join("events").join(format!("{seq}.json")), event, true)?;
        }
        let path = dir.join("run.json");
        let creation = match creation {
            Some(value) => Some(value),
            None => match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice::<Value>(&bytes)?
                    .get("creation")
                    .cloned(),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => return Err(e),
            },
        };
        let mut record = json!({"owner":owner,"run":summary});
        if let Some(creation) = creation {
            record["creation"] = creation;
        }
        if let Some(sequence) = observation {
            record["observationSequence"] = (sequence as u64).into();
        }
        canonical_file(&path, &record, false)
    };
    store().map_err(|e| Error::from_reason(e.to_string()))
}

/// Queue position is the stable insertion order in the job registry. Only available slots
/// may be dispatched; the remaining jobs see the updated active-worker count.
#[napi]
pub fn plan_web_queue(queued: Vec<String>, running: u32, slots: u32, dispatch: bool) -> Value {
    let count = if dispatch {
        (slots.saturating_sub(running) as usize).min(queued.len())
    } else {
        0
    };
    let assigned = running as usize + count;
    json!({"start":&queued[..count], "waiting":queued[count..].iter().enumerate().map(|(ahead,id)|json!({
        "id":id,"queue":{"position":ahead+1,"ahead":ahead,"running":assigned,"slots":slots}
    })).collect::<Vec<_>>()})
}
