use crate::community::ReadError;
use serde::Serialize;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};
pub fn read_record(path: &Path) -> Result<Option<Value>, ReadError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// Sync each new directory entry before a transaction can discard its recovery record.
pub fn ensure_directory(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure_directory(parent)?;
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => {}
        Err(e) => return Err(e),
    }
    File::open(parent)?.sync_all()
}
pub fn write_record(name: &Path, value: &impl Serialize) -> Result<(), ReadError> {
    let dir = name.parent().unwrap();
    ensure_directory(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, value)?;
    temp.write_all(b"\n")?;
    temp.as_file().sync_all()?;
    temp.persist(name).map_err(|e| e.error)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn page(dir: &Path, after: u64, limit: usize) -> Result<(Vec<Value>, u64, u64), ReadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], 0, 0)),
        Err(e) => return Err(e.into()),
    };
    let mut sequences = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        if let Some(n) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".json"))
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u64>().ok())
        {
            sequences.push(n);
        }
    }
    sequences.sort_unstable();
    let mut items = Vec::new();
    for n in sequences.iter().filter(|n| **n > after).take(limit) {
        // Allow an incremental reader to retry a record interrupted during immutable creation.
        let Ok(Some(item)) = read_record(&dir.join(format!("{n}.json"))) else {
            break;
        };
        items.push(item);
    }
    Ok((
        items,
        sequences.first().copied().unwrap_or(0),
        sequences.last().copied().unwrap_or(0),
    ))
}
