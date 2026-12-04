use crate::community::ReadError;
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::DirBuilderExt,
    path::Path,
};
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
