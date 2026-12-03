//! Snapshot files in the original checkout or its disposable projection.
use crate::{
    io,
    knowledge::{LIMIT, Result, archive::digest_json},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, fs, os::unix::fs::MetadataExt, path::Path};
use theoremos_lean::configuration::FILES;

pub(super) struct Source {
    pub bytes: Vec<u8>,
    pub digest: String,
    identity: (u64, u64, u32, u64, i64, i64, i64, i64),
}
pub(super) struct Snapshot {
    pub files: HashMap<String, Source>,
    pub sources: Value,
    pub configuration: Value,
    pub digest: String,
}
impl Snapshot {
    pub fn read(root: &Path) -> Result<Self> {
        let mut files = HashMap::new();
        let mut total = 0;
        let mut add = |file: &str| -> Result<Value> {
            let absolute = root.join(file);
            io::canonical(&absolute)?;
            let bytes = io::bytes(&absolute, 16 << 20)?;
            std::str::from_utf8(&bytes)
                .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
            let digest = format!("{:x}", Sha256::digest(&bytes));
            let meta = fs::symlink_metadata(&absolute).map_err(|e| e.to_string())?;
            let identity = (
                meta.dev(),
                meta.ino(),
                meta.mode(),
                meta.len(),
                meta.ctime(),
                meta.ctime_nsec(),
                meta.mtime(),
                meta.mtime_nsec(),
            );
            total += bytes.len();
            if total > LIMIT || files.len() >= 4096 {
                return Err("math_knowledge_enrichment_sources_too_large".into());
            }
            let id = json!({"file":file,"digest":digest,"bytes":bytes.len()});
            files.insert(
                file.to_owned(),
                Source {
                    bytes,
                    digest,
                    identity,
                },
            );
            Ok(id)
        };
        let mut dirs = vec![root.to_owned()];
        let mut n_dirs = 1;
        let mut sources = Vec::new();
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with('.') {
                    continue;
                }
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_symlink() {
                    return Err("math_knowledge_enrichment_source_linked".into());
                }
                if kind.is_dir() {
                    n_dirs += 1;
                    if n_dirs > 4096 {
                        return Err("math_knowledge_enrichment_sources_too_large".into());
                    }
                    dirs.push(entry.path());
                    continue;
                }
                if kind.is_file() && name.ends_with(".lean") && name != "Solution.lean" {
                    let path = entry.path();
                    let file = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .ok_or("math_path_invalid")?;
                    if file != "lakefile.lean" {
                        sources.push(add(file)?)
                    }
                }
            }
        }
        sources.sort_by(|a, b| {
            a["file"]
                .as_str()
                .unwrap()
                .encode_utf16()
                .cmp(b["file"].as_str().unwrap().encode_utf16())
        });
        let configuration = FILES
            .iter()
            .map(|file| {
                let path = root.join(file);
                io::canonical(&path)?;
                if super::super::exists(&path)? {
                    add(file)
                } else {
                    Ok(json!({"file":file,"digest":null,"bytes":0}))
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let digest = digest_json(&json!({"sources":sources,"configuration":configuration}));
        Ok(Self {
            files,
            sources: json!(sources),
            configuration: json!(configuration),
            digest,
        })
    }
    pub fn unchanged(&self, project: &Path) -> Result<()> {
        let current = Self::read(project)?;
        if current.digest != self.digest
            || self.files.iter().any(|(name, file)| {
                current
                    .files
                    .get(name)
                    .is_none_or(|now| now.identity != file.identity)
            })
        {
            return Err("math_knowledge_enrichment_sources_changed".into());
        }
        Ok(())
    }
}
