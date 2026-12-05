//! A portable seed is re-verified before it can populate a host's private cache.
mod build;
pub use build::build;

use crate::{
    configuration::{canonical, identity},
    sealed,
};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub fn read(
    manifest: &Path,
    helper_digest: &str,
    config: &Value,
    contents: &str,
) -> Result<Option<Value>, String> {
    canonical(manifest)?;
    let mut file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(manifest)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let err = |e: std::io::Error| e.to_string();
    let start = file.metadata().map_err(err)?;
    if !start.is_file() || start.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if start.len() > 64 << 10 {
        return Err("math_runtime_file_too_large".into());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take((64 << 10) + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 != start.len()
        || identity(&start) != identity(&file.metadata().map_err(err)?)
        || identity(&start) != identity(&manifest.symlink_metadata().map_err(err)?)
    {
        return Err("math_runtime_integrity".into());
    }
    let mut seed: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if seed.as_object().is_none_or(|o| o.len() != 6)
        || seed["schema"] != "deepscientist.math.proof-environment-seed.v1"
        || !sealed::hash(&seed["helperSha256"])
        || !sealed::hash(&seed["imageSha256"])
        || seed["imageName"] != "dependencies.squashfs"
        || seed["imageBytes"].as_u64().is_none_or(|n| n == 0)
        || !sealed::metadata(&seed["metadata"])
    {
        return Err("Invalid proof environment seed manifest.".into());
    }
    if seed["helperSha256"] != helper_digest
        || seed["metadata"]["contents"].as_str().unwrap_or("complete") != contents
        || &seed["metadata"]["config"] != config
    {
        return Ok(None);
    }
    let image = manifest
        .parent()
        .ok_or("math_path_invalid")?
        .join("dependencies.squashfs");
    canonical(&image)?;
    let stat = image.symlink_metadata().map_err(err)?;
    if !stat.is_file()
        || Some(stat.len()) != seed["imageBytes"].as_u64()
        || stat.mode() & 0o222 != 0
        || manifest.symlink_metadata().map_err(err)?.mode() & 0o222 != 0
    {
        return Err("Invalid read-only proof environment seed.".into());
    }
    seed["imagePath"] = serde_json::json!(image);
    Ok(Some(seed))
}
