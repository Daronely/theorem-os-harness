//! Recompute the dependency configuration recorded in a sealed image.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    fs::{self, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path},
};

type Result<T> = std::result::Result<T, String>;
pub const FILES: &[&str] = &[
    "lean-toolchain",
    "lakefile.toml",
    "lakefile.lean",
    "lake-manifest.json",
    ".lake/package-overrides.json",
];
pub fn lakefile(project: &Path) -> Option<&'static str> {
    ["lakefile.toml", "lakefile.lean"]
        .into_iter()
        .find(|name| project.join(name).is_file())
}
fn index(key: &str) -> Option<u32> {
    key.parse::<u32>()
        .ok()
        .filter(|v| *v != u32::MAX && v.to_string() == key)
}
fn order(a: &str, b: &str) -> Ordering {
    match (index(a), index(b)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.encode_utf16().cmp(b.encode_utf16()),
    }
}
fn encode(value: &Value, dst: &mut String, compare: fn(&str, &str) -> Ordering) {
    match value {
        Value::Object(map) => {
            let mut keys = map.keys().collect::<Vec<_>>();
            keys.sort_unstable_by(|a, b| compare(a, b));
            dst.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i != 0 {
                    dst.push(',');
                }
                dst.push_str(&json!(k).to_string());
                dst.push(':');
                encode(&map[k], dst, compare);
            }
            dst.push('}');
        }
        Value::Array(items) => {
            dst.push('[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    dst.push(',');
                }
                encode(item, dst, compare);
            }
            dst.push(']');
        }
        Value::Number(n) => dst.push_str(ryu_js::Buffer::new().format_finite(n.as_f64().unwrap())),
        v => dst.push_str(&v.to_string()),
    }
}
fn valid_toml(value: &toml::Value) -> bool {
    match value {
        toml::Value::Datetime(_) => false,
        toml::Value::Float(n) => n.is_finite(),
        toml::Value::Integer(n) => n.unsigned_abs() <= 9_007_199_254_740_991,
        toml::Value::Table(table) => table.values().all(valid_toml),
        toml::Value::Array(items) => items.iter().all(valid_toml),
        _ => true,
    }
}
pub fn canonical_json(value: &Value) -> String {
    let mut text = String::new();
    encode(value, &mut text, order);
    text
}
/// Host library registries sign JSON ordered by Unicode scalar value, including numeric-looking keys.
pub fn canonical_library_json(value: &Value) -> String {
    let mut text = String::new();
    encode(value, &mut text, str::cmp);
    text
}
fn config_digest(file: &str, bytes: &[u8]) -> Result<String> {
    let text = String::from_utf8_lossy(bytes);
    let config = if file == "lakefile.toml" {
        let mut table: toml::Table = toml::from_str(&text).map_err(|e| e.to_string())?;
        table.remove("name");
        let v = toml::Value::Table(table);
        if !valid_toml(&v) {
            return Err("math_runtime_invalid_json".into());
        }
        serde_json::to_value(v).map_err(|e| e.to_string())?
    } else {
        let mut v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if let Some(obj) = v.as_object_mut() {
            obj.shift_remove("name");
            v
        } else {
            // Object rest in the historic reader enumerates array indices.
            match v {
                Value::Array(items) => Value::Object(
                    items
                        .into_iter()
                        .enumerate()
                        .map(|(i, v)| (i.to_string(), v))
                        .collect(),
                ),
                Value::String(s) => Value::Object(
                    s.chars()
                        .enumerate()
                        .map(|(i, c)| (i.to_string(), json!(c)))
                        .collect(),
                ),
                Value::Null => return Err("Invalid Lake manifest".into()),
                _ => json!({}),
            }
        }
    };
    Ok(format!("{:x}", Sha256::digest(canonical_json(&config))))
}
pub(crate) fn identity(m: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}
pub fn canonical(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || path
            .components()
            .collect::<std::path::PathBuf>()
            .as_os_str()
            != path.as_os_str()
    {
        return Err("math_path_invalid".into());
    }
    for p in path.ancestors() {
        match fs::symlink_metadata(p) {
            Ok(_) if fs::canonicalize(p).ok().as_deref() == Some(p) => return Ok(()),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("math_path_invalid".into())
}
fn entry(root: &Path, relative: &str) -> Result<Value> {
    let file = root.join(relative);
    let parsed = matches!(relative, "lakefile.toml" | "lake-manifest.json");
    if !parsed {
        canonical(&file)?;
    }
    let mut fd = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&file)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Value::Null),
        Err(e) => return Err(e.to_string()),
    };
    let before = fd.metadata().map_err(|e| e.to_string())?;
    let limit = if parsed {
        16 * 1024 * 1024
    } else {
        8 * 1024 * 1024 * 1024
    };
    if !before.is_file() || (parsed && before.nlink() != 1) {
        return Err("math_runtime_integrity".into());
    }
    if before.len() > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let mut limited = (&mut fd).take(limit + 1);
    let (bytes, digest) = if parsed {
        let mut bytes = Vec::new();
        limited.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        (bytes.len() as u64, config_digest(relative, &bytes)?)
    } else {
        let mut hash = Sha256::new();
        let bytes = io::copy(&mut limited, &mut hash).map_err(|e| e.to_string())?;
        (bytes, format!("{:x}", hash.finalize()))
    };
    let current = file.symlink_metadata().map_err(|e| e.to_string())?;
    if bytes != before.len()
        || identity(&before) != identity(&fd.metadata().map_err(|e| e.to_string())?)
        || identity(&before) != identity(&current)
        || (parsed && current.nlink() != 1)
    {
        return Err("math_runtime_integrity".into());
    }
    Ok(json!(digest))
}
pub fn configuration(root: &Path) -> Result<Value> {
    canonical(root)?;
    let mut out = json!({});
    for file in FILES {
        out[*file] = entry(root, file)?;
    }
    Ok(out)
}
