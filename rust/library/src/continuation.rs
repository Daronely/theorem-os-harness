//! Read the immutable snapshots published by the host. Even a single page is
//! returned only after the entire manifest and every referenced blob verify.
pub mod capture;
pub mod freeze;
pub mod history;
pub mod input;
pub mod seed;
pub mod seed_checkout;
pub mod seed_documents;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, Metadata},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

const SNAPSHOT_INVALID: &str = "math_continuation_snapshot_invalid";
const IDENTITY_CHANGED: &str = "math_continuation_identity_changed";
const ATTACHMENTS_INVALID: &str = "math_continuation_attachments_invalid";
const INTEGRITY: &str = "math_runtime_integrity";
const TOO_LARGE: &str = "math_runtime_file_too_large";
const MAX_MANIFEST_BYTES: usize = 1_000_000;
const SNAPSHOT_SCHEMA: &str = "theorem-os.continuation-snapshot.v1";

pub struct Snapshot {
    pub digest: String,
    pub task_digest: String,
    pub problem_receipt_digest: String,
    pub attachments: Vec<Attachment>,
}

pub struct Attachment {
    pub id: String,
    pub kind: String,
    pub evidence: String,
    pub sha256: String,
    pub bytes: usize,
    pub text: String,
    pub run_id: Option<String>,
    pub commit: Option<String>,
    pub source: Option<String>,
}

// Field order is the host's canonical JSON key order. Required fields include
// provenance.evidence, which the host fills in before it freezes the manifest.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    attachments: Vec<ManifestAttachment>,
    problem_receipt_digest: String,
    schema: String,
    task_digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ManifestAttachment {
    bytes: usize,
    content_path: String,
    id: String,
    kind: String,
    path: String,
    provenance: Provenance,
    sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Provenance {
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    evidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<String>,
}

fn lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn digest_string(s: &str) -> bool {
    s.len() == 64 && lower_hex(s)
}

fn valid_string(s: &str, max_units: usize) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= max_units
}

impl ManifestAttachment {
    fn valid(&self) -> bool {
        let id = self.id.as_bytes();
        (1..=64).contains(&id.len())
            && id[0].is_ascii_alphanumeric()
            && id
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(b))
            && matches!(
                self.kind.as_str(),
                "proof-source" | "research-notes" | "diagnostics" | "reference"
            )
            && valid_string(&self.path, 4096)
            && !self.path.contains('\0')
            && self.bytes <= 16_000_000
            && digest_string(&self.sha256)
            && matches!(
                self.provenance.evidence.as_str(),
                "unverified" | "recorded-not-replayed"
            )
            && self
                .provenance
                .source
                .as_deref()
                .is_none_or(|s| valid_string(s, 1000))
            && self
                .provenance
                .run_id
                .as_deref()
                .is_none_or(|s| valid_string(s, 128))
            && self
                .provenance
                .commit
                .as_deref()
                .is_none_or(|s| matches!(s.len(), 40 | 64) && lower_hex(s))
    }
}

// JavaScript may freeze a lone UTF-16 surrogate in an advisory path, source
// label or run ID. Rust strings cannot hold it. Use one placeholder for length and canonical form
// checks. For identity checks, retain only original scalar provenance. Accept exactly
// JSON.stringify's lowercase, unpaired escapes. The digest binds the original.
fn metadata_with_scalar_placeholders(text: &str) -> Result<String, String> {
    let mut output = String::new();
    let mut previous_end = 0;
    let mut previous_high_end = None;
    let mut escaped = text.match_indices('\\');
    while let Some((index, _)) = escaped.next() {
        let tail = &text[index + 1..];
        if tail.starts_with('\\') {
            escaped.next();
            continue;
        }
        let Some(hex) = tail.strip_prefix('u').and_then(|tail| tail.get(..4)) else {
            continue;
        };
        let Ok(unit) = u16::from_str_radix(hex, 16) else {
            continue;
        };
        if !lower_hex(hex) || !(0xd800..=0xdfff).contains(&unit) {
            continue;
        }
        let high = unit <= 0xdbff;
        if !high && previous_high_end == Some(index) {
            return Err(SNAPSHOT_INVALID.into());
        }
        output.push_str(&text[previous_end..index]);
        output.push('�');
        previous_end = index + 6;
        previous_high_end = high.then_some(previous_end);
    }
    if output.is_empty() {
        return Err(SNAPSHOT_INVALID.into());
    }
    output.push_str(&text[previous_end..]);
    Ok(output)
}

fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let adjusted;
    let original = text;
    let (mut manifest, text): (Manifest, _) = match serde_json::from_str(text) {
        Ok(manifest) => (manifest, text),
        Err(_) => {
            adjusted = metadata_with_scalar_placeholders(text)?;
            (
                serde_json::from_str(&adjusted).map_err(|_| SNAPSHOT_INVALID)?,
                adjusted.as_str(),
            )
        }
    };
    if manifest.schema != SNAPSHOT_SCHEMA
        || !digest_string(&manifest.task_digest)
        || !digest_string(&manifest.problem_receipt_digest)
        || !(1..=32).contains(&manifest.attachments.len())
        || !manifest.attachments.iter().all(ManifestAttachment::valid)
    {
        return Err(SNAPSHOT_INVALID.into());
    }
    let mut ids = HashSet::new();
    let mut sizes = HashMap::new();
    let mut total = 0;
    for item in &manifest.attachments {
        total += item.bytes;
        if total > 64_000_000
            || !ids.insert(&item.id)
            || sizes
                .insert(&item.sha256, item.bytes)
                .is_some_and(|previous| previous != item.bytes)
        {
            return Err(ATTACHMENTS_INVALID.into());
        }
    }
    if manifest
        .attachments
        .iter()
        .any(|item| item.content_path != format!("continuation/{}.txt", item.sha256))
        || serde_json::to_string(&manifest).unwrap() != text
    {
        return Err(SNAPSHOT_INVALID.into());
    }
    if text != original {
        // The placeholder must never compare equal to a literal replacement character.
        #[derive(Deserialize)]
        struct Labels<'a> {
            #[serde(borrow)]
            provenance: HashMap<String, &'a serde_json::value::RawValue>,
        }
        #[derive(Deserialize)]
        struct LabelsManifest<'a> {
            #[serde(borrow)]
            attachments: Vec<Labels<'a>>,
        }
        let raw: LabelsManifest = serde_json::from_str(original).map_err(|_| SNAPSHOT_INVALID)?;
        for (attachment, labels) in manifest.attachments.iter_mut().zip(raw.attachments) {
            let scalar = |key: &str| {
                labels
                    .provenance
                    .get(key)
                    .and_then(|v| serde_json::from_str::<String>(v.get()).ok())
            };
            attachment.provenance.source = scalar("source");
            attachment.provenance.run_id = scalar("runId");
        }
    }
    Ok(manifest)
}

fn path_identity(meta: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mode(),
        meta.mtime(),
        meta.mtime_nsec(),
        meta.ctime(),
        meta.ctime_nsec(),
    )
}

fn os_error(path: &Path, err: io::Error) -> String {
    if err.kind() == io::ErrorKind::NotFound {
        format!(
            "ENOENT: no such file or directory, open '{}'",
            path.display()
        )
    } else {
        format!("{}: {err}", path.display())
    }
}

fn read_frozen(path: &Path, max: usize) -> Result<String, String> {
    // Reject a link in any component, including a dangling link, before opening
    // with NOFOLLOW. A regular file may also get replaced while the read runs.
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(m) if m.is_symlink() => return Err("math_path_invalid".into()),
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(os_error(path, e)),
        }
    }
    let map_error = |e| os_error(path, e);
    let mut fd = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(map_error)?;
    let stat = fd.metadata().map_err(map_error)?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err(INTEGRITY.into());
    }
    if stat.len() > max as u64 {
        return Err(TOO_LARGE.into());
    }
    let mut data = Vec::with_capacity(stat.len() as usize);
    (&mut fd)
        .take(max as u64 + 1)
        .read_to_end(&mut data)
        .map_err(map_error)?;
    if data.len() > max {
        return Err(TOO_LARGE.into());
    }
    let current = fs::symlink_metadata(path).map_err(map_error)?;
    if current.nlink() != 1
        || path_identity(&stat) != path_identity(&current)
        || path_identity(&stat) != path_identity(&fd.metadata().map_err(map_error)?)
    {
        return Err(INTEGRITY.into());
    }
    if current.mode() & 0o777 != 0o400 {
        return Err("math_continuation_file_not_frozen".into());
    }
    String::from_utf8(data).map_err(|_| "math_continuation_invalid_utf8".into())
}

