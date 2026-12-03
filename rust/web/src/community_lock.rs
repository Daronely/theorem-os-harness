//! Serialize community record updates shared by the HTTP listener and Lean checker.
use std::{fs::File, io, path::Path};
pub fn lock(root: &Path) -> io::Result<File> {
    let directory = root.join("community");
    crate::record_file::ensure_directory(&directory)?;
    let lock = File::open(directory)?;
    lock.lock()?;
    Ok(lock)
}
