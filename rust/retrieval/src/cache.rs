//! Authenticate reusable declaration hints with the same local receipt key as the worker.
use super::{
    Source,
    declarations::{Declaration, searchable},
    error, files,
};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

type Hmac256 = Hmac<Sha256>;
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn sign(secret: &str, bytes: &[u8]) -> String {
    let mut mac = Hmac256::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(bytes);
    format!("{:x}", mac.finalize().into_bytes())
}
fn setting(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}
fn master_secret() -> Option<String> {
    if let Some(secret) = setting("DEEPSCIENTIST_FINANCE_RECEIPT_SECRET") {
        return Some(secret);
    }
    let path = setting("DEEPSCIENTIST_FINANCE_RECEIPT_KEY_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let dev = env::var("NODE_ENV").as_deref() == Ok("development");
            let multi = ["DEEPSCIENTIST_MULTI_INSTANCE", "AIONUI_MULTI_INSTANCE"]
                .iter()
                .any(|key| env::var(key).as_deref() == Ok("1"));
            let mode = if !dev {
                "production"
            } else if multi {
                "dev-2"
            } else {
                "dev"
            };
            let id = if setting("VITEST").is_some() {
                format!("test-{}", std::process::id())
            } else {
                format!("{}-{mode}", unsafe { libc::getuid() })
            };
            env::temp_dir().join(format!("deepscientist-finance-receipt-{id}.key"))
        });
    let read = || {
        fs::read_to_string(&path)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    };
    if let Some(key) = read() {
        return Some(key);
    }
    if setting("DEEPSCIENTIST_MATH_ISOLATION_WORKSPACE").is_some() {
        return None;
    }
    let mut random = [0u8; 32];
    fs::File::open("/dev/urandom")
        .ok()?
        .read_exact(&mut random)
        .ok()?;
    let generated = random
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(mut f) => {
            writeln!(f, "{generated}").ok()?;
            Some(generated)
        }
        Err(_) => read(),
    }
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    directory: PathBuf,
    implementation: String,
    secret: String,
}
impl Cache {
    pub fn for_command(corpus: &Path) -> Option<Self> {
        let secret = sign(
            &master_secret()?,
            b"deepscientist.mathematics.receipt-key.v1",
        );
        let directory = files::normalize(
            &env::current_dir()
                .ok()?
                .join(corpus)
                .parent()?
                .join("retrieval-index"),
        );
        let implementation = digest(&fs::read("/proc/self/exe").ok()?);
        Some(Self {
            directory,
            implementation,
            secret,
        })
    }
    fn signature(&self, key: &str, payload: &str) -> String {
        sign(&self.secret, format!("{key}\0{payload}").as_bytes())
    }
    fn load(&self, path: &Path, key: &str) -> Option<Vec<Declaration>> {
        if fs::canonicalize(&self.directory).ok()? != self.directory {
            return None;
        }
        let text = files::single_text(path, 32 * 1024 * 1024).ok()?;
        let signed = serde_json::from_str::<serde_json::Value>(&text).ok()?;
        let payload = signed.get("payload")?.as_str()?;
        (signed.get("signature")?.as_str()? == self.signature(key, payload))
            .then(|| serde_json::from_str(payload).ok())
            .flatten()
    }
    fn store(&self, path: &Path, key: &str, declarations: &[Declaration]) -> Result<(), String> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)
            .map_err(error)?;
        if fs::canonicalize(&self.directory).map_err(error)? != self.directory {
            return Err("math_corpus_symlink".into());
        }
        let payload = serde_json::to_string(declarations).map_err(error)?;
        let signed = serde_json::to_vec(
            &serde_json::json!({"payload":payload,"signature":self.signature(key,&payload)}),
        )
        .map_err(error)?;
        if signed.len() <= 32 * 1024 * 1024 {
            let mut temp = tempfile::NamedTempFile::new_in(&self.directory).map_err(error)?;
            temp.write_all(&signed).map_err(error)?;
            temp.persist(path).map_err(error)?;
        }
        Ok(())
    }
    pub fn declarations(&self, source: &Source) -> Vec<Declaration> {
        let key = digest(
            format!(
                "math-retrieval-index.v4\0{}\0{}",
                self.implementation, source.sha256
            )
            .as_bytes(),
        );
        let path = self.directory.join(format!("{key}.json"));
        if let Some(cached) = self.load(&path, &key) {
            return cached;
        }
        let declarations = searchable(&source.source);
        let _ = self.store(&path, &key, &declarations);
        declarations
    }
}
