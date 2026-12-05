//! Convert explicitly supplied advisory attachments to a frozen continuation snapshot.
use super::{
    IDENTITY_CHANGED, MAX_MANIFEST_BYTES, SNAPSHOT_INVALID, SNAPSHOT_SCHEMA, freeze, parse_manifest,
};
use crate::{catalog, io};
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path};

const MANIFEST_INVALID: &str = "math_continuation_manifest_invalid";
const CONTENT_CHANGED: &str = "math_continuation_content_changed";

pub struct Input {
    pub digest: String,
    manifest: String,
    contents: HashMap<String, String>,
}

impl Input {
    /// Publish the frozen content and snapshot under the run directory.
    pub fn publish(&self, directory: &Path) -> Result<String, String> {
        freeze::publish(directory, &self.manifest, &self.digest, &self.contents)?;
        Ok(self.digest.clone())
    }
}

fn exact_text(file: &Path, limit: usize) -> Result<String, String> {
    String::from_utf8(io::bytes(file, limit)?).map_err(|_| "math_continuation_invalid_utf8".into())
}

pub fn read(file: &Path, task_digest: &str, receipt_digest: &str) -> Result<Input, String> {
    let file = io::resolve(file)?;
    let source = exact_text(&file, MAX_MANIFEST_BYTES)?;
    let mut snapshot: Value = serde_json::from_str(&source).map_err(|_| MANIFEST_INVALID)?;
    if snapshot["schema"] != "theorem-os.continuation-input.v1" {
        return Err(MANIFEST_INVALID.into());
    }
    snapshot["schema"] = SNAPSHOT_SCHEMA.into();
    for attachment in snapshot["attachments"]
        .as_array_mut()
        .ok_or(MANIFEST_INVALID)?
    {
        let item = attachment.as_object_mut().ok_or(MANIFEST_INVALID)?;
        if item.contains_key("contentPath") {
            return Err(MANIFEST_INVALID.into());
        }
        let sha256 = item
            .get("sha256")
            .and_then(Value::as_str)
            .ok_or(MANIFEST_INVALID)?;
        item.insert(
            "contentPath".into(),
            format!("continuation/{sha256}.txt").into(),
        );
        item.entry("provenance")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or(MANIFEST_INVALID)?
            .entry("evidence")
            .or_insert_with(|| "unverified".into());
        // JSON permits equivalent integer spellings such as 1.0. Canonical snapshots use integers.
        if let Some(bytes) = item.get("bytes").and_then(Value::as_f64)
            && bytes.fract() == 0.
            && (0. ..=16_000_000.).contains(&bytes)
        {
            item.insert("bytes".into(), json!(bytes as usize));
        }
    }
    let text = catalog::canonical(snapshot);
    let manifest = parse_manifest(&text).map_err(|error| {
        if error == SNAPSHOT_INVALID {
            MANIFEST_INVALID.into()
        } else {
            error
        }
    })?;
    if manifest.task_digest != task_digest || manifest.problem_receipt_digest != receipt_digest {
        return Err(IDENTITY_CHANGED.into());
    }
    let relative_to = file.parent().ok_or("math_path_invalid")?;
    let mut contents = HashMap::new();
    for item in manifest.attachments {
        let path = io::resolve(&relative_to.join(item.path))?;
        let content = exact_text(&path, item.bytes)?;
        if content.len() != item.bytes || catalog::hash(&content) != item.sha256 {
            return Err(CONTENT_CHANGED.into());
        }
        contents.insert(item.sha256, content);
    }
    Ok(Input {
        digest: catalog::hash(&text),
        manifest: text,
        contents,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::continuation::load;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn freezes_exact_continuation_content_at_the_original_task_identity() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("input.json");
        let previous = directory.path().join("previous.lean");
        let task = "a".repeat(64);
        let receipt = "b".repeat(64);
        let source = "\u{feff}theorem previous : True := by trivial\r\n";
        let hash = catalog::hash(source);
        let attachment = json!({"id":"previous-version","kind":"proof-source","path":"previous.lean","sha256":hash,"bytes":source.len()});
        let manifest = json!({"schema":"theorem-os.continuation-input.v1","taskDigest":task,"problemReceiptDigest":receipt,
            "attachments":[attachment]});
        fs::write(&file, manifest.to_string()).unwrap();
        fs::write(&previous, source).unwrap();
        assert!(matches!(read(&file, &receipt, &task), Err(error) if error == IDENTITY_CHANGED));

        let input = read(&file, &task, &receipt).unwrap();
        let runtime = directory.path().join("runtime");
        let snapshot = runtime.join("continuation.json");
        fs::remove_file(&previous).unwrap();
        assert_eq!(input.publish(&runtime).unwrap(), input.digest);
        let archive = load(snapshot.to_str().unwrap(), &input.digest).unwrap();
        assert_eq!(archive.attachments[0].evidence, "unverified");
        assert_eq!(archive.attachments[0].text, source);
        let projected = freeze::project(
            &directory.path().join("projected"),
            &snapshot,
            &input.digest,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(projected).unwrap(),
            fs::read_to_string(snapshot).unwrap()
        );
    }

    #[test]
    fn rejects_changed_files_and_linked_attachments() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("input.json");
        let attachment = directory.path().join("previous.lean");
        let task = "a".repeat(64);
        let receipt = "b".repeat(64);
        fs::write(&file, json!({"schema":"theorem-os.continuation-input.v1","taskDigest":task,"problemReceiptDigest":receipt,
            "attachments":[{"id":"previous-version","kind":"proof-source","path":"previous.lean","sha256":catalog::hash("xyz"),"bytes":3}]}).to_string()).unwrap();
        fs::write(&attachment, "abc").unwrap();
        assert!(matches!(read(&file, &task, &receipt), Err(error) if error == CONTENT_CHANGED));
        fs::remove_file(&attachment).unwrap();
        let target = directory.path().join("linked-source.lean");
        fs::write(&target, "xyz").unwrap();
        symlink(target, &attachment).unwrap();
        assert!(matches!(read(&file, &task, &receipt), Err(error) if error == "math_path_invalid"));
    }
}
