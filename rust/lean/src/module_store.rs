//! Artifacts of project-local Lean modules. Persistent entries use the v1 host cache format.
use crate::configuration::{canonical_json, identity};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const SCHEMA: &str = "theorem-os.lean-module-build.v1";
const SUFFIXES: [&str; 5] = [
    ".olean",
    ".olean.private",
    ".olean.server",
    ".ir",
    ".ir.sig",
];
const MAX_ARTIFACT: u64 = 1024 * 1024 * 1024;
const MAX_MODULE: u64 = 256 * 1024 * 1024;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub struct Artifact {
    suffix: String,
    sha256: String,
    bytes: u64,
}

impl Artifact {
    pub fn suffix(&self) -> &str {
        &self.suffix
    }
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Lean module artifact")
}

fn open_regular(path: &Path, limit: u64) -> io::Result<File> {
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let st = fd.metadata()?;
    if !st.is_file() || st.nlink() != 1 || st.len() > limit {
        return Err(invalid());
    }
    Ok(fd)
}

fn copy_hashed(source: &Path, target: &Path, suffix: &str, limit: u64) -> io::Result<Artifact> {
    let mut input = open_regular(source, limit)?;
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)?;
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut buffer = vec![0; 128 * 1024];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > limit {
            return Err(invalid());
        }
        hash.update(&buffer[..n]);
        output.write_all(&buffer[..n])?;
    }
    Ok(Artifact {
        suffix: suffix.into(),
        sha256: format!("{:x}", hash.finalize()),
        bytes,
    })
}

// Walk each directory separately. A symlinked directory in the compiler's disposable
// root must not make an external artifact available to other checks.
fn regular_output(root: &Path, relative: &Path) -> io::Result<Option<PathBuf>> {
    let mut path = root.to_owned();
    let mut parts = relative.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(part) = part else {
            return Err(invalid());
        };
        path.push(part);
        let st = match fs::symlink_metadata(&path) {
            Ok(st) => st,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if if parts.peek().is_some() {
            !st.is_dir()
        } else {
            !st.is_file()
        } {
            return Err(invalid());
        }
    }
    Ok(Some(path))
}

fn clear(store: &Path, key: &str) {
    for suffix in SUFFIXES {
        let _ = fs::remove_file(store.join(format!("{key}{suffix}")));
    }
}

pub fn harvest(store: &Path, key: &str, root: &Path, stem: &str) -> Option<Vec<Artifact>> {
    if !is_hash(key) {
        return None;
    }
    let result = (|| {
        let mut artifacts = Vec::new();
        for suffix in SUFFIXES {
            let relative = format!("{stem}{suffix}");
            if let Some(path) = regular_output(root, Path::new(&relative))? {
                artifacts.push(copy_hashed(
                    &path,
                    &store.join(format!("{key}{suffix}")),
                    suffix,
                    MAX_ARTIFACT,
                )?);
            }
        }
        if !artifacts.iter().any(|a| a.suffix == ".olean") {
            artifacts.clear();
        }
        Ok::<_, io::Error>(artifacts)
    })()
    .ok();
    if result.as_ref().is_none_or(Vec::is_empty) {
        clear(store, key);
    }
    result
}

fn entry(directory: &Path, secret: &str, key: &str) -> PathBuf {
    directory.join(digest(format!("{}\0{key}", &digest(secret)[..16])))
}

fn signature(secret: &str, key: &str, artifacts: &[Artifact]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(canonical_json(&json!({"schema":SCHEMA,"key":key,"files":artifacts})).as_bytes());
    mac
}

fn read_manifest(entry: &Path) -> Option<Value> {
    let file = entry.join("manifest.json");
    let mut fd = open_regular(&file, 65536).ok()?;
    let before = identity(&fd.metadata().ok()?);
    let mut bytes = Vec::new();
    (&mut fd).take(65537).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 65536
        || before != identity(&fd.metadata().ok()?)
        || before != identity(&fs::symlink_metadata(file).ok()?)
    {
        return None;
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)).ok()
}

