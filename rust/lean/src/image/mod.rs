//! Inputs and fingerprints shared by prepared proof environments and portable seeds.
mod custodian;
pub use custodian::{enable_native_holder, native_custodian};
mod holder;
mod prepare;
pub mod seed;
pub use prepare::{Mounted, open, open_bounded, open_sources_bounded, warm};

use crate::{
    configuration::{canonical_json, configuration},
    snapshot::{self, Input},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub const HELPER: &str = include_str!("../../../../resources/mathSealedEnvironmentHelper.py");
pub const METADATA: &str = ".deepscientist-proof-environment.json";
const ROOT_ENV: &str = "THEOREMOS_PROOF_ENVIRONMENT_ROOT";

fn root() -> PathBuf {
    env::var_os(ROOT_ENV)
        .filter(|path| !path.is_empty())
        .map_or_else(|| PathBuf::from("/var/tmp"), PathBuf::from)
}

pub fn cache_root() -> PathBuf {
    root().join(format!("theoremos-proof-environments-{}", unsafe {
        libc::getuid()
    }))
}

pub fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn json_hash(value: &Value) -> String {
    hash(canonical_json(value))
}
pub struct Inventory {
    pub inputs: Vec<Input>,
    pub config: Value,
    pub bytes: u64,
    pub fingerprint: String,
}
impl Inventory {
    pub fn capture(
        project: &Path,
        packages: &Path,
        source_only: bool,
        helper: &str,
        checkpoint: &mut impl FnMut() -> Result<(), String>,
    ) -> Result<Self, String> {
        let config = configuration(project)?;
        let inputs = snapshot::inputs(packages, source_only, checkpoint)?;
        let mut records = Vec::new();
        let mut bytes = 0;
        for file in &inputs {
            checkpoint()?;
            if file.relative == Path::new(METADATA) {
                return Err("Reserved proof environment metadata path.".into());
            }
            if file
                .relative
                .to_string_lossy()
                .split(['\\', '/'])
                .any(|s| matches!(s, "" | "." | ".." | "Solution.lean"))
            {
                return Err("Lean probe snapshot contains an unauthorized path.".into());
            }
            let m = fs::symlink_metadata(&file.source).map_err(|e| e.to_string())?;
            bytes += m.len();
            let id = snapshot::stamp(&m);
            let mut record = json!(file);
            record["identities"] = json!([id.split(':').collect::<Vec<_>>()]);
            records.push(record);
        }
        let mut value = json!({"helper":hash(helper),"config":config,"sourceCacheRoot":packages,"inputs":records});
        if source_only {
            value["contents"] = "sources".into();
        }
        let fingerprint = json_hash(&value);
        Ok(Self {
            inputs,
            config,
            bytes,
            fingerprint,
        })
    }
}
pub fn content_digest(files: &[Value]) -> Result<String, String> {
    let mut records = Vec::with_capacity(files.len());
    for f in files {
        records.push(json!({"path":f["path"].as_str().ok_or("Missing snapshot path")?,"digest":f["digest"],"mode":0o400 | (f["mode"].as_u64().ok_or("Missing snapshot mode")?&0o111)}));
    }
    records.sort_by(|a, b| {
        a["path"]
            .as_str()
            .unwrap()
            .encode_utf16()
            .cmp(b["path"].as_str().unwrap().encode_utf16())
    });
    Ok(json_hash(&json!(records)))
}
