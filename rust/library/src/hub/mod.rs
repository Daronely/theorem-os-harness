//! Offline transport validation of a HuggingMath directory or ZIP.
mod archive;
mod client;
mod export;
mod imports;
mod manifest;
mod sources;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

type Files = BTreeMap<String, Vec<u8>>;
type Result<T> = std::result::Result<T, String>;
const MAX_FILES: usize = 512;
const MAX_TOTAL: usize = 32 << 20;
const MAX_ZIP: usize = 40 << 20;
fn limit(name: &str) -> usize {
    if name == "manifest.json" {
        1 << 20
    } else {
        4 << 20
    }
}
fn check(ok: bool, reason: impl AsRef<str>) -> Result<()> {
    if !ok {
        return Err(format!("huggingmath_bundle_{}", reason.as_ref()));
    }
    Ok(())
}
fn text(bytes: &[u8]) -> Result<&str> {
    let raw = std::str::from_utf8(bytes)
        .map_err(|_| "The encoded data was not valid for encoding utf-8")?;
    check(!raw.contains('\0'), "nul_text")?;
    Ok(raw)
}
fn path_name(name: &str) -> Result<()> {
    check(
        name.len() <= 255
            && name.split('/').all(|p| {
                p.as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    && p.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-')
                    })
            }),
        format!("unsafe_path:{name}"),
    )
}
fn directory(root: &Path) -> Result<Files> {
    let mut dirs = vec![String::new()];
    let mut files = Files::new();
    let mut total = 0;
    while let Some(relative) = dirs.pop() {
        let dir = root.join(&relative);
        crate::io::canonical(&dir)?;
        for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let entry_name = entry.file_name();
            let name = entry_name
                .to_str()
                .ok_or("huggingmath_bundle_unsafe_path")?;
            let name = if relative.is_empty() {
                name.to_owned()
            } else {
                format!("{relative}/{name}")
            };
            path_name(&name)?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            if kind.is_dir() {
                dirs.push(name);
                continue;
            }
            check(kind.is_file(), "special_or_symlink_file")?;
            let bytes = crate::io::bytes(&entry.path(), limit(&name))?;
            total += bytes.len();
            check(
                total <= MAX_TOTAL && files.len() <= MAX_FILES,
                "bundle_too_large",
            )?;
            files.insert(name, bytes);
        }
    }
    Ok(files)
}
fn load(input: &Path) -> Result<(Files, Option<Vec<u8>>)> {
    let path = crate::io::resolve(input)?;
    let stat = fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
    check(stat.is_file() || stat.is_dir(), "special_or_symlink_file")?;
    if stat.is_file() {
        let bytes = crate::io::bytes(&path, MAX_ZIP)?;
        Ok((archive::read(&bytes)?, Some(bytes)))
    } else {
        Ok((directory(&path)?, None))
    }
}
fn preview_bundle(input: &Path) -> Result<(Value, Vec<u8>, String)> {
    let (files, archived) = load(input)?;
    let digest = manifest::validate(&files)?;
    let manifest = manifest::json_document(&files["manifest.json"])?;
    let zip = match archived {
        Some(bytes) => bytes,
        None => archive::write(&files)?,
    };
    Ok((manifest, zip, digest))
}
pub fn validate(input: &Path) -> Result<Value> {
    let (files, archived) = load(input)?;
    let digest = manifest::validate(&files)?;
    let size = archived.map_or_else(
        || {
            22 + files
                .iter()
                .map(|(name, data)| 76 + 2 * name.len() + data.len())
                .sum::<usize>()
        },
        |bytes| bytes.len(),
    );
    check(size <= MAX_ZIP, "zip_too_large")?;
    Ok(json!({"valid":true,"bundleDigest":digest,"zipBytes":size}))
}
pub fn command(args: &[String]) -> Result<u8> {
    if args.is_empty()
        || args.iter().any(|s| s == "--help")
        || matches!(args[0].as_str(), "help" | "-h")
    {
        print!("{}", include_str!("help.txt"));
        return Ok(0);
    }
    let mode = args.first().map(String::as_str);
    let mut values = std::collections::HashMap::new();
    let mut declarations = Vec::new();
    let mut args = args.iter().skip(1).map(String::as_str);
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(
            key,
            "--state"
                | "--result"
                | "--metadata"
                | "--output"
                | "--declaration"
                | "--bundle"
                | "--url"
                | "--username"
                | "--password-env"
                | "--profile"
                | "--owner"
                | "--import"
        ) {
            return Err(format!("Unknown option '{key}'"));
        }
        let value = inline
            .or_else(|| args.next())
            .filter(|v| !v.starts_with("--"))
            .ok_or_else(|| format!("Option '{key} <value>' argument missing"))?;
        if key == "--declaration" {
            declarations.push(value.to_owned());
        } else {
            values.insert(key, value);
        }
    }
    let required = |key: &str| {
        values
            .get(key)
            .copied()
            .filter(|v| !crate::trim(v).is_empty())
            .map(Path::new)
            .ok_or_else(|| format!("{key} is required"))
    };
    let result = match mode {
        Some("export") => export::run(
            required("--state")?,
            required("--result")?,
            required("--metadata")?,
            required("--output")?,
            &declarations,
        )?,
        Some("validate") => validate(required("--bundle")?)?,
        Some("login") => imports::login(
            required("--url")?.to_str().unwrap(),
            required("--username")?.to_str().unwrap(),
            required("--password-env")?.to_str().unwrap(),
            required("--profile")?,
        )?,
        Some("preview") => imports::preview(
            required("--bundle")?,
            required("--profile")?,
            values.get("--owner").copied(),
            required("--output")?,
        )?,
        Some("apply" | "record") => imports::reconcile(
            required("--import")?,
            required("--profile")?,
            mode == Some("apply"),
        )?,
        _ => return Err(format!("Unknown hub command: {}", mode.unwrap_or(""))),
    };
    println!("{result}");
    Ok(0)
}
