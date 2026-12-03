use std::{
    fs::{self, Metadata, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Component, Path, PathBuf},
};

pub fn resolve(path: &Path) -> Result<PathBuf, String> {
    let normalized = absolute(path)?;
    canonical(&normalized)?;
    Ok(normalized)
}

pub fn absolute(path: &Path) -> Result<PathBuf, String> {
    let mut normalized = PathBuf::new();
    for part in std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join(path)
        .components()
    {
        if part == Component::ParentDir {
            normalized.pop();
        } else {
            normalized.push(part);
        }
    }
    Ok(normalized)
}

pub fn canonical(path: &Path) -> Result<(), String> {
    for parent in path.ancestors() {
        match fs::canonicalize(parent) {
            Ok(p) if p == parent => return Ok(()),
            Ok(_) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if fs::symlink_metadata(parent).is_ok() {
                    break;
                }
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("math_path_invalid".into())
}

fn identity(stat: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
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

pub(crate) fn bytes(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| format!("{e}: {}", path.display()))?;
    let map = |e: std::io::Error| e.to_string();
    let meta = f.metadata().map_err(map)?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if meta.len() > limit as u64 {
        return Err("math_runtime_file_too_large".into());
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut f)
        .take((limit as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(map)?;
    if bytes.len() > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let current = fs::symlink_metadata(path).map_err(map)?;
    if current.nlink() != 1
        || identity(&current) != identity(&meta)
        || identity(&f.metadata().map_err(map)?) != identity(&meta)
    {
        return Err("math_runtime_integrity".into());
    }
    Ok(bytes)
}
pub fn text(path: &Path, limit: usize) -> Result<String, String> {
    let bytes = bytes(path, limit)?;
    let mut text = String::from_utf8(bytes)
        .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
    if text.starts_with('\u{feff}') {
        text.drain(..3);
    }
    Ok(text)
}

pub fn publish_request(worktree: &Path, payload: &str) -> Result<(), String> {
    replace(&worktree.join("LIBRARY_REQUEST.json"), payload)
}

pub(crate) fn replace(file: &Path, payload: &str) -> Result<(), String> {
    let directory = file.parent().ok_or("math_path_invalid")?;
    let map = |e: std::io::Error| e.to_string();
    let tmp = tempfile::Builder::new()
        .prefix(&format!(
            "{}.",
            file.file_name()
                .ok_or("math_path_invalid")?
                .to_string_lossy()
        ))
        .suffix(".tmp")
        .tempfile_in(directory)
        .map_err(map)?;
    let (mut f, path) = tmp.keep().map_err(|e| e.error.to_string())?;
    f.write_all(payload.as_bytes()).map_err(map)?;
    f.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(map)?;
    f.sync_all().map_err(map)?;
    drop(f);
    fs::rename(path, file).map_err(map)?;
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(map)
}
