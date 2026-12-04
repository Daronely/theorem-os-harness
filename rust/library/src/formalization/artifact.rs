//! Authenticate the three files of an approved formalization and publish them together.
use super::{Result, archive_json, parse};
use crate::{author, io};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;
use theoremos_lean::image::hash;

fn source(value: &Value) -> Result<&str> {
    let source = value["candidate"]["source"]
        .as_str()
        .ok_or("formalization_artifact_changed")?;
    if value["request"]["statementOnly"] == true {
        source
            .strip_suffix(
                "theorem formalizedQuestionCheck : _root_.formalizedQuestion := by sorry\n",
            )
            .ok_or_else(|| "formalization_statement_only_shape".into())
    } else {
        Ok(source)
    }
}

fn with_artifact<T: Send>(
    directory: &Path,
    read: impl FnOnce(Value, &str) -> T + Send,
) -> Result<T> {
    let directory = io::resolve(directory)?;
    let evidence_file = io::resolve(&directory.join("evidence.json"))?;
    let raw = io::text(&evidence_file, 16_000_000)?;
    archive_json::read(&raw, |input| {
        let evidence = parse(&input)?;
        if io::text(&io::resolve(&directory.join("Statement.lean"))?, 128 << 10)?
            != source(&evidence)?
            || io::text(&io::resolve(&directory.join("original.txt"))?, 256 << 10)?
                != evidence["request"]["statement"]
        {
            return Err("formalization_artifact_changed".into());
        }
        Ok(read(evidence, &raw))
    })
}

pub fn read(directory: &Path) -> Result<Value> {
    with_artifact(directory, |evidence, _| evidence)
}

pub fn read_text(directory: &Path) -> Result<String> {
    with_artifact(directory, |evidence, _| canonical_json(&evidence))
}

pub fn write(directory: &Path, raw: &str) -> Result<PathBuf> {
    let artifact = io::resolve(&directory.join("artifact"))?;
    let directory = artifact.parent().ok_or("math_path_invalid")?;
    if raw.len() > 16_000_000 {
        return Err("formalization_evidence_invalid".into());
    }
    archive_json::read(raw, |evidence| {
        let value = parse(&evidence)?;
        if fs::symlink_metadata(&artifact).is_ok() {
            return Err("formalization_artifact_exists".into());
        }
        let staging = tempfile::Builder::new()
            .prefix(".artifact-")
            .tempdir_in(directory)
            .map_err(|e| e.to_string())?;
        author::frozen(&staging.path().join("Statement.lean"), source(&value)?)?;
        author::frozen(
            &staging.path().join("original.txt"),
            value["request"]["statement"].as_str().unwrap(),
        )?;
        author::frozen(
            &staging.path().join("evidence.json"),
            &canonical_json(&evidence),
        )?;
        with_artifact(staging.path(), |_, _| ())?;
        author::sync(staging.path())?;
        fs::rename(staging.path(), &artifact).map_err(|e| e.to_string())?;
        author::sync(directory)?;
        Ok(artifact.clone())
    })
}

/// Move a checked round's frozen archive into place, or authenticate a move completed before a crash.
pub fn publish_round(
    directory: &Path,
    staging: &Path,
    request_digest: &str,
    round: u64,
    evidence_digest: &str,
) -> Result<()> {
    let directory = io::resolve(directory)?;
    let staging = io::resolve(staging)?;
    if !staging.starts_with(&directory) || staging == directory {
        return Err("formalization_checkpoint_changed:publication".into());
    }
    let destination = io::resolve(&directory.join("artifact"))?;
    let published = destination.try_exists().map_err(|e| e.to_string())?;
    let source = if published {
        destination.clone()
    } else {
        staging.join("artifact")
    };
    let valid = with_artifact(&source, |e, raw| {
        e["requestDigest"] == request_digest
            && e["round"].as_f64() == Some(round as f64)
            && hash(raw) == evidence_digest
    })?;
    if !valid {
        return Err("formalization_checkpoint_changed:publication".into());
    }
    if !published {
        fs::rename(source, destination).map_err(|e| e.to_string())?;
        author::sync(&directory)?;
        author::sync(&staging)?;
    }
    Ok(())
}
