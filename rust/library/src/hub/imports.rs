//! Persist the exact server/batch/plan/retry tuple and verify every returned private mapping.
use super::{Result, client::Client, sources::string};
use crate::{catalog, io};
use serde_json::{Value, json};
use std::{
    fs::{DirBuilder, File},
    io::{Read, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};
use tempfile::NamedTempFile;
use theoremos_lean::configuration::canonical_json;
fn fail(reason: &str) -> String {
    format!("huggingmath_import_{reason}")
}
fn require(ok: bool, reason: &str) -> Result<()> {
    if ok { Ok(()) } else { Err(fail(reason)) }
}
fn id(value: &Value) -> bool {
    let s = string(value);
    (1..=256).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn retry(value: &Value) -> bool {
    let s = string(value);
    (8..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}
fn encoded(s: &str) -> String {
    s.replace(':', "%3A")
}
fn random_id() -> Result<String> {
    let mut b = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| e.to_string())?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let hex = b.map(|x| format!("{x:02x}")).join("");
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
fn write(file: &Path, data: &Value, new: bool) -> Result<()> {
    let parent = file.parent().ok_or("invalid output path")?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(parent)
        .map_err(|e| e.to_string())?;
    io::canonical(file)?;
    let mut tmp = NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let content = if new {
        serde_json::to_string_pretty(data).map_err(|e| e.to_string())? + "\n"
    } else {
        canonical_json(data)
    };
    tmp.write_all(content.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    if new {
        tmp.persist_noclobber(file)
    } else {
        tmp.persist(file)
    }
    .map_err(|e| e.to_string())?;
    File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
pub(super) fn login(url: &str, user: &str, password_var: &str, profile: &Path) -> Result<Value> {
    let file = io::resolve(profile)?;
    if file.exists() {
        return Err("huggingmath_profile_exists".into());
    }
    if !password_var
        .as_bytes()
        .first()
        .is_some_and(|v| v.is_ascii_alphabetic() || *v == b'_')
        || !password_var
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("--password-env must name an environment variable".into());
    }
    let password = std::env::var(password_var)
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or("huggingmath_password_environment_missing")?;
    let client = Client::login(url, user, &password)?;
    write(&file, &client.profile(), true)?;
    Ok(json!({"profile":file,"server":client.server(),"authenticated":true}))
}
fn file_entries(v: &Value) -> Result<Vec<Value>> {
    let list = v.as_array().ok_or_else(|| fail("invalid_files"))?;
    list.iter()
        .map(|f| {
            require(
                f["path"].is_string()
                    && f["role"].is_string()
                    && catalog::digest(string(&f["sha256"]))
                    && f["bytes"]
                        .as_f64()
                        .is_some_and(|n| n >= 0. && n.fract() == 0.),
                "invalid_files",
            )?;
            Ok(json!({"path":f["path"],"sha256":f["sha256"],"bytes":f["bytes"],"role":f["role"]}))
        })
        .collect()
}
pub(super) fn preview(
    bundle: &Path,
    profile: &Path,
    owner: Option<&str>,
    output: &Path,
) -> Result<Value> {
    let output = io::resolve(output)?;
    require(!output.exists(), "output_exists")?;
    let (manifest, zip, digest) = super::preview_bundle(bundle)?;
    let files = file_entries(&manifest["files"])?;
    let mut client = Client::open(profile)?;
    let boundary = format!("theoremos-{}", random_id()?);
    let mut body=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"bundle\"; filename=\"bundle.zip\"\r\nContent-Type: application/zip\r\n\r\n").into_bytes();
    body.extend(zip);
    body.extend_from_slice(b"\r\n");
    if let Some(owner) = owner {
        let part = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"owner\"\r\n\r\n{owner}\r\n"
        );
        body.extend_from_slice(part.as_bytes())
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let report = client.json(
        "/api/imports/preview",
        Some((&format!("multipart/form-data; boundary={boundary}"), &body)),
    )?;
    require(
        report["batch_id"].as_str().is_some_and(|s| !s.is_empty())
            && catalog::digest(string(&report["plan_digest"]))
            && report["owner"].is_string()
            && report["plan"].is_object()
            && report["bundle_digest"] == digest
            && report["provider"] == manifest["provider"]
            && report["external_id"] == manifest["external_id"]
            && owner.is_none_or(|s| s.is_empty() || report["owner"] == s),
        "preview_binding_mismatch",
    )?;
    let journal = json!({"schema":"theorem-os.huggingmath-import.v1","server":client.server(),"batchId":report["batch_id"],"bundleDigest":digest,"planDigest":report["plan_digest"],"idempotencyKey":random_id()?,"provider":manifest["provider"],"externalId":manifest["external_id"],"owner":report["owner"],"files":files,"preview":report});
    write(&output, &journal, true)?;
    Ok(
        json!({"importFile":output,"batchId":journal["batchId"],"bundleDigest":digest,"planDigest":journal["planDigest"],"plan":report["plan"]}),
    )
}
fn journal(file: &Path) -> Result<Value> {
    let mut v: Value =
        serde_json::from_str(&io::text(file, 32 << 20)?).map_err(|_| fail("invalid_journal"))?;
    require(
        v["schema"] == "theorem-os.huggingmath-import.v1"
            && v.as_object().is_some_and(|m| {
                m.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "schema"
                            | "server"
                            | "batchId"
                            | "bundleDigest"
                            | "planDigest"
                            | "idempotencyKey"
                            | "provider"
                            | "externalId"
                            | "owner"
                            | "files"
                            | "preview"
                            | "result"
                            | "record"
                    )
                })
            })
            && v["server"]
                .as_str()
                .and_then(|u| url::Url::parse(u).ok())
                .is_some()
            && v["batchId"].as_str().is_some_and(|s| !s.is_empty())
            && catalog::digest(string(&v["bundleDigest"]))
            && catalog::digest(string(&v["planDigest"]))
            && retry(&v["idempotencyKey"])
            && ["provider", "externalId", "owner"]
                .iter()
                .all(|k| v[k].is_string())
            && v["preview"].is_object()
            && ["result", "record"]
                .iter()
                .all(|k| v.get(k).is_none_or(Value::is_object)),
        "invalid_journal",
    )?;
    v["files"] = file_entries(&v["files"])?.into();
    Ok(v)
}
fn bind(j: &Value, r: &Value) -> Result<()> {
    require(
        r["record_id"].is_string()
            && r["record_id"] == j["result"]["record_id"]
            && r["bundle_digest"] == j["bundleDigest"]
            && r["problem"].is_string()
            && r["problem"] == j["result"]["problem"]
            && r["provider"] == j["provider"]
            && r["external_id"] == j["externalId"]
            && r["owner"] == j["owner"],
        "record_binding_mismatch",
    )?;
    let keys = |files: &Value| -> Result<Vec<String>> {
        let mut keys = file_entries(files)?
            .iter()
            .map(canonical_json)
            .collect::<Vec<_>>();
        keys.sort();
        Ok(keys)
    };
    require(
        keys(&r["files"])? == keys(&j["files"])?,
        "record_files_changed",
    )
}
pub(super) fn reconcile(file: &Path, profile: &Path, apply: bool) -> Result<Value> {
    let file = io::resolve(file)?;
    let mut j = journal(&file)?;
    let mut client = Client::open(profile)?;
    require(j["server"] == client.server(), "server_changed")?;
    if apply || !j["result"].is_object() {
        if !id(&j["batchId"]) {
            return Err(if apply {
                "huggingmath_apply_identity_invalid"
            } else {
                "huggingmath_batch_id_invalid"
            }
            .into());
        }
        let path = format!("/api/imports/{}", encoded(string(&j["batchId"])));
        if apply {
            let body = json!({"plan_digest":j["planDigest"],"idempotency_key":j["idempotencyKey"]})
                .to_string();
            let result = client.json(
                &format!("{path}/apply"),
                Some(("application/json", body.as_bytes())),
            )?;
            require(
                matches!(string(&result["outcome"]), "create" | "update" | "noop")
                    && result["replayed"].is_boolean()
                    && ["record_id", "problem"]
                        .iter()
                        .all(|k| result[k].as_str().is_some_and(|s| !s.is_empty())),
                "invalid_apply_response",
            )?;
            require(
                !j["result"].is_object()
                    || (j["result"]["record_id"] == result["record_id"]
                        && j["result"]["problem"] == result["problem"]),
                "apply_mapping_changed",
            )?;
            j["result"] = result;
            write(&file, &j, false)?;
        } else {
            let batch = client.json(&path, None)?;
            require(
                batch["bundle_digest"] == j["bundleDigest"]
                    && batch["plan_digest"] == j["planDigest"],
                "batch_binding_mismatch",
            )?
        }
    }
    if j["result"].is_object() {
        let record_id = &j["result"]["record_id"];
        if !id(record_id) {
            return Err("huggingmath_record_id_invalid".into());
        }
        let record = client.json(
            &format!("/api/imports/records/{}", encoded(string(record_id))),
            None,
        )?;
        bind(&j, &record)?;
        j["record"] = record;
        write(&file, &j, false)?
    }
    let mut summary = json!({"importFile":file,"batchId":j["batchId"],"bundleDigest":j["bundleDigest"],"planDigest":j["planDigest"]});
    if let Some(r) = j.get("result") {
        summary["result"] = r.clone()
    } else {
        summary["state"] = "previewed".into()
    }
    if let Some(r) = j.get("record") {
        summary["record"] = r.clone()
    }
    Ok(summary)
}
