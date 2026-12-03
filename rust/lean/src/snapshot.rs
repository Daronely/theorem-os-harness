//! Enumerate and copy authorized dependency files for an immutable Lean environment.
use crate::configuration::{canonical, identity};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, FileTimes, Metadata, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: u64 = 8 * 1024 * 1024 * 1024;
fn err(e: std::io::Error) -> String {
    e.to_string()
}
pub(crate) fn stamp(m: &Metadata) -> String {
    let ns = |secs: i64, nanos: i64| i128::from(secs) * 1_000_000_000 + i128::from(nanos);
    format!(
        "{}:{}:{}:{}:{}:{}",
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        ns(m.mtime(), m.mtime_nsec()),
        ns(m.ctime(), m.ctime_nsec())
    )
}
pub fn copy_file(
    source: &Path,
    target: Option<&Path>,
    buffer: &mut [u8],
    checkpoint: &mut impl FnMut() -> Result<()>,
) -> Result<Value> {
    checkpoint()?;
    canonical(source)?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)
        .map_err(err)?;
    let before = file.metadata().map_err(err)?;
    if !before.is_file() || before.len() > MAX_BYTES {
        return Err("Lean probe snapshot input is invalid.".into());
    }
    let mut output = if let Some(target) = target {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(
                target
                    .parent()
                    .ok_or("Missing snapshot destination parent")?,
            )
            .map_err(err)?;
        let copy = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(target)
            .map_err(err)?;
        let meta = copy.metadata().map_err(err)?;
        if !meta.is_file() || (meta.dev(), meta.ino()) == (before.dev(), before.ino()) {
            return Err("Lean probe snapshot requires an independent regular file.".into());
        }
        Some(copy)
    } else {
        None
    };
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    loop {
        let n = file.read(buffer).map_err(err)?;
        if n == 0 {
            break;
        }
        checkpoint()?;
        bytes += n as u64;
        if bytes > MAX_BYTES {
            return Err("Lean probe snapshot exceeds its byte limit.".into());
        }
        hash.update(&buffer[..n]);
        if let Some(copy) = &mut output {
            copy.write_all(&buffer[..n]).map_err(err)?;
        }
    }
    let after = file.metadata().map_err(err)?;
    if bytes != before.len()
        || identity(&before) != identity(&after)
        || identity(&before) != identity(&source.symlink_metadata().map_err(err)?)
    {
        return Err("Lean probe dependency changed during snapshot creation.".into());
    }
    if let Some(copy) = output {
        copy.set_times(
            FileTimes::new()
                .set_accessed(after.accessed().map_err(err)?)
                .set_modified(after.modified().map_err(err)?),
        )
        .map_err(err)?;
        copy.set_permissions(fs::Permissions::from_mode(0o400 | (before.mode() & 0o111)))
            .map_err(err)?;
    }
    Ok(
        json!({"digest":format!("{:x}",hash.finalize()),"identity":stamp(&before),"bytes":bytes,"mode":before.mode()&0o777}),
    )
}

