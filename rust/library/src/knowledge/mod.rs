//! Immutable object storage for archived theorem knowledge.
mod accepted;
pub mod archive;
pub mod authorized;
mod build;
pub mod cli;
pub mod enrichment;
mod findings;
pub use findings::search as search_archived_findings;
pub mod installed;
pub mod pages;
mod runs;
pub(crate) use runs::demand::capture as capture_demand;
pub use runs::{capture_run, closed_goals, task_version};
pub(crate) use runs::{checked_artifact, contribution_report, selected_records};
pub(crate) mod schema;
use crate::{
    author::{frozen, sync},
    catalog::digest,
    io,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 256 * 1024 * 1024;
type Result<T> = std::result::Result<T, String>;
#[derive(Deserialize)]
pub struct SourceIdentity {
    bytes: usize,
}
pub type Identities = BTreeMap<String, SourceIdentity>;

fn root(catalog: &Path, directory: &str) -> Result<PathBuf> {
    if directory.is_empty()
        || directory.starts_with('.')
        || directory.contains(['/', '\\', '\0'])
        || directory.len() > 255
    {
        return Err("math_knowledge_packed_schema_invalid".into());
    }
    let root = catalog.with_file_name(directory);
    io::canonical(&root)?;
    Ok(root)
}
fn is_dir(root: &Path) -> Result<()> {
    if fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        Ok(())
    } else {
        Err("math_knowledge_packed_objects_missing".into())
    }
}
fn inspect_source(root: &Path, hash: &str, bytes: usize) -> Result<PathBuf> {
    if !digest(hash) || bytes > LIMIT {
        return Err("math_knowledge_packed_schema_invalid".into());
    }
    let file = root.join(hash);
    io::canonical(&file)?;
    let stat = fs::symlink_metadata(&file)
        .ok()
        .filter(|m| m.is_file() && m.nlink() == 1)
        .ok_or("math_knowledge_packed_source_missing_or_invalid")?;
    if stat.len() != bytes as u64 {
        return Err("math_knowledge_source_changed".into());
    }
    if stat.mode() & 0o222 != 0 {
        return Err("math_knowledge_packed_source_not_frozen".into());
    }
    Ok(file)
}
fn verified_bytes(root: &Path, hash: &str, bytes: usize) -> Result<Vec<u8>> {
    let source = io::bytes(&inspect_source(root, hash, bytes)?, bytes)?;
    if source.len() != bytes || format!("{:x}", Sha256::digest(&source)) != hash {
        return Err("math_knowledge_source_changed".into());
    }
    Ok(source)
}
pub fn read_object(catalog: &str, directory: &str, hash: &str, bytes: usize) -> Result<String> {
    let root = root(&io::resolve(Path::new(catalog))?, directory)?;
    is_dir(&root)?;
    let source = String::from_utf8(verified_bytes(&root, hash, bytes)?)
        .map_err(|_| "math_knowledge_packed_source_invalid_utf8")?;
    Ok(source
        .strip_prefix('\u{feff}')
        .map(str::to_owned)
        .unwrap_or(source))
}
pub fn inspect_objects(catalog: &str, directory: &str, identities: &Identities) -> Result<()> {
    let root = root(&io::resolve(Path::new(catalog))?, directory)?;
    is_dir(&root)?;
    for (hash, id) in identities {
        inspect_source(&root, hash, id.bytes)?;
    }
    Ok(())
}
fn exists(file: &Path) -> Result<bool> {
    match fs::symlink_metadata(file) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}
fn mkdir(path: &Path, recursive: bool) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(recursive)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
// The caller validates the pinned metadata and the declaration-to-source links
// before handing the publication over. Publish all source objects before the manifest.
pub fn write_objects(
    file: &str,
    directory: &str,
    manifest: &str,
    sources: &BTreeMap<String, String>,
) -> Result<()> {
    let file = io::resolve(Path::new(file))?;
    let root = root(&file, directory)?;
    if exists(&file)? || exists(&root)? {
        return Err("math_knowledge_packed_output_exists".into());
    }
    let parent = file.parent().ok_or("math_path_invalid")?;
    mkdir(parent, true)?;
    io::canonical(parent)?;
    mkdir(&root, false)?;
    for (hash, text) in sources {
        if !digest(hash) || crate::catalog::hash(text) != *hash {
            return Err("math_knowledge_source_changed".into());
        }
        frozen(&root.join(hash), text)?;
    }
    sync(&root)?;
    frozen(&file, manifest)?;
    sync(parent)
}

/// Only recorded metadata crosses the addon boundary. Source objects remain lazy.
pub fn search_archived(
    base: &serde_json::Value,
    requests: &[(String, String)],
    options: &serde_json::Value,
) -> Result<Vec<String>> {
    crate::search::history::batch(base, requests, options)
}
