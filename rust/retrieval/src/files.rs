//! Stable reads of installed Lean sources. Package checkouts may contain hard links.
use super::{MAX_BYTES, Result};
use std::{
    fs::{self, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};

pub fn normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir if normalized.file_name().is_some_and(|n| n != "..") => {
                normalized.pop();
            }
            Component::ParentDir if normalized.has_root() => (),
            Component::CurDir => (),
            _ => normalized.push(part),
        }
    }
    normalized
}

fn stamp(stat: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        stat.dev(),
        stat.ino(),
        stat.len(),
        stat.mode(),
        stat.mtime(),
        stat.mtime_nsec(),
        stat.ctime(),
        stat.ctime_nsec(),
    )
}

pub fn read(file: &Path) -> io::Result<Vec<u8>> {
    if fs::canonicalize(file)? != file {
        return Err(io::Error::other("math_corpus_symlink"));
    }
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)?;
    let before = f.metadata()?;
    if !before.is_file() || before.len() > MAX_BYTES {
        return Err(io::Error::other("math_corpus_invalid_file"));
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    (&f).take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES
        || stamp(&before) != stamp(&f.metadata()?)
        || stamp(&before) != stamp(&fs::symlink_metadata(file)?)
        || fs::canonicalize(file)? != file
    {
        return Err(io::Error::other("math_corpus_file_changed"));
    }
    Ok(bytes)
}

pub fn utf8(bytes: &[u8]) -> Result<&str> {
    std::str::from_utf8(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
        .map_err(|_| "The encoded data was not valid for encoding utf-8".into())
}

pub fn source_file(root: &Path, package_root: Option<&str>, relative: &str) -> Result<PathBuf> {
    let Some(path) = relative.strip_prefix(".lake/packages/") else {
        return Ok(root.join(relative));
    };
    let packages = match package_root {
        Some(value) => PathBuf::from(value),
        None => {
            let lake = root.join(".lake");
            if fs::canonicalize(&lake).map_err(super::error)? != lake {
                return Err("math_corpus_symlink".into());
            }
            fs::canonicalize(lake.join("packages")).map_err(super::error)?
        }
    };
    if fs::canonicalize(&packages).map_err(super::error)? != packages {
        return Err("math_corpus_package_root_changed".into());
    }
    Ok(packages.join(path))
}

/// Runtime metadata (the manifest and disk index) has a single-link contract
/// distinct from installed package source, whose hard links are permitted.
pub fn single_text(path: &Path, limit: u64) -> Result<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(super::error)?;
    let before = file.metadata().map_err(super::error)?;
    if !before.is_file() || before.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if before.len() > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let mut bytes = Vec::with_capacity(before.len().try_into().map_err(super::error)?);
    (&mut file)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(super::error)?;
    if bytes.len() as u64 > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let named = fs::symlink_metadata(path).map_err(super::error)?;
    if named.nlink() != 1
        || stamp(&before) != stamp(&file.metadata().map_err(super::error)?)
        || stamp(&before) != stamp(&named)
    {
        return Err("math_runtime_integrity".into());
    }
    Ok(utf8(&bytes)?.to_owned())
}
