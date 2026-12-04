//! Save advisory compiler output and verify a cached reference before reuse.
use crate::{
    configuration::{canonical, canonical_json},
    diagnostics::parse_lean_diagnostic_output,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File},
    io::{self, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};

type Result<T> = std::result::Result<T, String>;
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) fn save(file: &Path, text: &str) -> Result<()> {
    canonical(file)?;
    let parent = file.parent().ok_or("math_path_invalid")?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(parent)
        .map_err(|e| e.to_string())?;
    let temporary = tempfile::Builder::new()
        .prefix(".lean-diagnostics-")
        .tempfile_in(parent)
        .map_err(|e| e.to_string())?;
    let (mut handle, temp) = temporary.keep().map_err(|e| e.error.to_string())?;
    handle
        .write_all(text.as_bytes())
        .and_then(|()| handle.sync_all())
        .map_err(|e| e.to_string())?;
    fs::rename(&temp, file)
        .and_then(|()| File::open(parent)?.sync_all())
        .map_err(|e| e.to_string())
}
pub fn latest(project: &Path, record: Value) -> Result<()> {
    save(
        &project.join(".lake/lean-diagnostics-latest.json"),
        &canonical_json(&record),
    )
}
pub fn retain(project: &Path, context: Value, process: &Value) -> Result<Value> {
    let stdout = process["stdout"]
        .as_str()
        .ok_or("missing compiler stdout")?;
    let stderr = process["stderr"]
        .as_str()
        .ok_or("missing compiler stderr")?;
    let matches = |text: &str, key: &str| {
        process[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| digest(text) == s)
    };
    let complete = match (
        matches(stdout, "stdoutSha256"),
        matches(stderr, "stderrSha256"),
    ) {
        (Some(false), _) | (_, Some(false)) => Value::Bool(false),
        (Some(true), Some(true)) => Value::Bool(true),
        _ => Value::Null,
    };
    let mut messages = Vec::new();
    for stream in [stdout, stderr] {
        if let Some(list) = parse_lean_diagnostic_output(stream.into())["messages"].as_array_mut() {
            messages.append(list);
        }
    }
    let mut record = context;
    record["schema"] = "theoremos.lean-diagnostics.v1".into();
    record["authority"] = "advisory-lean-process".into();
    for key in [
        "stdout",
        "stderr",
        "stdoutSha256",
        "stderrSha256",
        "exitCode",
        "timedOut",
    ] {
        record[key] = process[key].clone();
    }
    record["aborted"] = process["aborted"].as_bool().unwrap_or(false).into();
    record["captureComplete"] = complete.clone();
    record["messages"] = messages.into();
    let text = canonical_json(&record);
    let hash = digest(&text);
    let relative = format!(".lake/diagnostic-artifacts/{hash}.json");
    save(&project.join(&relative), &text)?;
    Ok(
        json!({"reference":{"path":relative,"digest":hash,"sourceDigest":record["sourceDigest"],"environmentDigest":record["environmentDigest"],"captureComplete":complete},"observed": record["messages"].take()}),
    )
}

pub fn captured(project: &Path, reference: &Value, env: &str) -> bool {
    let Some(hash) = reference["digest"].as_str().filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) else {
        return false;
    };
    let relative = format!(".lake/diagnostic-artifacts/{hash}.json");
    if reference["path"] != relative || reference["environmentDigest"] != env {
        return false;
    }
    let file = project.join(relative);
    canonical(&file).is_ok() && fs::read(&file).is_ok_and(|bytes| digest(bytes) == hash)
}

pub fn outputs(output: &str) -> Result<String> {
    let stem = output
        .strip_suffix(".olean")
        .ok_or("invalid Lean output path")?;
    let paths = [
        output.to_owned(),
        format!("{output}.private"),
        format!("{output}.server"),
        format!("{stem}.ir"),
        format!("{stem}.ir.sig"),
    ];
    let mut digests = Vec::new();
    for name in paths {
        let path = Path::new(&name);
        canonical(path)?;
        match File::open(path) {
            Ok(mut fd) => {
                let mut hash = Sha256::new();
                io::copy(&mut fd, &mut hash).map_err(|e| e.to_string())?;
                digests.push(Some(format!("{:x}", hash.finalize())));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => digests.push(None),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(digest(json!(digests).to_string()))
}
