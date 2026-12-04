//! A consumer checks the same process or mapped mount each time it reuses sealed dependencies.
use crate::configuration::configuration;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

type Result<T> = std::result::Result<T, String>;
pub(crate) fn hash(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
pub(crate) fn metadata(value: &Value) -> bool {
    value.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "schema" | "sourceCacheRoot" | "config" | "sourceIdentity" | "stats" | "contents"
            )
        })
    }) && value["schema"] == "deepscientist.math.proof-environment-inputs.v1"
        && value["sourceCacheRoot"].is_string()
        && hash(&value["sourceIdentity"])
        && value.get("contents").is_none_or(|s| s == "sources")
        && value["config"]
            .as_object()
            .is_some_and(|o| o.values().all(|v| v.is_null() || hash(v)))
        && value["stats"].as_object().is_some_and(|o| {
            o.len() == 3
                && ["files", "bytes"].iter().all(|k| {
                    o.get(*k)
                        .and_then(Value::as_f64)
                        .is_some_and(|n| n >= 0.0 && n.fract() == 0.0)
                })
                && o.get("publications").and_then(Value::as_f64) == Some(1.0)
        })
}
pub fn verify(project: &Path, descriptor: &Value, expected: &Path, mapped: bool) -> Result<()> {
    if !mapped {
        let pid = descriptor["pid"]
            .as_u64()
            .ok_or("Sealed proof environment descriptor is invalid.")?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).map_err(|e| e.to_string())?;
        let fields = stat
            .rsplit_once(") ")
            .map(|(_, rest)| rest.split_whitespace().collect::<Vec<_>>())
            .unwrap_or_default();
        if fields.len() < 20 || fields[0] == "Z" {
            return Err("Sealed proof environment process is unavailable.".into());
        }
        if descriptor["startTime"] != fields[19] {
            return Err("Sealed proof environment process identity changed.".into());
        }
    }
    let root = fs::metadata(expected).map_err(|e| e.to_string())?;
    if !root.is_dir()
        || descriptor["device"].as_str() != Some(root.dev().to_string().as_str())
        || descriptor["inode"].as_str() != Some(root.ino().to_string().as_str())
    {
        return Err("Sealed proof environment root identity changed.".into());
    }
    let bytes = fs::read(expected.join(".deepscientist-proof-environment.json"))
        .map_err(|e| e.to_string())?;
    if descriptor["metadataHash"] != format!("{:x}", Sha256::digest(&bytes)) {
        return Err("Sealed proof environment metadata changed.".into());
    }
    let mut record: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if !metadata(&record) {
        return Err("Sealed proof environment metadata is invalid.".into());
    }
    if descriptor.get("contents") != record.get("contents") {
        return Err("Sealed proof environment package contents changed.".into());
    }
    let mut current = configuration(project)?;
    for config in [&mut record["config"], &mut current] {
        config
            .as_object_mut()
            .unwrap()
            .shift_remove(".lake/package-overrides.json");
    }
    if record["config"] != current {
        return Err("Sealed proof environment does not match the project configuration.".into());
    }
    let binding =
        json!({"imageSha256":descriptor["imageSha256"],"metadataHash":descriptor["metadataHash"]});
    if descriptor["stats"] != record["stats"]
        || descriptor["identity"] != format!("{:x}", Sha256::digest(binding.to_string()))
    {
        return Err("Sealed proof environment binding changed.".into());
    }
    Ok(())
}