fn valid_files(files: &[Artifact]) -> bool {
    let mut seen = HashSet::new();
    files.len() <= SUFFIXES.len()
        && files.iter().any(|f| f.suffix == ".olean")
        && files.iter().all(|f| {
            SUFFIXES.contains(&f.suffix.as_str())
                && seen.insert(&f.suffix)
                && is_hash(&f.sha256)
                && f.bytes <= MAX_MODULE
        })
}

pub fn restore(directory: &Path, secret: &str, store: &Path, key: &str) -> Option<Vec<Artifact>> {
    if !is_hash(key) {
        return None;
    }
    let entry = entry(directory, secret, key);
    if !fs::symlink_metadata(&entry).ok()?.is_dir() {
        return None;
    }
    let record = read_manifest(&entry)?;
    let restored = (|| {
        let files: Vec<Artifact> = serde_json::from_value(record.get("files")?.clone()).ok()?;
        if record["schema"] != SCHEMA || record["key"] != key || !valid_files(&files) {
            return None;
        }
        let hex = record["attestation"].as_str()?;
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut bytes = [0u8; 32];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        signature(secret, key, &files).verify_slice(&bytes).ok()?;
        for artifact in &files {
            let suffix = artifact.suffix.as_str();
            let copy = copy_hashed(
                &entry.join(format!("artifact{suffix}")),
                &store.join(format!("{key}{suffix}")),
                suffix,
                artifact.bytes,
            )
            .ok()?;
            if copy != *artifact {
                return None;
            }
        }
        File::open(&entry)
            .ok()?
            .set_modified(SystemTime::now())
            .ok()?;
        Some(files)
    })();
    if restored.is_none() {
        clear(store, key);
        let _ = fs::remove_dir_all(entry);
    }
    restored
}

pub fn persist(
    directory: &Path,
    secret: &str,
    store: &Path,
    key: &str,
    files: &[Artifact],
) -> io::Result<()> {
    if !is_hash(key)
        || !valid_files(files)
        || files.iter().map(|f| f.bytes).sum::<u64>() > MAX_MODULE
    {
        return Ok(());
    }
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(directory)?;
    let entry = entry(directory, secret, key);
    if entry.exists() {
        return Ok(());
    }
    let temp = tempfile::Builder::new()
        .prefix(&format!(
            "{}.tmp-",
            entry.file_name().unwrap().to_string_lossy()
        ))
        .tempdir_in(directory)?;
    for file in files {
        fs::copy(
            store.join(format!("{key}{}", file.suffix)),
            temp.path().join(format!("artifact{}", file.suffix)),
        )?;
    }
    let record = json!({"schema":SCHEMA,"key":key,"files":files,"attestation":format!("{:x}",signature(secret,key,files).finalize().into_bytes()),"createdAt":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64});
    let mut manifest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp.path().join("manifest.json"))?;
    writeln!(manifest, "{record}")?;
    fs::rename(temp.path(), entry)?;
    evict(directory)
}

fn evict(directory: &Path) -> io::Result<()> {
    let mut entries = Vec::new();
    for item in fs::read_dir(directory)?.flatten() {
        let path = item.path();
        let name = item.file_name();
        let name = name.to_string_lossy();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let Ok(used) = meta.modified() else {
            continue;
        };
        if name.contains(".tmp-") {
            if used.elapsed().is_ok_and(|d| d > Duration::from_secs(3600)) {
                if meta.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        } else if meta.is_dir() && is_hash(&name) {
            let Ok(dir) = fs::read_dir(&path) else {
                continue;
            };
            let size: io::Result<u64> = dir
                .map(|f| Ok(fs::symlink_metadata(f?.path())?.len()))
                .sum();
            if let Ok(size) = size {
                entries.push((used, path, size));
            }
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.0));
    let (mut count, mut bytes) = (0, 0u64);
    for (_, path, size) in entries {
        if count < 1024 && bytes.saturating_add(size) <= 2 * 1024 * 1024 * 1024 {
            count += 1;
            bytes += size;
        } else {
            let _ = fs::remove_dir_all(path);
        }
    }
    Ok(())
}
