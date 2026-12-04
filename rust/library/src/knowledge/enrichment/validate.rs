//! Authenticate frozen advisory collection without launching a Lean process.
use super::{
    identity, query,
    reports::{self, ARTIFACT},
};
use crate::{
    catalog::hash,
    knowledge::{
        LIMIT, Result,
        archive::{allowed, arr, digest_json},
        schema,
    },
    terms::re,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use theoremos_lean::configuration::FILES;

const MISMATCH: &str = "math_knowledge_enrichment_mismatch";
fn s<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or_default()
}
fn unique(items: &[Value], key: &str) -> bool {
    let mut seen = HashSet::new();
    items.iter().all(|v| seen.insert(s(v, key)))
}
fn absolute(file: &str) -> bool {
    file == "/"
        || file
            .strip_prefix('/')
            .is_some_and(|rest| rest.split('/').all(|p| !matches!(p, "" | "." | "..")))
}
fn configurations(value: &Value) -> bool {
    let files = arr(value);
    files.len() == FILES.len()
        && FILES.iter().all(|file| {
            files.iter().any(|item| {
                item["file"] == *file
                    && (!item["digest"].is_null() || item["bytes"].as_f64() == Some(0.))
            })
        })
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
type Artifacts<'a> = HashMap<&'a str, (&'a Value, Vec<u8>)>;
fn artifacts(value: &Value) -> Result<Artifacts<'_>> {
    let mut embedded = HashMap::new();
    let mut total = 0;
    for item in arr(&value["artifacts"]) {
        let path = s(item, "path");
        if !re!(r"^\.lake/knowledge-enrichment/[^/]+/.+").is_match(path) {
            return Err(MISMATCH.into());
        }
        let bytes = STANDARD
            .decode(s(item, "contentsBase64"))
            .map_err(|_| ARTIFACT)?;
        total += bytes.len();
        if total > LIMIT
            || item["bytes"].as_f64() != Some(bytes.len() as f64)
            || item["digest"] != format!("{:x}", Sha256::digest(&bytes))
        {
            return Err(ARTIFACT.into());
        }
        embedded.insert(path, (item, bytes));
    }
    Ok(embedded)
}

pub fn validate(value: &Value) -> Result<Value> {
    let result = schema::parse_root("enrichment", value)
        .ok_or("math_knowledge_enrichment_schema_invalid")?;
    let mut payload = result.clone();
    let digest = payload
        .as_object_mut()
        .unwrap()
        .shift_remove("digest")
        .unwrap();
    if digest != digest_json(&payload) {
        return Err("math_knowledge_enrichment_changed".into());
    }
    let records = arr(&result["records"]);
    if !absolute(s(&result["manifest"], "file"))
        || !unique(records, "problemId")
        || !unique(records, "directory")
        || !unique(arr(&result["artifacts"]), "path")
    {
        return Err(MISMATCH.into());
    }
    let embedded = artifacts(&result)?;
    let mut referenced = HashSet::new();
    for record in records {
        inspect_record(
            record,
            s(&result["manifest"], "digest"),
            &embedded,
            &mut referenced,
        )?;
    }
    if referenced.len() != embedded.len() {
        return Err(MISMATCH.into());
    }
    Ok(result)
}
fn inspect_record(
    record: &Value,
    manifest: &str,
    embedded: &Artifacts<'_>,
    referenced: &mut HashSet<String>,
) -> Result<()> {
    let files = arr(&record["files"]);
    let declared = arr(&record["roots"]);
    let mut names = HashSet::new();
    if !unique(files, "file")
        || !configurations(&record["configuration"])
        || !unique(declared, "id")
        || !declared
            .iter()
            .all(|r| names.insert((s(r, "file"), s(r, "name"))))
    {
        return Err(MISMATCH.into());
    }
    let collection = &record["collection"];
    let environment = &collection["identity"];
    let version = s(&environment["collector"], "version");
    if environment["collector"] != identity(version)? {
        return Err("math_knowledge_enrichment_collector_changed".into());
    }
    let mut expected: Vec<_> = files
        .iter()
        .filter(|r| {
            let f = s(r, "file");
            allowed(f) && f.ends_with(".lean") && f != "lakefile.lean"
        })
        .collect();
    expected.sort_by(|a, b| s(a, "file").encode_utf16().cmp(s(b, "file").encode_utf16()));
    let sources = &environment["sources"];
    let config = &environment["configuration"];
    if !unique(arr(&collection["roots"]), "id")
        || *sources != json!(expected)
        || config != &record["configuration"]
        || environment["sourceDigest"]
            != digest_json(&json!({"sources":sources,"configuration":config}))
        || !unique(arr(&environment["tools"]), "command")
        || arr(&environment["tools"])
            .iter()
            .any(|t| !absolute(s(t, "file")))
    {
        return Err(MISMATCH.into());
    }
    if environment.get("executionConfiguration").is_some()
        != environment.get("executionSourceDigest").is_some()
    {
        return Err(MISMATCH.into());
    }
    if let Some(config) = environment.get("executionConfiguration")
        && (!configurations(config)
            || environment["executionSourceDigest"]
                != digest_json(&json!({"sources":sources,"configuration":config})))
    {
        return Err(MISMATCH.into());
    }
    let by_file = files
        .iter()
        .map(|f| (s(f, "file"), &f["digest"]))
        .collect::<HashMap<_, _>>();
    let sources = expected
        .iter()
        .map(|f| (s(f, "file"), &f["digest"]))
        .collect::<HashMap<_, _>>();
    let roots = declared
        .iter()
        .enumerate()
        .map(|(i, r)| (s(r, "id"), (i, r)))
        .collect::<HashMap<_, _>>();
    for root in declared {
        let mut payload = root.clone();
        payload.as_object_mut().unwrap().shift_remove("id");
        payload["manifestDigest"] = json!(manifest);
        payload["recordDigest"] = record["recordDigest"].clone();
        payload["sourceCommit"] = record["sourceCommit"].clone();
        let modules = arr(&root["modules"]);
        if root["id"] != digest_json(&payload)
            || by_file.get(s(root, "file")).copied() != Some(&root["sourceDigest"])
            || !unique(modules, "file")
            || !modules.iter().any(|m| m["file"] == root["file"])
            || modules.iter().any(|m| !sources.contains_key(s(m, "file")))
        {
            return Err(MISMATCH.into());
        }
    }
    for item in arr(&collection["roots"]) {
        let bound = if version.ends_with("-v1") {
            24000
        } else if version.ends_with("-v2") {
            256000
        } else {
            2000000
        };
        if s(item, "fullType").len() > bound {
            return Err("math_knowledge_enrichment_type_export_invalid".into());
        }
        let &(index, declared) = roots.get(s(item, "id")).ok_or(MISMATCH)?;
        if ["name", "file"].iter().any(|k| item[k] != declared[k])
            || ["sourceDigest", "declarationDigest"]
                .iter()
                .any(|k| item.get(k).is_some_and(|v| *v != declared[k]))
            || !unique(arr(&item["artifacts"]), "kind")
            || (item["status"] != "collected"
                && ["fullType", "universes", "statementContext", "references"]
                    .iter()
                    .any(|k| item.get(k).is_some()))
        {
            return Err(MISMATCH.into());
        }
        for refs in [&item["references"], &item["statementContext"]["references"]] {
            if ["statement", "proof"]
                .iter()
                .flat_map(|k| arr(&refs[k]))
                .any(|r| !allowed(s(r, "file")) || !by_file.contains_key(s(r, "file")))
            {
                return Err(MISMATCH.into());
            }
        }
        let mut retained = HashMap::new();
        for artifact in arr(&item["artifacts"]) {
            let path = s(artifact, "path");
            let (contents, bytes) = embedded.get(path).ok_or(MISMATCH)?;
            if contents["digest"] != artifact["digest"] || contents["bytes"] != artifact["bytes"] {
                return Err(MISMATCH.into());
            }
            referenced.insert(path.to_owned());
            retained.insert(s(artifact, "kind"), bytes.as_slice());
        }
        let query = query(declared, arr(&declared["modules"]), index, version)?;
        inspect_retained(item, declared, &query, environment, &sources, &retained)?;
    }
    Ok(())
}
fn inspect_retained(
    item: &Value,
    declared: &Value,
    query: &Value,
    environment: &Value,
    sources: &HashMap<&str, &Value>,
    retained: &HashMap<&str, &[u8]>,
) -> Result<()> {
    let text = |kind: &str| -> Result<Option<&str>> {
        retained
            .get(kind)
            .map(|b| {
                std::str::from_utf8(b)
                    .map(|s| s.strip_prefix('\u{feff}').unwrap_or(s))
                    .map_err(|_| String::from(ARTIFACT))
            })
            .transpose()
    };
    if text("query")?.is_some_and(|t| query["source"] != t) {
        return Err(ARTIFACT.into());
    }
    if let Some(sha) = item.get("queryDigest")
        && !arr(&item["artifacts"])
            .iter()
            .any(|a| a["kind"] == "query" && a.get("digest") == Some(sha))
    {
        return Err(MISMATCH.into());
    }
    if let Some(t) = text("full-type")? {
        let exported: Value = serde_json::from_str(t).map_err(|_| ARTIFACT)?;
        let mut expected = json!({"name":item["name"],"typeComplete":true});
        for key in ["fullType", "universes"] {
            if let Some(v) = item.get(key) {
                expected[key] = v.clone()
            }
        }
        if exported != expected {
            return Err(ARTIFACT.into());
        }
    }
    let version = s(&environment["collector"], "version");
    let mut omissions = if let Some(t) = text("statement-context")? {
        reports::context(t, item, version)?
    } else if item.get("statementContext").is_none() {
        vec![]
    } else {
        return Err(ARTIFACT.into());
    };
    let diagnostics = text("diagnostics")?
        .map(serde_json::from_str::<Value>)
        .transpose()
        .map_err(|_| ARTIFACT)?
        .filter(truthy);
    if let Some(d) = &diagnostics {
        if !d.is_object() {
            return Err(ARTIFACT.into());
        }
        let config = environment
            .get("executionConfiguration")
            .unwrap_or(&environment["configuration"]);
        let config_digests = FILES
            .iter()
            .map(|file| {
                arr(config)
                    .iter()
                    .find(|c| c["file"] == *file)
                    .and_then(|c| c["digest"].as_str())
                    .unwrap_or("")
            })
            .collect::<Vec<_>>();
        let mut inputs = arr(&declared["modules"])
            .iter()
            .map(|m| json!([m["file"], sources[s(m, "file")]]))
            .collect::<Vec<_>>();
        inputs.push(json!([query["queryFile"], hash(s(query, "source"))]));
        if d.get("sourceDigest")
            .is_some_and(|sha| *sha != hash(&json!([config_digests, inputs]).to_string()))
            || (environment.get("environmentDigest").is_some()
                && d.get("environmentDigest")
                    .is_some_and(|sha| Some(sha) != environment.get("environmentDigest")))
        {
            return Err(ARTIFACT.into());
        }
    }
    if item["status"] == "collected" {
        if diagnostics.as_ref().is_some_and(|d| {
            d["exitCode"].as_f64() != Some(0.) || truthy(&d["timedOut"]) || truthy(&d["aborted"])
        }) {
            return Err(ARTIFACT.into());
        }
        let stdout = diagnostics.as_ref().and_then(|d| d["stdout"].as_str());
        let report = reports::references(
            stdout.unwrap_or(""),
            s(query, "referenceMarker"),
            declared,
            version,
        );
        if let Err(reason) = report {
            omissions.push(json!("proof-and-statement-references-unavailable"));
            if !version.ends_with("-v1") {
                omissions.push(json!(format!("proof-and-statement-references:{reason}")))
            }
        }
        if report.ok().as_ref() != item.get("references") || item["omissions"] != json!(omissions) {
            return Err(ARTIFACT.into());
        }
    }
    Ok(())
}
