//! Publish immutable continuation blobs, then publish and re-read the manifest.
use super::{IDENTITY_CHANGED, MAX_MANIFEST_BYTES, load, parse_manifest, read_frozen};
use crate::io;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::Path,
};

fn write_frozen(file: &Path, text: &str) -> Result<(), String> {
    io::canonical(file)?;
    match fs::symlink_metadata(file) {
        Ok(_) => {
            return if read_frozen(file, text.len())? == text {
                Ok(())
            } else {
                Err("math_continuation_frozen_file_changed".into())
            };
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    let directory = file.parent().ok_or("math_path_invalid")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .map_err(|e| e.to_string())?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".continuation-")
        .tempfile_in(directory)
        .map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o400))
        .map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(file).map_err(|e| e.error.to_string())?;
    File::open(directory)
        .and_then(|handle| handle.sync_all())
        .map_err(|e| e.to_string())
}
pub fn publish(
    directory: &Path,
    manifest_text: &str,
    digest: &str,
    contents: &HashMap<String, String>,
) -> Result<String, String> {
    let manifest = parse_manifest(manifest_text)?;
    if format!("{:x}", Sha256::digest(manifest_text)) != digest {
        return Err(IDENTITY_CHANGED.into());
    }
    let dir = io::resolve(directory)?;
    for item in &manifest.attachments {
        if !contents.get(&item.sha256).is_some_and(|text| {
            text.len() == item.bytes && format!("{:x}", Sha256::digest(text)) == item.sha256
        }) {
            return Err("math_continuation_content_changed".into());
        }
    }
    for item in &manifest.attachments {
        write_frozen(&dir.join(&item.content_path), &contents[&item.sha256])?
    }
    let file = dir.join("continuation.json");
    write_frozen(&file, manifest_text)?;
    let file = file.to_str().ok_or("math_path_invalid")?;
    load(file, digest)?;
    Ok(file.into())
}

/// Copy a verified snapshot into the receiving solver's read-only tools directory.
pub fn project(directory: &Path, source: &Path, digest: &str) -> Result<String, String> {
    let source = io::resolve(source)?;
    let source_path = source.to_str().ok_or("math_path_invalid")?;
    let manifest = read_frozen(&source, MAX_MANIFEST_BYTES)?;
    let contents = load(source_path, digest)?
        .attachments
        .into_iter()
        .map(|attachment| (attachment.sha256, attachment.text))
        .collect();
    publish(directory, &manifest, digest, &contents)
}
