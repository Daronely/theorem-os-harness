use crate::{community::ReadError, community_admission::*};
use napi::{Error, JsFunction};
use napi_derive::napi;
use serde_json::Value;
use std::path::Path;
fn api_error(e: ReadError) -> Error {
    Error::from_reason(format!("Community admission failed: {e:?}"))
}
#[napi]
pub fn recover_community_admission(root: String) -> napi::Result<Option<String>> {
    store(Path::new(&root), 0)
        .and_then(|db| recover(&db))
        .map_err(api_error)
}
#[napi]
pub fn pending_community_submissions(root: String) -> napi::Result<Vec<String>> {
    (|| {
        let db = store(Path::new(&root), 0)?;
        pending_submissions(&db)
    })()
    .map_err(api_error)
}
#[napi]
pub fn next_community_task(root: String) -> napi::Result<String> {
    store(Path::new(&root), 0)
        .and_then(|db| next_task(&db))
        .map_err(api_error)
}
#[napi]
pub fn publish_community_task(
    root: String,
    admin: bool,
    task: Value,
    activity_file: String,
) -> napi::Result<Value> {
    store(Path::new(&root), 0)
        .and_then(|db| publish(&db, admin, task, activity_file))
        .map_err(api_error)
}
#[napi]
pub fn enqueue_community_submission(
    root: String,
    owner: String,
    input: Value,
    now: f64,
    activity_file: String,
    check_source: JsFunction,
) -> napi::Result<Value> {
    // Keep the existing Lean source guard in the checker, after the cheaper quota checks.
    let source_error = || -> napi::Result<String> {
        check_source
            .call_without_args(None)?
            .coerce_to_string()?
            .into_utf8()?
            .into_owned()
    };
    let now = now as i64;
    let db = store(Path::new(&root), now).map_err(api_error)?;
    enqueue(&db, &owner, input, now, activity_file, || {
        source_error().map_err(|e| ReadError::Invalid(e.to_string()))
    })
    .map_err(api_error)
}
