//! Keep share mutations and deletion of their owning records mutually exclusive.
use std::{fs::File, io, path::Path};

pub fn lock(root: &Path) -> io::Result<File> {
    let directory = root.join("shares");
    crate::record_file::ensure_directory(&directory)?;
    let file = File::open(directory)?;
    file.lock()?;
    Ok(file)
}