#[derive(Serialize)]
pub struct Input {
    pub relative: PathBuf,
    pub source: PathBuf,
    pub links: Vec<String>,
}
struct Resolved {
    input: Input,
    visited: HashSet<PathBuf>,
}
fn excluded(segment: &str) -> bool {
    segment == "Solution" || segment.starts_with("Solution.")
}
fn resolve(root: &Path, relative: &Path, parent: Option<&Resolved>) -> Result<Resolved> {
    let mut cursor = parent
        .map_or(root, |node| node.input.source.as_path())
        .to_owned();
    let mut visited = parent.map(|node| node.visited.clone()).unwrap_or_default();
    let mut links = parent
        .map(|node| node.input.links.clone())
        .unwrap_or_default();
    let mut segments = VecDeque::new();
    if let Some(name) = relative.file_name() {
        segments.push_back(name.to_str().ok_or("math_path_invalid")?.to_string());
    }
    while let Some(name) = segments.pop_front() {
        match name.as_str() {
            "." => continue,
            ".." if cursor == root => {
                return Err("Lean probe package link escapes the authorized package root.".into());
            }
            ".." => {
                cursor.pop();
                continue;
            }
            ".git" => return Err("Lean probe package link targets excluded Git metadata.".into()),
            name if excluded(name) => {
                return Err("Lean probe package link targets an excluded reference module.".into());
            }
            _ => cursor.push(&name),
        }
        let stat = cursor.symlink_metadata().map_err(err)?;
        if !stat.is_symlink() {
            continue;
        }
        if links.len() >= 40 || !visited.insert(cursor.clone()) {
            return Err("Lean probe package link cycle.".into());
        }
        let link = fs::read_link(&cursor).map_err(err)?;
        let mut next = VecDeque::new();
        let target = if link.is_absolute() {
            link.strip_prefix(root)
                .map_err(|_| "Lean probe package link escapes the authorized package root.")?
        } else {
            let base = cursor
                .parent()
                .unwrap()
                .strip_prefix(root)
                .map_err(|_| "math_path_invalid")?;
            next.extend(base.iter().map(|part| part.to_string_lossy().into_owned()));
            &link
        };
        next.extend(
            target
                .to_str()
                .ok_or("math_path_invalid")?
                .split('/')
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
        );
        next.append(&mut segments);
        segments = next;
        links.push(format!(
            "{}:{}:{}",
            cursor.display(),
            stamp(&stat),
            link.display()
        ));
        cursor = root.to_owned();
    }
    if cursor.canonicalize().map_err(err)? != cursor {
        return Err("math_path_invalid".into());
    }
    Ok(Resolved {
        input: Input {
            relative: relative.to_owned(),
            source: cursor,
            links,
        },
        visited,
    })
}

pub fn inputs(
    root: &Path,
    source_only: bool,
    checkpoint: &mut impl FnMut() -> Result<()>,
) -> Result<Vec<Input>> {
    canonical(root)?;
    let mut listing = Listing {
        root,
        source_only,
        ancestors: HashSet::new(),
        files: Vec::new(),
        entries: 0,
    };
    listing.visit(Path::new(""), None, checkpoint)?;
    Ok(listing.files)
}
struct Listing<'a> {
    root: &'a Path,
    source_only: bool,
    ancestors: HashSet<PathBuf>,
    files: Vec<Input>,
    entries: usize,
}
impl Listing<'_> {
    fn visit(
        &mut self,
        relative: &Path,
        parent: Option<&Resolved>,
        checkpoint: &mut impl FnMut() -> Result<()>,
    ) -> Result<()> {
        checkpoint()?;
        self.entries += 1;
        if self.entries > 250_000 {
            return Err("Lean probe package snapshot exceeds its entry limit.".into());
        }
        let node = resolve(self.root, relative, parent)?;
        let stat = node.input.source.symlink_metadata().map_err(err)?;
        if stat.is_file() {
            self.files.push(node.input);
            return Ok(());
        }
        if !stat.is_dir() {
            return Err("Lean probe package snapshot requires regular files.".into());
        }
        if !self.ancestors.insert(node.input.source.clone()) {
            return Err("Lean probe package directory link cycle.".into());
        }
        let mut names = fs::read_dir(&node.input.source)
            .map_err(err)?
            .map(|entry| {
                entry
                    .map_err(err)?
                    .file_name()
                    .into_string()
                    .map_err(|_| "math_path_invalid".into())
            })
            .collect::<Result<Vec<_>>>()?;
        names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        for name in names {
            if name == ".git"
                || excluded(&name)
                || (self.source_only && relative.ends_with(".lake") && name == "build")
            {
                continue;
            }
            self.visit(&relative.join(name), Some(&node), checkpoint)?;
        }
        self.ancestors.remove(&node.input.source);
        Ok(())
    }
}
