//! Read a fixed prefix of a stored run journal. A partial log is advisory evidence.
pub mod artifacts;
pub mod category;
mod events;
pub mod markdown;
pub mod report;
use crate::io;
pub use events::{indexed, report_events};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

const MAX_LOG: u64 = 16 << 20;
const MAX_BATCH: usize = 4 << 20;

struct Unavailable(&'static str, &'static str);
impl Unavailable {
    fn record(&self, journal: &mut Value) {
        journal["status"] = self.0.into();
        journal["diagnostics"] = json!([self.1]);
    }
}
fn batch_log(batch_file: &Path, output: Option<&str>) -> Result<PathBuf, Unavailable> {
    let text = io::text(batch_file, MAX_BATCH)
        .map_err(|_| Unavailable("unreadable", "math_inspect_batch_unreadable"))?;
    let invalid = || Unavailable("invalid", "math_inspect_batch_invalid");
    let batch: Value = serde_json::from_str(&text).map_err(|_| invalid())?;
    let jobs = batch["jobs"].as_array().ok_or_else(invalid)?;
    let output = output.ok_or(Unavailable("unmapped", "math_inspect_batch_output_unknown"))?;
    let mut jobs = jobs.iter().filter(|job| {
        job["output"]
            .as_str()
            .map(Path::new)
            .filter(|p| p.is_absolute())
            .and_then(|p| io::absolute(p).ok())
            .as_deref()
            == Some(Path::new(output))
    });
    let job = jobs
        .next()
        .ok_or(Unavailable("unmapped", "math_inspect_batch_no_job"))?;
    if jobs.next().is_some() {
        return Err(Unavailable("ambiguous", "math_inspect_batch_multiple_jobs"));
    }
    let invalid_log = || Unavailable("invalid", "math_inspect_batch_log_invalid");
    let path = job["log"]
        .as_str()
        .map(Path::new)
        .filter(|p| p.is_absolute())
        .ok_or_else(invalid_log)?;
    io::absolute(path).map_err(|_| invalid_log())
}
fn prefix(file: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)?;
    let meta = handle.metadata()?;
    if !meta.is_file() || meta.len() > (1u64 << 53) - 1 {
        return Err(std::io::Error::other("math_inspect_log_invalid"));
    }
    let planned = MAX_LOG.min(meta.len());
    let mut bytes = Vec::with_capacity(planned as usize);
    handle.take(planned).read_to_end(&mut bytes)?;
    let truncated = meta.len() > planned || (bytes.len() as u64) < planned;
    Ok((bytes, truncated))
}

/// Keep original event JSON intact across the addon, including strings and numbers
/// which the host can represent differently from serde_json. Only complete lines count.
pub fn journal(
    output: Option<&str>,
    batch: Option<&Path>,
    log: Option<&Path>,
) -> Result<(Value, Vec<u8>), String> {
    let source = if batch.is_some() {
        "batch"
    } else if log.is_some() {
        "log"
    } else {
        "none"
    };
    let mut journal = json!({"source":source,"status":"absent","runBinding":"unknown","coverage":"unknown","bytesRead":0,"ignoredLines":0,"truncated":false,"incompleteTailBytes":0,"diagnostics":[]});
    if let Some(out) = output {
        journal["outputFile"] = out.into()
    }
    let path = if let Some(batch) = batch {
        let path = io::absolute(batch)?;
        journal["batchFile"] = json!(path);
        match batch_log(&path, output) {
            Ok(log) => log,
            Err(error) => {
                error.record(&mut journal);
                return Ok((journal, vec![]));
            }
        }
    } else if let Some(file) = log {
        io::absolute(file)?
    } else {
        return Ok((journal, vec![]));
    };
    journal["file"] = json!(path);
    let (bytes, truncated) = match prefix(&path) {
        Ok(data) => data,
        Err(_) => {
            Unavailable("unreadable", "math_inspect_log_unreadable").record(&mut journal);
            return Ok((journal, vec![]));
        }
    };
    journal["bytesRead"] = bytes.len().into();
    journal["digest"] = format!("{:x}", Sha256::digest(&bytes)).into();
    journal["truncated"] = truncated.into();
    journal["status"] = "read".into();
    Ok((journal, bytes))
}
