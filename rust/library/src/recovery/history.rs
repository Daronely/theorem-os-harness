//! Only import the filtered Git stream. Blob and commit message data are opaque bytes.
use super::{Result, fail, oid, snapshot::Snapshot};
use flate2::read::MultiGzDecoder;
use std::{
    collections::{HashMap, HashSet},
    io::Read,
};

fn mark(s: &str) -> bool {
    s.strip_prefix(':')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}
pub fn stream(snapshot: &Snapshot) -> Result<(Vec<u8>, HashMap<String, String>)> {
    let problem = &snapshot.state["problem"];
    let project = &snapshot.manifest.project_relative;
    let mut allowed: HashSet<String> = ["RESEARCH.md".into()].into();
    allowed.extend(
        problem["ownedFiles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| format!("{project}/{}", k.as_str().unwrap())),
    );
    allowed.extend(
        problem["trustedFiles"]
            .as_object()
            .unwrap()
            .keys()
            .map(|k| format!("{project}/{k}")),
    );
    const LIMIT: u64 = 256 << 20;
    let mut bytes = Vec::new();
    MultiGzDecoder::new(snapshot.files["history.fast-export.gz"].as_slice())
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return fail("math_recovery_export_too_large");
    }
    let mut offset = 0;
    let mut commit = false;
    let mut current_mark = None;
    let mut marks = HashMap::new();
    while offset < bytes.len() {
        let end = offset
            + bytes[offset..]
                .iter()
                .position(|&b| b == b'\n')
                .ok_or("math_recovery_invalid_export")?;
        let line =
            std::str::from_utf8(&bytes[offset..end]).map_err(|_| "math_recovery_invalid_export")?;
        offset = end + 1;
        if let Some(n) = line.strip_prefix("data ") {
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return fail("math_recovery_invalid_export");
            }
            offset = offset
                .checked_add(n.parse().map_err(|_| "math_recovery_invalid_export")?)
                .filter(|v| *v <= bytes.len())
                .ok_or("math_recovery_invalid_export")?;
        } else if line == "blob" || line.starts_with("reset ") || line.starts_with("commit ") {
            commit = line.starts_with("commit ");
            current_mark = None;
        } else if let Some(id) = line.strip_prefix("mark ").filter(|v| mark(v)) {
            current_mark = Some(id)
        } else if let Some(original) = line.strip_prefix("original-oid ") {
            if !oid(original) {
                return fail("math_recovery_invalid_export");
            }
            if commit && let Some(id) = current_mark {
                marks.insert(original.to_string(), id.to_string());
            }
        } else if line.starts_with("M ") || line.starts_with("D ") {
            let name = line.strip_prefix("D ").or_else(|| {
                let value = line
                    .strip_prefix("M 100644 ")
                    .or_else(|| line.strip_prefix("M 100755 "))?;
                let (id, name) = value.split_once(' ')?;
                mark(id).then_some(name)
            });
            if !name.is_some_and(|v| allowed.contains(v)) {
                return fail("math_recovery_export_outside_ownership");
            }
        } else if !(matches!(line, "" | "done" | "deleteall")
            || ["author ", "committer ", "encoding "]
                .iter()
                .any(|p| line.starts_with(p))
            || ["from ", "merge "]
                .iter()
                .any(|p| line.strip_prefix(p).is_some_and(mark)))
        {
            return fail("math_recovery_invalid_export");
        }
    }
    if marks.is_empty() {
        return fail("math_recovery_empty_export");
    }
    Ok((bytes, marks))
}
