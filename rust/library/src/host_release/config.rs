//! Resolve only a host-mapped task. Derived authorizations have their own registry.
use super::{
    Artifacts, LIMITS, Result, array, json as strict_json, legacy, lock_digest, policy, schema,
    sha, text, validate,
};
use crate::io;
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};

pub struct Target<'a> {
    pub toolchain: &'a str,
    pub lake_manifest: &'a [u8],
    pub runtime_digest: &'a str,
}

pub(super) fn host_file(file: &Path, workspace: &Path, limit: usize) -> Result<Vec<u8>> {
    if !file.is_absolute() {
        return Err("library_host_config_path_invalid".into());
    }
    if io::absolute(file)?.as_os_str() != file.as_os_str() {
        return Err("math_path_invalid".into());
    }
    io::canonical(file)?;
    if file.starts_with(workspace) {
        return Err("library_host_file_in_workspace".into());
    }
    io::bytes(file, limit)
}

pub fn resolve_mapped(
    config_path: &Path,
    workspace: &Path,
    task: &str,
    commit: Option<&str>,
    target: Target<'_>,
) -> Result<Value> {
    resolve_config(config_path, workspace, task, commit, target, true)
}

pub fn resolve_host(
    config_path: &Path,
    workspace: &Path,
    task: &str,
    commit: Option<&str>,
    target: Target<'_>,
) -> Result<Value> {
    resolve_config(config_path, workspace, task, commit, target, false)
}

fn resolve_config(
    config_path: &Path,
    workspace: &Path,
    task: &str,
    commit: Option<&str>,
    target: Target<'_>,
    parent_only: bool,
) -> Result<Value> {
    let workspace = io::absolute(workspace)?;
    let bytes = host_file(config_path, &workspace, 2 << 20)?;
    let config = schema("hostConfig", &strict_json::parse(&bytes)?)?;
    let mut identities = HashSet::new();
    let mut selected = None;
    for entry in array(&config["tasks"]) {
        let key = (text(&entry["taskId"]), entry["benchmarkCommit"].as_str());
        if !identities.insert(key) {
            return Err("library_host_task_duplicate".into());
        }
        if key == (task, commit) {
            selected = Some(&entry["selection"]);
        }
    }
    if !parent_only
        && commit.is_none()
        && config["autoLibraryDirectory"].is_string()
        && let Some(entry) = super::registry::task(&config, &workspace)?
    {
        if entry["taskId"] != task || entry["workspace"].as_str() != workspace.to_str() {
            return Err("library_auto_task_changed".into());
        }
        let parent_task = text(&entry["parent"]["taskId"]);
        let parent_commit = entry["parent"]["benchmarkCommit"].as_str();
        if !identities.contains(&(parent_task, parent_commit)) {
            return Err("library_host_task_unmapped".into());
        }
        let parent = resolve_mapped(config_path, &workspace, parent_task, parent_commit, target)?;
        if parent["binding"] != entry["parentBinding"] {
            return Err("library_host_binding_changed".into());
        }
        return super::registry::derive(&parent, &entry);
    }
    let selection = selected.ok_or("library_host_task_unmapped")?;
    let root = Path::new(text(&config["releaseDirectory"]));
    if !root.is_absolute() {
        return Err("library_host_config_path_invalid".into());
    }
    let legacy = config["format"] == "legacy";
    let limits = if legacy { &LIMITS[..3] } else { &LIMITS[..] };
    let read = |name: &str, limit| host_file(&io::absolute(&root.join(name))?, &workspace, limit);
    let files: Artifacts = limits
        .iter()
        .map(|(name, limit)| Ok((name.to_string(), read(name, *limit)?)))
        .collect::<Result<_>>()?;
    let pin = text(&config["manifestSha256"]);
    let normalized = if legacy {
        Some(legacy::normalize(
            &files,
            &read("legacy-library-binding.json", 64 << 20)?,
            pin,
        )?)
    } else {
        None
    };
    let modern;
    let release = match &normalized {
        Some(n) => &n.release,
        None => {
            modern = validate(&files, pin)?;
            &modern
        }
    };
    let source = host_file(
        Path::new(text(&config["sourceLakeManifest"])),
        &workspace,
        2 << 20,
    )?;
    let lock = lock_digest(&source)?;
    let manifest = strict_json::parse(&source)?;
    let mathlib = array(&manifest["packages"])
        .iter()
        .find(|p| p["name"] == "mathlib");
    let env = &release["environment"];
    if sha(&source) != env["lake_manifest_sha256"]
        || mathlib.is_none_or(|p| p["rev"] != env["mathlib"])
        || target.toolchain != env["toolchain"]
        || lock != lock_digest(target.lake_manifest)?
    {
        return Err("library_host_dependency_mismatch".into());
    }
    let policy = schema(
        "hostPolicy",
        &json!({"schema":"theorem-os.library-task-policy.v1","taskId":task,"manifestSha256":pin,"environment":env,
        "runtimeEnvironmentDigest":target.runtime_digest,"selection":selection}),
    )?;
    let mut effective = match normalized {
        Some(n) => n.effective(policy)?,
        None => policy::resolve(release, policy, &files["pack.json"])?,
    };
    effective["binding"]["hostConfiguration"] =
        json!({"sha256":sha(&bytes),"dependencyLockSha256":lock});
    Ok(effective)
}

pub fn authorize_task(
    config_path: &Path,
    workspace: &Path,
    target: Target<'_>,
    contents: &str,
) -> Result<()> {
    let workspace = io::absolute(workspace)?;
    let entry = schema("hostDerived", &strict_json::parse(contents.as_bytes())?)?;
    if entry["workspace"].as_str() != workspace.to_str() {
        return Err("library_auto_task_changed".into());
    }
    let parent = resolve_mapped(
        config_path,
        &workspace,
        text(&entry["parent"]["taskId"]),
        entry["parent"]["benchmarkCommit"].as_str(),
        target,
    )?;
    let config = schema(
        "hostConfig",
        &strict_json::parse(&host_file(config_path, &workspace, 2 << 20)?)?,
    )?;
    super::registry::authorize(&config, &workspace, &parent, &entry, contents)
}
