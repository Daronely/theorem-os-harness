//! Read explicit historical submissions and authenticate each source and local comparator receipt.
use super::{
    Result,
    archive::{Locations, allowed, arr, digest_json},
    build::Builder,
    enrichment::binding::{Binding, MISMATCH, Sidecar},
    schema,
};
use crate::io;
use chrono::NaiveDateTime;
use regex::Regex;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fs, path::Path, sync::LazyLock};
use theoremos_lean::declarations::whitespace;

const SOURCE_LIMIT: usize = 16 * 1024 * 1024;
static FORBIDDEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:solution\.lean|(?:.*[-_])?(?:auth|credentials?|secrets?|tokens?|passwords?|env(?:ironment)?|sessions?|journals?|transcripts?)(?:[-_.].*)?)$").unwrap()
});
fn safe(file: &str) -> bool {
    !file.contains(['\\', '\0'])
        && file
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !FORBIDDEN.is_match(part))
}
fn parse_bytes(bytes: &[u8], schema_name: &str, error: &str) -> Result<Value> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let value = serde_json::from_slice(bytes).map_err(|_| error.to_owned())?;
    schema::parse_root(schema_name, &value).ok_or_else(|| error.to_owned())
}
struct Snapshot {
    record: Value,
    files: Map<String, Value>,
    identities: Map<String, Value>,
    verification: Vec<u8>,
}
fn snapshot(root: &Path, record: Value, total: &mut usize) -> Result<Snapshot> {
    let mut files = Map::new();
    let mut identities = Map::new();
    let mut verification = Vec::new();
    let directory = root.join(record["directory"].as_str().unwrap());
    for (file, sha) in record["source_sha256"].as_object().unwrap() {
        let path = directory.join(file);
        let size = fs::symlink_metadata(&path)
            .map_err(|e| e.to_string())?
            .len();
        if size > SOURCE_LIMIT as u64 || size + *total as u64 > super::LIMIT as u64 {
            return Err("math_knowledge_accepted_source_too_large".into());
        }
        let bytes = io::bytes(&path, SOURCE_LIMIT)?;
        *total += bytes.len();
        if *total > super::LIMIT {
            return Err("math_knowledge_accepted_source_too_large".into());
        }
        if format!("{:x}", Sha256::digest(&bytes)) != sha.as_str().unwrap() {
            return Err("math_knowledge_accepted_source_changed".into());
        }
        identities.insert(file.clone(), json!({"sha256":sha,"bytes":bytes.len()}));
        if allowed(file) {
            files.insert(
                file.clone(),
                String::from_utf8(bytes)
                    .map_err(|_| "math_knowledge_accepted_source_invalid_utf8")?
                    .into(),
            );
        } else if file == "verification.json"
            && record["status"] == "local_verified_pending_official"
        {
            std::str::from_utf8(&bytes)
                .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
            verification = bytes;
        }
    }
    Ok(Snapshot {
        record,
        files,
        identities,
        verification,
    })
}
fn local_receipt(s: &Snapshot) -> Result<()> {
    let evidence = parse_bytes(
        &s.verification,
        "localEvidence",
        "math_knowledge_local_verification_invalid",
    )?;
    let p = &evidence["problem"];
    let r = &p["localOfficialReceipt"];
    let local = &s.record["local_verification"];
    let datetime = local["checked_at"].as_str().unwrap();
    let checked_at = ["%Y-%m-%dT%H:%M:%S%.fZ", "%Y-%m-%dT%H:%MZ"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(datetime, f).ok())
        .map(|v| v.and_utc().timestamp_millis());
    if p["problemId"] != s.record["problem_id"]
        || p["solverCommit"] != local["solver_commit"]
        || p["officialProjectionCommit"] != local["official_projection_commit"]
        || s.record
            .get("statement_revision")
            .is_some_and(|v| v != &p["statementRevision"])
        || r["problemId"] != s.record["problem_id"]
        || r["receiptId"] != local["receipt_id"]
        || r["targetCommit"] != local["official_projection_commit"]
        || r["officialBaselineCommit"] != local["official_baseline_commit"]
        || checked_at.is_none()
        || r["checkedAt"].as_i64() != checked_at
        || s.identities
            .get("Submission.lean")
            .and_then(|v| v.get("sha256"))
            != r.get("proofHash")
        || p["files"].as_object().unwrap().len() != s.files.len()
        || p["files"].as_object().unwrap().iter().any(|(file, id)| {
            s.files
                .get(file)
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
                || s.identities.get(file) != Some(id)
        })
    {
        return Err("math_knowledge_local_verification_mismatch".into());
    }
    Ok(())
}
struct Manifest {
    file: std::path::PathBuf,
    accepted: bool,
    digest: String,
    metadata: Value,
    snapshots: Vec<Snapshot>,
}
fn load(file: &str) -> Result<Manifest> {
    let file = io::absolute(Path::new(file))?;
    let accepted = match file.file_name().and_then(|f| f.to_str()) {
        Some("accepted.json") => true,
        Some("submitted.json") => false,
        _ => return Err("math_knowledge_accepted_manifest_invalid".into()),
    };
    io::canonical(&file)?;
    let bytes = io::bytes(&file, SOURCE_LIMIT)?;
    let records = parse_bytes(
        &bytes,
        "manifest",
        "math_knowledge_accepted_manifest_invalid",
    )?;
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let mut total = bytes.len();
    let root = file.parent().unwrap();
    let records = arr(&records);
    if records
        .iter()
        .any(|r| (r["status"] == "official_accepted") != accepted)
    {
        return Err("math_knowledge_accepted_manifest_status_mismatch".into());
    }
    for key in ["problem_id", "directory"] {
        let mut seen = HashSet::new();
        if records
            .iter()
            .any(|r| !seen.insert(r[key].as_str().unwrap()))
        {
            return Err("math_knowledge_accepted_duplicate_problem".into());
        }
    }
    // A forbidden path anywhere in the manifest rejects the whole import before opening the first source.
    for record in records {
        let dir = record["directory"].as_str().unwrap();
        if !safe(dir) {
            return Err("math_knowledge_accepted_forbidden_path".into());
        }
        let files = record["source_sha256"].as_object().unwrap();
        if !accepted && !files.contains_key("verification.json") {
            return Err("math_knowledge_local_verification_missing".into());
        }
        for name in files.keys() {
            if !safe(name)
                || !(allowed(name)
                    || matches!(
                        name.as_str(),
                        "README.md" | "verification.json" | "compatibility-verification.json"
                    ))
            {
                return Err("math_knowledge_accepted_forbidden_path".into());
            }
            io::canonical(&root.join(dir).join(name))?;
        }
    }
    let snapshots = records
        .iter()
        .map(|r| snapshot(root, r.clone(), &mut total))
        .collect::<Result<Vec<_>>>()?;
    if !accepted {
        for s in &snapshots {
            local_receipt(s)?;
        }
    }
    let manifest = json!({"file":file,"digest":digest,"bytes":bytes.len()});
    Ok(Manifest {
        file,
        accepted,
        digest,
        metadata: manifest,
        snapshots,
    })
}
fn declarations(
    files: &Map<String, Value>,
    mut visit: impl FnMut(&str, &str, &super::archive::Location) -> Result<()>,
) -> Result<()> {
    for (name, text) in files {
        if !name.strip_prefix("Submission").is_some_and(|rest| {
            rest.ends_with(".lean") && (!rest.contains('/') || rest.starts_with('/'))
        }) {
            continue;
        }
        let source = text.as_str().unwrap();
        let loc = Locations::new(source);
        for region in loc.entries.iter().filter(|e| e.kind == "theorem") {
            loc.find(&region.qualified_name)?;
            visit(name, source, region)?;
        }
    }
    Ok(())
}
pub(super) fn prepare_enrichment(file: &str, problem: &str) -> Result<Value> {
    let manifest = load(file)?;
    let mut selected = None;
    for snapshot in &manifest.snapshots {
        let project = manifest
            .file
            .parent()
            .unwrap()
            .join(snapshot.record["directory"].as_str().unwrap());
        let mut binding = if snapshot.record["problem_id"] == problem {
            Some(Binding::prepare(
                &project,
                &snapshot.record,
                &snapshot.identities,
            )?)
        } else {
            None
        };
        declarations(&snapshot.files, |name, source, region| {
            if let Some(binding) = &mut binding {
                binding.push(
                    &project,
                    &manifest.digest,
                    &region.qualified_name,
                    name,
                    &source[region.start..region.end],
                )?;
            }
            Ok(())
        })?;
        if let Some(binding) = binding {
            selected = Some(
                json!({"projectRoot":project,"binding":binding.details,"toolchain":binding.toolchain,"manifest":manifest.metadata}),
            );
        }
    }
    selected.ok_or_else(|| "math_knowledge_enrichment_problem_not_found".into())
}
pub(super) fn import(file: &str, enrichment: Option<&str>, builder: &mut Builder) -> Result<()> {
    let Manifest {
        file,
        accepted,
        digest,
        metadata: manifest,
        snapshots,
    } = load(file)?;
    let root = file.parent().unwrap();
    let sidecar = enrichment
        .map(|f| Sidecar::read(f, &manifest))
        .transpose()?;
    if sidecar.as_ref().is_some_and(|sidecar| {
        sidecar.records().iter().any(|r| {
            !snapshots
                .iter()
                .any(|s| s.record["problem_id"] == r["problemId"])
        })
    }) {
        return Err("math_knowledge_enrichment_problem_not_found".into());
    }
    for s in snapshots {
        let problem = s.record["problem_id"].as_str().unwrap();
        let retained = sidecar
            .as_ref()
            .and_then(|sidecar| sidecar.records().iter().find(|r| r["problemId"] == problem));
        let project = root.join(s.record["directory"].as_str().unwrap());
        let mut binding = retained
            .map(|_| Binding::prepare(&project, &s.record, &s.identities))
            .transpose()?;
        let before = builder.count;
        let archive_digest = digest_json(&s.record);
        let mut origin = json!({"kind":if accepted {"accepted-archive"} else {"local-verified-archive"},
            "problemId":problem,"source":file,"sourceDigest":digest,"sourceCommit":s.record["original_source_commit"],
            "archiveRecordDigest":archive_digest});
        let description = if accepted {
            origin["receiptIds"] = json!([]);
            origin["resultUrl"] = s.record["result_url"].clone();
            format!(
                "Historical declaration from the accepted submission {problem}; its recorded official result applies to the submission."
            )
        } else {
            let local = &s.record["local_verification"];
            origin["receiptIds"] = json!([local["receipt_id"]]);
            origin["checkedCommit"] = local["official_projection_commit"].clone();
            format!(
                "Historical declaration from locally verified submission {problem}; its official result remains pending."
            )
        };
        let mut context = None;
        declarations(&s.files, |name, source, region| {
            let context = context.get_or_insert_with(|| builder.context(&s.files));
            let header = &source[region.start..region.body];
            let ty = header
                .strip_suffix(":=")
                .unwrap_or(header)
                .trim_end_matches(whitespace);
            let mut details = json!({"name":region.qualified_name,"file":name,"type":ty,"typeKind":"source-header","kind":"lemma",
                    "description":description,"premises":[],"dependencies":{"statement":[],"proof":[],"tasks":[],"coverage":"unavailable"}});
            let declaration = &source[region.start..region.end];
            let mut origin = origin.clone();
            if let (Some(sidecar), Some(record), Some(binding)) = (&sidecar, retained, &mut binding)
            {
                binding.push(&project, &digest, &region.qualified_name, name, declaration)?;
                if let Some(root) = arr(&record["collection"]["roots"])
                    .iter()
                    .find(|r| r["name"] == region.qualified_name && r["file"] == name)
                {
                    sidecar.apply(record, root, &mut details, &mut origin);
                }
            }
            builder.add(details, context, declaration, &origin);
            Ok(())
        })?;
        if let (Some(binding), Some(record)) = (binding, retained) {
            let mut expected = record.clone();
            expected.as_object_mut().unwrap().shift_remove("collection");
            if binding.details != expected
                || binding.toolchain != record["collection"]["identity"]["toolchain"]
            {
                return Err(MISMATCH.into());
            }
        }
        if builder.count == before {
            builder.skipped.push(
                json!({"source":file,"name":problem,"reason":"no-submission-theorem-declarations"}),
            );
        }
    }
    Ok(())
}
