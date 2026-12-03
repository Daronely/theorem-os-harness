//! Reconstruct the inspector program and authenticate its frozen diagnostics and context export.
use super::{Result, array, text};
use crate::{author::pack, catalog::hash};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};
use theoremos_lean::configuration::{FILES, canonical_json};

const INVALID: &str = "formalization_compilation_evidence_invalid";
const EXPORT: &str = ".lake/formalization-context.json";
pub(super) static QUERIES: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("queries.json")).unwrap());
static ENVIRONMENTS: LazyLock<Vec<Value>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../lean_task/environments.json")).unwrap());

pub(super) fn environment(request: &Value) -> Result<&'static Value> {
    ENVIRONMENTS
        .iter()
        .find(|env| {
            env["id"] == request["environment"]
                && env["dependencyDigest"] == request["environmentDigest"]
        })
        .ok_or_else(|| "formalization_evidence_input_mismatch".into())
}
pub(super) fn active_mathlib() -> &'static Value {
    ENVIRONMENTS
        .iter()
        .find(|env| env["id"] == "mathlib")
        .unwrap()
}
fn is_digest(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    })
}
fn query(request: &Value, targets: &[Value]) -> Result<String> {
    let protocol = request["contextProtocol"].as_str().unwrap_or(
        if request["schema"] == "theorem-os.formalization-request.v3" {
            "detailed"
        } else {
            "legacy"
        },
    );
    authoring_query(protocol, targets)
}
pub(super) fn authoring_query(protocol: &str, targets: &[Value]) -> Result<String> {
    let marker = QUERIES["marker"].as_str().unwrap();
    let mut lines = Vec::new();
    let template = QUERIES["programs"][protocol]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|i| {
            QUERIES["texts"][i.as_u64().unwrap() as usize]
                .as_str()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let start = template
        .iter()
        .position(|line| line.contains(marker))
        .unwrap();
    let end = start
        + template[start..]
            .iter()
            .take_while(|line| line.contains(marker))
            .count();
    lines.extend(template[..start].iter().map(|s| s.to_string()));
    for target in targets {
        let name = target["name"].as_str().ok_or(INVALID)?;
        for line in &template[start..end] {
            lines.push(line.replace(&format!("\"{marker}\""), &json!(name).to_string()))
        }
    }
    lines.extend(template[end..].iter().map(|s| s.to_string()));
    Ok(lines.join("\n"))
}
fn expected_sources(e: &Value, targets: &[Value], diag: &Value) -> Result<HashMap<String, String>> {
    let source = e["candidate"]["source"].as_str().ok_or(INVALID)?;
    let config = e["request"].get("library");
    let modules = pack::imports(source)?
        .into_iter()
        .map(|name| name.replace(['«', '»'], ""))
        .filter(|name| name.starts_with("Submission.Library."))
        .map(|name| format!("{}.lean", name.replace('.', "/")))
        .collect::<Vec<_>>();
    let mut expected = HashMap::from([
        ("Formalization.lean".to_string(), hash(source)),
        (
            "FormalizationContext.lean".to_string(),
            hash(&query(&e["request"], targets)?),
        ),
    ]);
    if let Some(value) = diag.get("libraryPack") {
        let config = config.ok_or("formalization_library_not_configured")?;
        let pack: pack::Pack = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
        pack::validate(&pack)?;
        let frozen: HashMap<_, _> = array(&config["modules"])?
            .iter()
            .map(|m| (text(&m["file"]), &m["digest"]))
            .collect();
        if pack.requires.as_ref().is_some_and(|rs| !rs.is_empty()) {
            return Err("formalization_library_source_changed".into());
        }
        for item in pack.modules {
            let digest = hash(&item.source);
            if frozen.get(item.file.as_str()).and_then(|v| v.as_str()) != Some(&digest) {
                return Err("formalization_library_source_changed".into());
            }
            expected.insert(item.file, digest);
        }
        if modules.iter().any(|name| !expected.contains_key(name)) {
            return Err("formalization_library_source_changed".into());
        }
    } else if config.is_some() && !modules.is_empty() {
        return Err("formalization_library_pack_missing".into());
    }
    Ok(expected)
}
fn checked_configuration(
    request: &Value,
    environment: &Value,
    latest: &Value,
) -> Result<Vec<String>> {
    let config = latest["configuration"]
        .as_array()
        .filter(|c| c.len() == FILES.len())
        .ok_or(INVALID)?;
    let mut digests = Vec::new();
    for (item, &file) in config.iter().zip(FILES) {
        if item["file"] != file
            || item.get("digest").is_none()
            || !(if file == ".lake/package-overrides.json" && request["environment"] == "mathlib" {
                is_digest(&item["digest"])
            } else {
                item["digest"] == environment["files"][file]
            })
        {
            return Err(INVALID.into());
        }
        digests.push(text(&item["digest"]).to_owned());
    }
    Ok(digests)
}
fn process_record(record: &Value, diag: &Value, expected_schema: &str) -> bool {
    record["schema"] == expected_schema
        && record["authority"] == "advisory-lean-process"
        && record["exitCode"].as_f64() == Some(0.)
        && record["timedOut"] == false
        && record["aborted"] == false
        && ["environmentDigest", "sourceDigest", "toolIdentity"]
            .iter()
            .all(|&key| record.get(key).is_some() && record[key] == diag[key])
}
pub(super) fn check(e: &Value) -> Result<Value> {
    let env = environment(&e["request"])?;
    let targets = e["targets"].as_array().ok_or(INVALID)?;
    let diag = &e["compilation"]["diagnostics"];
    let latest = &diag["latest"];
    if !is_digest(&diag["toolIdentity"])
        || !process_record(latest, diag, "theoremos.lean-diagnostics-latest.v1")
        || diag["environmentDigest"] != e["compilation"]["environmentDigest"]
    {
        return Err(INVALID.into());
    }
    let config = checked_configuration(&e["request"], env, latest)?;
    let mut expected = expected_sources(e, targets, diag)?;
    let sources = latest["sourceFiles"].as_array().ok_or(INVALID)?;
    let mut pairs = Vec::new();
    for s in sources {
        if expected.remove(text(&s["file"])).as_deref() != s["digest"].as_str()
            || !is_digest(&s["digest"])
        {
            return Err(INVALID.into());
        }
        pairs.push(json!([s["file"], s["digest"]]));
    }
    if !expected.is_empty() || diag["sourceDigest"] != hash(&json!([config, pairs]).to_string()) {
        return Err(INVALID.into());
    }
    let records = diag["artifactRecords"].as_array().ok_or(INVALID)?;
    let refs = diag["diagnosticArtifacts"].as_array().ok_or(INVALID)?;
    if records.is_empty() || records.len() != refs.len() {
        return Err(INVALID.into());
    }
    let mut seen = HashSet::new();
    for r in records {
        let raw = r["text"].as_str().ok_or(INVALID)?;
        if r["digest"] != hash(raw) || !seen.insert(text(&r["digest"])) {
            return Err(INVALID.into());
        }
        let reference = refs
            .iter()
            .find(|item| item["digest"] == r["digest"])
            .ok_or(INVALID)?;
        let data: Value = serde_json::from_str(raw).map_err(|_| INVALID)?;
        if !process_record(&data, diag, "theoremos.lean-diagnostics.v1")
            || data["sourceCurrent"] != true
            || data["captureComplete"] != true
            || reference["captureComplete"] != true
            || reference["sourceDigest"] != diag["sourceDigest"]
            || reference["environmentDigest"] != diag["environmentDigest"]
            || canonical_json(&data["sourceFiles"]) != canonical_json(&latest["sourceFiles"])
            || ["stdout", "stderr"].iter().any(|&key| {
                data[key]
                    .as_str()
                    .is_none_or(|s| data[format!("{key}Sha256")] != hash(s))
            })
        {
            return Err(INVALID.into());
        }
    }
    let export = &diag["contextExport"];
    let raw = export["text"].as_str().ok_or(INVALID)?;
    if export["path"] != EXPORT || export["digest"] != hash(raw) {
        return Err(INVALID.into());
    }
    if raw.len() > 4_000_000 {
        return Err("math_statement_elaboration_invalid".into());
    }
    super::archive_json::read(raw, Ok).map_err(|_| "math_statement_elaboration_invalid".into())
}
