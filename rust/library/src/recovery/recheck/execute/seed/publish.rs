//! Publish only the new records made by this verifier, preserving reachable segments on retry.
use super::*;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
const LIMIT: usize = 32 * 1024 * 1024;
const MAX: usize = 4096;
fn envelope(schema: &str, state: &Value) -> Value {
    json!({"schema":schema,"runId":state["runId"],"problemReceiptDigest":state["problem"]["receiptDigest"],
        "environmentDigest":state["environmentDigest"]})
}
fn flush(dir: &Path, body: &mut Value, items: &mut Vec<Value>) -> Result<()> {
    body["artifacts"] = std::mem::take(items).into();
    let text = canonical_json(body);
    let sha = crate::recovery::digest(&text);
    let file = dir.join(format!("{sha}.json"));
    io::canonical(&file)?;
    if file.try_exists()? {
        if io::text(&file, LIMIT)? != text {
            return Err("math_declaration_artifact_segment_changed".into());
        }
    } else {
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(text.as_bytes())?;
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o400))?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(file)?;
        File::open(dir)?.sync_all()?;
    }
    body["previous"] = sha.into();
    body["artifacts"] = json!([]);
    Ok(())
}
pub(super) fn records(directory: &Path, state: &Value, new: Vec<Value>) -> Result<()> {
    let source = Path::new(required(&state["problem"], "workspace")?);
    if directory.starts_with(source) {
        return Err("math_declaration_artifact_manifest_inside_source_workspace".into());
    }
    let file = directory.join("declarations.json");
    let mut records = knowledge::selected_records(directory, state)?;
    let mut ids = records
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect::<HashSet<_>>();
    let added = new
        .into_iter()
        .filter(|r| ids.insert(r["id"].as_str().unwrap().into()))
        .collect::<Vec<_>>();
    if added.is_empty() {
        return Ok(());
    }
    let previous = if file.try_exists()? {
        serde_json::from_str::<Value>(&io::text(&file, LIMIT)?)?["head"]
            .as_str()
            .map(str::to_owned)
    } else {
        None
    };
    let count = records.len() + added.len();
    let entries = if previous.is_some() {
        added
    } else {
        records.extend(added);
        if records.len() <= MAX {
            let mut root = envelope("theorem-os.declaration-artifacts.v1", state);
            root["artifacts"] = json!(records);
            let text = canonical_json(&root);
            if text.len() <= LIMIT {
                return Ok(io::replace(&file, &text)?);
            }
        }
        records
    };
    let dir = directory.join("declarations.d");
    io::canonical(&dir)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let mut segment = envelope("theorem-os.declaration-artifacts.segment.v1", state);
    segment["previous"] = json!(previous);
    segment["artifacts"] = json!([]);
    let mut bytes = canonical_json(&segment).len();
    let mut batch = vec![];
    for record in entries {
        let size = canonical_json(&record).len();
        if batch.len() >= MAX || bytes + size + usize::from(!batch.is_empty()) > LIMIT {
            if !batch.is_empty() {
                flush(&dir, &mut segment, &mut batch)?;
                bytes = canonical_json(&segment).len();
            }
            if bytes + size > LIMIT {
                return Err("math_declaration_artifact_record_too_large".into());
            }
        }
        bytes += size + usize::from(!batch.is_empty());
        batch.push(record);
    }
    if !batch.is_empty() {
        flush(&dir, &mut segment, &mut batch)?;
    }
    let mut root = envelope("theorem-os.declaration-artifacts.v2", state);
    root["head"] = segment["previous"].clone();
    root["count"] = count.into();
    Ok(io::replace(&file, &canonical_json(&root))?)
}
