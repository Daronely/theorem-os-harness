//! Rebuild a host catalogue from an authenticated solver receipt and its resolved release.
use super::{
    Result,
    archive::{Archive, arr, digest_json},
    installed,
};
use crate::io;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::MetadataExt, path::Path};

const CHANGED: &str = "library_knowledge_installation_changed";
const MISMATCH: &str = "library_knowledge_authorization_mismatch";

pub fn reconstruct(config: &Path, problem: &Value) -> Result<Value> {
    let workspace = Path::new(problem["workspace"].as_str().ok_or(CHANGED)?);
    let project = workspace.join(problem["projectRelative"].as_str().ok_or(CHANGED)?);
    let read = |name: &str| {
        let file = project.join(name);
        io::canonical(&file)?;
        io::bytes(&file, 4 << 20)
    };
    let toolchain = read("lean-toolchain")?;
    let manifest = read("lake-manifest.json")?;
    let task = &problem["libraryHostTask"];
    let effective = crate::host_release::resolve_host(
        config,
        workspace,
        task["taskId"].as_str().ok_or(CHANGED)?,
        task["benchmarkCommit"].as_str(),
        crate::host_release::Target {
            toolchain: crate::trim(&String::from_utf8_lossy(&toolchain)),
            lake_manifest: &manifest,
            runtime_digest: problem["libraryBinding"]["runtimeEnvironmentDigest"]
                .as_str()
                .ok_or(CHANGED)?,
        },
    )?;
    let binding = &effective["binding"];
    if binding.is_null() || binding != &problem["libraryBinding"] {
        return Err("library_host_binding_changed".into());
    }
    let mut installed = Map::new();
    for module in arr(&effective["modules"]) {
        let file = module["file"].as_str().ok_or(CHANGED)?;
        installed.insert(file.into(), module["sha256"].clone());
    }
    let frozen = problem.get("frozenFiles").cloned().unwrap_or(json!({}));
    if frozen.as_object() != Some(&installed) {
        return Err(CHANGED.into());
    }
    let mut identities = installed.clone();
    let trusted = problem["trustedFiles"].as_object().ok_or(CHANGED)?;
    for file in [
        "lean-toolchain",
        "lakefile.toml",
        "lakefile.lean",
        "lake-manifest.json",
    ] {
        if let Some(digest) = trusted.get(file) {
            identities.insert(file.into(), digest.clone());
        }
    }
    let mut files = Map::new();
    for (file, digest) in identities {
        if !super::archive::allowed(&file) {
            return Err(CHANGED.into());
        }
        let path = project.join(&file);
        io::canonical(&path)?;
        let bytes = io::bytes(&path, 4 << 20)?;
        if digest != format!("{:x}", Sha256::digest(&bytes)) {
            return Err(CHANGED.into());
        }
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
        files.insert(file, json!(text.strip_prefix('\u{feff}').unwrap_or(text)));
    }
    let mut base = installed::build(
        json!({"files":files,"installed":installed,"declarations":effective["declarations"],"problemId":problem["contract"]["problemId"],"receipt":problem["activeProblemPath"],"receiptDigest":problem["receiptDigest"],"environmentDigest":binding["runtimeEnvironmentDigest"]}),
    )?;
    base["libraryAuthorization"] = json!({"schema":"theorem-os.library-knowledge-authorization.v1","generator":"installed-library-knowledge-v1","binding":binding,"problemReceiptDigest":problem["receiptDigest"],"installedFilesSha256":digest_json(&json!(installed))});
    let origin = digest_json(&base["libraryAuthorization"]);
    Ok(
        json!({"base":base,"originSha256":origin,"libraryModules":installed.len(),"libraryPackDigest":if effective["pack"].is_null(){&Value::Null}else{&binding["effectivePackDigest"]}}),
    )
}

pub fn verify(file: &str, digest: &str, expected: &Value) -> Result<()> {
    let archive = Archive::open(file, Some(digest))?;
    verify_loaded(&archive, expected)
}

pub(super) fn verify_loaded(archive: &Archive, expected: &Value) -> Result<()> {
    if archive.format != "v2"
        || fs::metadata(&archive.file)
            .map_err(|e| e.to_string())?
            .mode()
            & 0o222
            != 0
    {
        return Err(MISMATCH.into());
    }
    let origin = archive.base["originSha256"].clone();
    // Materialize every object, including unreferenced ones, before serving any page.
    if archive.materialized_base()? != expected["base"] || origin != expected["originSha256"] {
        return Err(MISMATCH.into());
    }
    Ok(())
}