pub fn load(file: &str, digest: &str) -> Result<Snapshot, String> {
    if !digest_string(digest) {
        return Err(IDENTITY_CHANGED.into());
    }
    let joined = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join(file);
    let mut resolved = PathBuf::new();
    for part in joined.components() {
        if part == Component::ParentDir {
            resolved.pop();
        } else {
            resolved.push(part);
        }
    }
    let manifest_text = read_frozen(&resolved, MAX_MANIFEST_BYTES)?;
    if format!("{:x}", Sha256::digest(manifest_text.as_bytes())) != digest {
        return Err(IDENTITY_CHANGED.into());
    }
    let manifest = parse_manifest(&manifest_text)?;
    let mut verified: HashMap<String, usize> = HashMap::new();
    let mut attachments: Vec<Attachment> = Vec::with_capacity(manifest.attachments.len());
    for item in manifest.attachments {
        let text = if let Some(&index) = verified.get(&item.sha256) {
            attachments[index].text.clone()
        } else {
            let text = read_frozen(&resolved.with_file_name(&item.content_path), item.bytes)?;
            if text.len() != item.bytes
                || format!("{:x}", Sha256::digest(text.as_bytes())) != item.sha256
            {
                return Err("math_continuation_content_changed".into());
            }
            verified.insert(item.sha256.clone(), attachments.len());
            text
        };
        attachments.push(Attachment {
            id: item.id,
            kind: item.kind,
            evidence: item.provenance.evidence,
            source: item.provenance.source,
            run_id: item.provenance.run_id,
            commit: item.provenance.commit,
            sha256: item.sha256,
            bytes: item.bytes,
            text,
        });
    }
    Ok(Snapshot {
        digest: digest.to_string(),
        task_digest: manifest.task_digest,
        problem_receipt_digest: manifest.problem_receipt_digest,
        attachments,
    })
}

pub fn page(
    snapshot: &Snapshot,
    id: &str,
    offset: usize,
    max_bytes: usize,
) -> Result<Value, String> {
    if !(1024..=16000).contains(&max_bytes) {
        return Err("math_continuation_read_options_invalid".into());
    }
    let item = snapshot
        .attachments
        .iter()
        .find(|item| item.id == id)
        .ok_or("math_continuation_attachment_not_found")?;
    // Translate only the requested window. A page cannot have more UTF-16
    // units than its byte budget, even before JSON escaping and metadata.
    let mut chars = item.text.chars();
    let mut skipped = 0;
    while skipped < offset {
        skipped += chars
            .next()
            .ok_or("math_continuation_read_position_invalid")?
            .len_utf16();
    }
    if skipped != offset {
        return Err("math_continuation_read_position_invalid".into());
    }
    let window: Vec<u16> = chars.as_str().encode_utf16().take(max_bytes + 1).collect();
    let packet = |count| {
        let truncated = count < window.len();
        let mut value = json!({
            "schema": "theorem-os.continuation-page.v1", "authority": "advisory-continuation",
            "proofAcceptance": "not-assessed", "taskDigest": snapshot.task_digest,
            "problemReceiptDigest": snapshot.problem_receipt_digest, "snapshotDigest": snapshot.digest,
            "id": item.id, "kind": item.kind, "evidence": item.evidence, "sha256": item.sha256,
            "bytes": item.bytes, "offsetEncoding": "utf16-code-unit", "endOffsetExclusive": true,
            "startOffset": offset, "endOffset": offset + count,
            "text": String::from_utf16(&window[..count]).unwrap(), "truncated": truncated
        });
        if truncated {
            value["nextOffset"] = json!(offset + count);
        }
        value
    };
    let fits = |v: &Value| v.to_string().len() < max_bytes;
    if window.len() <= max_bytes {
        let whole = packet(window.len());
        if fits(&whole) {
            return Ok(whole);
        }
    }
    let mut low = 1;
    let mut high = window.len().saturating_sub(1);
    let mut best = 0;
    while low <= high {
        let middle = (low + high) / 2;
        let count = middle - usize::from((0xdc00..=0xdfff).contains(&window[middle]));
        if fits(&packet(count)) {
            best = count;
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    if best == 0 {
        return Err("math_continuation_read_budget_too_small".into());
    }
    Ok(packet(best))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_js_utf16_metadata_without_accepting_noncanonical_json() {
        let sha = "a".repeat(64);
        let mut manifest = json!({
            "attachments": [{"bytes": 0, "contentPath": format!("continuation/{sha}.txt"), "id": "notes",
                "kind":"reference", "path":"old-notes", "provenance":{"evidence":"unverified", "source":"PLACEHOLDER"},
                "sha256": sha}],
            "problemReceiptDigest":sha, "schema":"theorem-os.continuation-snapshot.v1", "taskDigest":sha
        });
        manifest.sort_all_objects();
        let template = manifest.to_string();
        for label in [
            r"\ud800",
            r"a\udff0\u0000",
            r"\\ud800\udc27",
            r"ab\ud800\ud801",
        ] {
            assert!(
                parse_manifest(&template.replace("PLACEHOLDER", label))
                    .unwrap()
                    .attachments[0]
                    .provenance
                    .source
                    .is_none()
            );
        }
        for label in [
            r"\uD800",
            r"\ud800\udc20",
            r"\udccc\ud800\udc00",
            r"\ud840\u0020",
        ] {
            assert_eq!(
                parse_manifest(&template.replace("PLACEHOLDER", label))
                    .err()
                    .as_deref(),
                Some(SNAPSHOT_INVALID)
            );
        }
    }
}
