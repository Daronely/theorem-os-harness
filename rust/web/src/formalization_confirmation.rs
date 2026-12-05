//! Confirm a frozen formalization while its queue holds exclusive write authority.
use crate::{
    community::ReadError,
    formalization_binding::{INVALID, checked, digest},
    record_file::{read_record, write_record},
};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::path::Path;

const MISSING: ReadError = ReadError::Http(404, "形式化任务不存在或不属于当前会话。");

pub fn confirm(
    root: &Path,
    owner: &str,
    task: &str,
    expected: &str,
) -> std::result::Result<Value, ReadError> {
    if task.len() != 36
        || !task
            .bytes()
            .all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9' | b'-'))
    {
        return Err(MISSING);
    }
    let dir = root
        .join("owners")
        .join(digest(owner))
        .join("formalizations")
        .join(task);
    let file = dir.join("record.json");
    let mut saved = read_record(&file)?.ok_or(MISSING)?;
    if saved["owner"] != owner || saved["formalization"]["id"] != task {
        return Err(MISSING);
    }
    let status = saved["formalization"]["status"].as_str();
    if !matches!(status, Some("review" | "confirmed")) {
        return Err(ReadError::Http(409, "请等待形式化完成并核对原意。"));
    }
    let raw = read_record(&dir.join("evidence.json"))
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?;
    let evidence = checked(&raw, &saved)?;
    if saved["evidenceSha256"] != expected {
        return Err(ReadError::Http(409, "确认内容已改变，请刷新并重新核对。"));
    }
    let fields = if status == Some("review") {
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let fields = json!({
            "status":"confirmed", "confirmation":"manual", "confirmedAt":now, "updatedAt":now,
        });
        saved["formalization"]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        write_record(&file, &saved)?;
        fields
    } else {
        Value::Null
    };
    Ok(json!({"evidence":evidence,"fields":fields}))
}
