//! Session storage and the public account/readiness view returned to the browser.
use super::community::ReadError;
use super::identity::{digest, record};
pub use crate::record_file::write_record;
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[path = "../../worker_image.rs"]
mod worker_image;

pub fn random_token() -> io::Result<String> {
    let mut bytes = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn path(root: &Path, id: &str) -> PathBuf {
    root.join("sessions").join(format!("{}.json", digest(id)))
}
pub fn save(root: &Path, id: &str, value: &impl Serialize) -> Result<(), ReadError> {
    write_record(&path(root, id), value)
}
pub fn remove(root: &Path, id: &str) -> Result<(), ReadError> {
    match fs::remove_file(path(root, id)) {
        Ok(()) => File::open(root.join("sessions"))?.sync_all()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
pub fn millis(t: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(t)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}
pub fn quota(data: &Path, account: &str, limits: &Value, now: i64) -> Result<Value, ReadError> {
    let window = limits["windowHours"].as_i64().unwrap_or(24);
    let rec = record(&data.join("usage").join(format!("{}.json", digest(account))))?
        .unwrap_or(Value::Null);
    let end = rec["windowEnd"]
        .as_i64()
        .or_else(|| rec["windowStart"].as_i64().map(|t| t + window * 3_600_000));
    let current = rec["schema"] == "theorem-os.web-usage.v1" && end.is_some_and(|t| now < t);
    let mut out = json!({"windowHours":window,"windowEndsAt":millis(if current {end.unwrap()}else{now+window*3_600_000})});
    for k in ["runs", "formalizations", "explanations"] {
        out[k] = json!({"limit":limits[k],"used":if current{rec["counts"][k].as_i64().unwrap_or(0)}else{0}});
    }
    Ok(out)
}
pub fn has_password(data: &Path, login: &str) -> Result<bool, ReadError> {
    let r = record(
        &data
            .join("passwords")
            .join(format!("{}.json", digest(login))),
    )?
    .unwrap_or(Value::Null);
    let hex = |s: &Value, n| {
        s.as_str().is_some_and(|s| {
            s.len() == n
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
    };
    Ok(r["algorithm"] == "scrypt" && hex(&r["salt"], 32) && hex(&r["digest"], 128))
}
pub use crate::vault::list as saved_keys;
pub struct Readiness {
    cached: tokio::sync::Mutex<Option<(Instant, Value)>>,
}
impl Readiness {
    pub fn new() -> Self {
        Self {
            cached: tokio::sync::Mutex::new(None),
        }
    }
    pub async fn probe(&self, image: &str) -> Value {
        let mut cached = self.cached.lock().await;
        if let Some((at, body)) = &*cached
            && at.elapsed() < Duration::from_secs(10)
        {
            return body.clone();
        }
        let body = worker_image::probe(image).await.result;
        *cached = Some((Instant::now(), body.clone()));
        body
    }
}
