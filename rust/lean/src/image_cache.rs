//! Signed host-private dependency image cache, shared with historical TypeScript builds.
use crate::configuration::{canonical, canonical_json, identity};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    mem::MaybeUninit,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
const SCHEMA: &str = "deepscientist.math.proof-environment-cache.v1";

fn err(e: std::io::Error) -> String {
    e.to_string()
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn fingerprint(s: &str) -> Result<&str> {
    digest(s)
        .then_some(s)
        .ok_or_else(|| "Invalid proof environment cache fingerprint.".into())
}
fn entry(value: &Value) -> Result<Value> {
    let invalid = "Invalid proof environment cache entry.";
    let stats = &value["stats"];
    let name = value["imageName"]
        .as_str()
        .and_then(|s| s.strip_suffix(".squashfs"))
        .filter(|s| !s.is_empty())
        .ok_or(invalid)?;
    if value["schema"] != SCHEMA
        || !["fingerprint", "imageSha256", "metadataHash"]
            .iter()
            .all(|k| value[k].as_str().is_some_and(digest))
        || !name
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f' | b'-'))
        || !value["imageBytes"]
            .as_f64()
            .is_some_and(|n| n > 0. && n.fract() == 0.)
        || stats["publications"].as_f64() != Some(1.)
        || !["files", "bytes"].iter().all(|k| {
            stats[k]
                .as_f64()
                .is_some_and(|n| n >= 0. && n.fract() == 0.)
        })
    {
        return Err(invalid.into());
    }
    Ok(
        json!({"schema":SCHEMA,"fingerprint":value["fingerprint"],"imageName":value["imageName"],"imageSha256":value["imageSha256"],"imageBytes":value["imageBytes"],"metadataHash":value["metadataHash"],"stats":{"files":stats["files"],"bytes":stats["bytes"],"publications":1}}),
    )
}
fn private_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let before = path.symlink_metadata().map_err(err)?;
    if !before.is_file() || before.mode() & 0o077 != 0 || before.uid() != unsafe { libc::getuid() }
    {
        return Err("Invalid private proof environment cache file.".into());
    }
    if before.nlink() != 1 || before.len() > limit as u64 {
        return Err("Invalid private proof environment cache file.".into());
    }
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(err)?;
    let mut data = Vec::with_capacity(before.len() as usize);
    (&mut f)
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(err)?;
    if identity(&before) != identity(&f.metadata().map_err(err)?)
        || identity(&before) != identity(&path.symlink_metadata().map_err(err)?)
        || data.len() as u64 != before.len()
    {
        return Err("Private proof environment cache file changed.".into());
    }
    Ok(data)
}
pub struct Cache {
    root: PathBuf,
    key: [u8; 32],
}
impl Cache {
    pub fn open(root: &Path) -> Result<Self> {
        canonical(root)?;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root)
            .map_err(err)?;
        let meta = root.symlink_metadata().map_err(err)?;
        let cpath = CString::new(root.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        let mut stat = MaybeUninit::<libc::statfs>::uninit();
        if unsafe { libc::statfs(cpath.as_ptr(), stat.as_mut_ptr()) } != 0 {
            return Err(err(std::io::Error::last_os_error()));
        }
        let fs_type = unsafe { stat.assume_init() }.f_type as u32;
        if !meta.is_dir()
            || meta.mode() & 0o777 != 0o700
            || meta.uid() != unsafe { libc::getuid() }
            || matches!(fs_type, 0x01021994 | 0x858458f6)
        {
            return Err("Proof environment cache requires a private disk directory.".into());
        }
        let key_file = root.join("key");
        if !key_file.try_exists().map_err(err)? {
            let mut key = [0u8; 32];
            File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut key))
                .map_err(err)?;
            let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(err)?;
            tmp.write_all(&key)
                .and_then(|_| tmp.as_file().sync_all())
                .map_err(err)?;
            if let Err(e) = tmp.persist_noclobber(&key_file)
                && e.error.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(e.error.to_string());
            }
        }
        let key = private_file(&key_file, 32)?
            .try_into()
            .map_err(|_| "Invalid proof environment cache key.")?;
        Ok(Self {
            root: root.to_owned(),
            key,
        })
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    fn mac(&self, entry: &Value) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).unwrap();
        mac.update(SCHEMA.as_bytes());
        mac.update(&[0]);
        mac.update(canonical_json(entry).as_bytes());
        mac
    }
    fn file(&self, pin: &str) -> Result<PathBuf> {
        Ok(self.root.join(format!("{}.json", fingerprint(pin)?)))
    }
    pub fn read(&self, pin: &str) -> Option<Value> {
        let bytes = private_file(&self.file(pin).ok()?, 4096).ok()?;
        let record: Value = serde_json::from_slice(&bytes).ok()?;
        let entry = entry(&record["entry"]).ok()?;
        let signature = record["signature"].as_str().filter(|s| digest(s))?;
        let mut expected = [0u8; 32];
        for (i, byte) in expected.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&signature[i * 2..i * 2 + 2], 16).ok()?;
        }
        if pin != entry["fingerprint"] || self.mac(&entry).verify_slice(&expected).is_err() {
            return None;
        }
        let image = self
            .root
            .join(entry["imageName"].as_str()?)
            .symlink_metadata()
            .ok()?;
        (image.is_file()
            && image.nlink() == 1
            && image.len() as f64 == entry["imageBytes"].as_f64()?
            && image.mode() & 0o777 == 0o400
            && image.uid() == unsafe { libc::getuid() })
        .then_some(entry)
    }
    pub fn publish(&self, value: &Value) -> Result<()> {
        let entry = entry(value)?;
        let file = self.file(entry["fingerprint"].as_str().unwrap())?;
        let signature = format!("{:x}", self.mac(&entry).finalize().into_bytes());
        let record = canonical_json(&json!({"entry":entry,"signature":signature})) + "\n";
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root).map_err(err)?;
        tmp.write_all(record.as_bytes())
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(err)?;
        tmp.persist(file).map_err(|e| e.error.to_string())?;
        File::open(&self.root)
            .and_then(|f| f.sync_all())
            .map_err(err)
    }
    pub fn image_path(&self, value: &Value) -> Result<PathBuf> {
        Ok(self.root.join(entry(value)?["imageName"].as_str().unwrap()))
    }
    pub fn create_image_path(&self, pin: &str) -> Result<PathBuf> {
        let id = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(err)?;
        Ok(self
            .root
            .join(format!("{}-{}.squashfs", fingerprint(pin)?, id.trim())))
    }
    pub fn invalidate(&self, pin: &str) -> Result<()> {
        match fs::remove_file(self.file(pin)?) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(err(e)),
        }
    }
}
