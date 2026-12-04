//! Compatibility entry point for embedded Bun services using their own checker.
use crate::community_admission::{store, verdict};
use napi::{Error, Result};
use napi_derive::napi;
use std::path::Path;
#[napi]
pub fn finish_community_submission(
    root: String,
    id: String,
    passed: bool,
    reason: Option<String>,
    checked_at: String,
    activity_file: String,
) -> Result<()> {
    store(Path::new(&root), 0)
        .and_then(|db| verdict(&db, &id, passed, reason, &checked_at, activity_file))
        .map_err(|e| Error::from_reason(format!("Unable to store community verdict: {e:?}")))
}
