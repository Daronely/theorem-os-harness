//! Save a captured run while the dispatcher owns its live record.
use crate::{
    community::ReadError,
    record_file::read_record,
    run_archive::{digest, saved, store},
};
use napi::{Error, Result};
use napi_derive::napi;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn run_dir(root: &str, owner: &str, id: &str) -> std::result::Result<PathBuf, ReadError> {
    if !(1..=128).contains(&id.len())
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(ReadError::Http(400, "运行标识无效。"));
    }
    Ok(Path::new(root)
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(id))
}

fn store_owned(
    root: &str,
    owner: &str,
    run: &Value,
    catalog: Option<&str>,
) -> std::result::Result<Value, ReadError> {
    let id = run["id"].as_str().unwrap_or_default();
    let dir = run_dir(root, owner, id)?;
    if !read_record(&dir.join("run.json"))?
        .is_some_and(|record| record["owner"] == owner && record["run"]["id"] == id)
    {
        return Err(ReadError::Http(404, "运行不存在或不属于当前会话。"));
    }
    store(run, &dir, catalog)
}

fn reply(result: std::result::Result<Value, ReadError>) -> Result<String> {
    match result {
        Ok(value) => Ok(json!({"value":value}).to_string()),
        Err(ReadError::Http(status, error)) => {
            Ok(json!({"status":status,"error":error}).to_string())
        }
        Err(ReadError::Invalid(error)) => Err(Error::from_reason(error)),
    }
}

#[napi]
pub fn archive_web_run(
    root: String,
    owner: String,
    run: String,
    catalog: Option<String>,
) -> Result<String> {
    let run = serde_json::from_str(&run).map_err(|e| Error::from_reason(e.to_string()))?;
    reply(store_owned(&root, &owner, &run, catalog.as_deref()))
}

#[napi]
pub fn read_web_archive(
    root: String,
    owner: String,
    id: String,
    archive: String,
) -> Result<String> {
    if archive.len() != 36
        || !archive
            .bytes()
            .all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9' | b'-'))
    {
        return reply(Ok(Value::Null));
    }
    reply(
        run_dir(&root, &owner, &id).and_then(|dir| match saved(&dir, &archive) {
            Err(ReadError::Http(404, _)) => Ok(Value::Null),
            result => result,
        }),
    )
}
