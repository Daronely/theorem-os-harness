use super::{Files, Result, check, path_name, text};
use crate::{catalog, host_release::json};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn items<'a>(v: &'a Value, reason: &str) -> Result<&'a [Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("huggingmath_bundle_{reason}"))
}
fn trimmed(s: &str) -> &str {
    s.trim_matches(theoremos_lean::declarations::whitespace)
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) static PROVIDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-z0-9][a-z0-9.-]{0,63}$").unwrap());
pub(super) static EXTERNAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[A-Za-z0-9][A-Za-z0-9._:-]{0,127}$").unwrap());
static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-z0-9][a-z0-9_-]{0,31}$").unwrap());
static TARGET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z_À-῿][A-Za-z0-9_'!?À-῿]*(?:\.[A-Za-z_À-῿][A-Za-z0-9_'!?À-῿]*)*$").unwrap()
});

pub(super) fn json_document(raw: &[u8]) -> Result<Value> {
    // JSON integers must be safe even if a JS runtime would round them on input.
    let value = json::parse(text(raw)?.as_bytes())?;
    let mut stack = vec![&value];
    while let Some(item) = stack.pop() {
        match item {
            Value::Number(n) if n.is_f64() => check(false, "non_integer_number")?,
            Value::Number(n) => check(
                n.as_i64()
                    .is_some_and(|n| n.unsigned_abs() <= 9_007_199_254_740_991),
                "unrepresentable_integer",
            )?,
            Value::Object(m) => stack.extend(m.values()),
            Value::Array(v) => stack.extend(v),
            _ => {}
        }
    }
    Ok(value)
}
struct Attachments<'a> {
    files: &'a Files,
    listed: HashMap<&'a str, &'a Value>,
}
impl<'a> Attachments<'a> {
    fn read(files: &'a Files, manifest: &'a Value) -> Result<Self> {
        let mut listed = HashMap::new();
        let entries = items(&manifest["files"], "invalid_files")?;
        check(entries.len() <= super::MAX_FILES, "invalid_files")?;
        for f in entries {
            let name = string(&f["path"]);
            path_name(name)?;
            check(
                name != "manifest.json"
                    && !listed.contains_key(name)
                    && catalog::digest(string(&f["sha256"]))
                    && f["bytes"].is_u64()
                    && matches!(
                        string(&f["role"]),
                        "statement"
                            | "formalization"
                            | "proof"
                            | "support"
                            | "environment"
                            | "explanation"
                            | "external_verification"
                            | "provenance"
                            | "license"
                    ),
                "invalid_file_entry",
            )?;
            let bytes = files.get(name);
            check(
                bytes.is_some_and(|b| {
                    Some(b.len() as u64) == f["bytes"].as_u64() && digest(b) == f["sha256"]
                }),
                format!("file_changed:{name}"),
            )?;
            text(bytes.unwrap())?;
            listed.insert(name, f);
        }
        check(listed.len() + 1 == files.len(), "unlisted_files")?;
        Ok(Self { files, listed })
    }
    fn reference(&self, name: &Value, role: &str) -> Result<&str> {
        let name = string(name);
        check(
            self.listed.get(name).is_some_and(|f| f["role"] == role),
            format!("reference_role:{name}"),
        )?;
        text(&self.files[name])
    }
    fn support(&self, v: &Value) -> Result<()> {
        if !v.is_null() {
            for file in items(v, "invalid_support")? {
                self.reference(file, "support")?;
            }
        }
        Ok(())
    }
}
fn object(v: &Value) -> Result<&Value> {
    check(v.is_object(), "expected_object")?;
    Ok(v)
}
fn metadata(manifest: &Value, files: &Attachments) -> Result<()> {
    let p = object(&manifest["problem"])?;
    let title = string(&p["title"]);
    check(
        !trimmed(title).is_empty()
            && trimmed(title).chars().count() <= 200
            && !title.contains('\n')
            && p["language"].is_string()
            && !trimmed(string(&p["sources"])).is_empty()
            && matches!(
                string(&p["statement_review"]),
                "unreviewed_draft" | "reviewed"
            ),
        "invalid_problem",
    )?;
    check(
        trimmed(
            &files
                .reference(&p["statement"], "statement")?
                .replace("\r\n", "\n"),
        )
        .len()
            <= 64 << 10,
        "statement_projection_too_large",
    )?;
    let forms = items(&manifest["formalizations"], "object_limit")?;
    let proofs = items(&manifest["proofs"], "object_limit")?;
    check(
        (1..=8).contains(&forms.len()) && proofs.len() <= 8,
        "object_limit",
    )?;
    let mut targets_by_form = HashMap::new();
    let mut proofs_by_key = HashMap::new();
    for f in forms {
        let key = string(&f["key"]);
        let targets = items(&f["targets"], "invalid_formalization")?;
        let names: HashSet<_> = targets.iter().map(string).collect();
        check(
            KEY.is_match(key)
                && !targets_by_form.contains_key(key)
                && !names.is_empty()
                && names.len() == targets.len()
                && f["note"].is_string(),
            "invalid_formalization",
        )?;
        let source = files.reference(&f["entry"], "formalization")?;
        check(
            source.replace("\r\n", "\n").len() <= 256 << 10,
            "lean_projection_too_large",
        )?;
        for name in &names {
            check(
                TARGET.is_match(name) && source.contains(name.rsplit('.').next().unwrap()),
                "invalid_target",
            )?
        }
        files.support(&f["context"])?;
        targets_by_form.insert(key, names);
    }
    for p in proofs {
        let key = string(&p["key"]);
        check(
            KEY.is_match(key)
                && !proofs_by_key.contains_key(key)
                && targets_by_form.contains_key(string(&p["formalization"]))
                && p["summary"]
                    .as_str()
                    .is_some_and(|s| s.chars().count() <= 300)
                && !trimmed(string(&p["attribution"])).is_empty(),
            "invalid_proof",
        )?;
        check(
            files
                .reference(&p["entry"], "proof")?
                .replace("\r\n", "\n")
                .len()
                <= 256 << 10,
            "lean_projection_too_large",
        )?;
        files.support(&p["support"])?;
        proofs_by_key.insert(key, p);
    }
    let environment = object(&manifest["environment"])?;
    check(environment["complete"].is_boolean(), "invalid_environment")?;
    for file in items(&environment["files"], "invalid_environment")? {
        files.reference(file, "environment")?;
    }
    for r in items(
        &manifest["external_verification"],
        "invalid_external_evidence",
    )? {
        files.reference(&r["file"], "external_verification")?;
        let p = proofs_by_key
            .get(string(&r["proof"]))
            .ok_or("huggingmath_bundle_external_evidence_binding")?;
        let binds = &r["binds"];
        let targets = items(&binds["targets"], "external_evidence_binding")?;
        check(
            binds["proof_sha256"] == files.listed[string(&p["entry"])]["sha256"]
                && !targets.is_empty()
                && targets
                    .iter()
                    .all(|v| targets_by_form[string(&p["formalization"])].contains(string(v)))
                && r["reported_status"].is_string()
                && r["note"].is_string(),
            "external_evidence_binding",
        )?;
    }
    let mut covered = HashSet::new();
    for r in items(&manifest["rights"], "invalid_rights")? {
        check(
            matches!(string(&r["status"]), "declared" | "restricted" | "unknown")
                && r["license"].is_string()
                && r["notice"].is_string()
                && (r["status"] != "declared" || !trimmed(string(&r["license"])).is_empty()),
            "invalid_rights",
        )?;
        for name in items(&r["files"], "invalid_rights")?.iter().map(string) {
            check(
                files.listed.contains_key(name) && covered.insert(name),
                "rights_coverage",
            )?
        }
    }
    check(covered.len() == files.listed.len(), "rights_coverage")
}
pub(super) fn validate(files: &Files) -> Result<String> {
    let raw = files
        .get("manifest.json")
        .ok_or("huggingmath_bundle_manifest_missing_or_large")?;
    check(
        raw.len() <= super::limit("manifest.json"),
        "manifest_missing_or_large",
    )?;
    check(
        files.len() <= super::MAX_FILES + 1
            && files.values().map(Vec::len).sum::<usize>() <= super::MAX_TOTAL,
        "bundle_too_large",
    )?;
    let manifest = json_document(raw)?;
    object(&manifest)?;
    check(
        manifest["schema"] == "hm-problem-bundle/0",
        "unsupported_schema",
    )?;
    check(
        PROVIDER.is_match(string(&manifest["provider"]))
            && EXTERNAL.is_match(string(&manifest["external_id"]))
            && object(&manifest["export"])?["revision"].is_string()
            && manifest["historical"].is_boolean(),
        "invalid_identity",
    )?;
    let attachments = Attachments::read(files, &manifest)?;
    metadata(&manifest, &attachments)?;
    Ok(digest(catalog::canonical(manifest).as_bytes()))
}
