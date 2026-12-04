//! Enumerate the selected Lake dependencies using the installed-corpus policy.
use super::{Entry, Result, error, files, identity};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const EXCLUDED: &[&str] = &[
    ".git",
    ".lake",
    "bench",
    "benchmark",
    "benchmarks",
    "build",
    "challenge",
    "challenges",
    "comparator",
    "comparators",
    "example",
    "examples",
    "lakefile",
    "solution",
    "solutions",
    "submission",
    "submissions",
    "test",
    "tests",
    "workspacetest",
    "workspacetests",
];
pub fn policy() -> Value {
    json!({"maxScopes":2,"version":2,"maxSourceFilesPerPackage":null,"maxDiscoveredFilesPerPackage":null,"maxFileBytes":super::MAX_BYTES,
        "maxBytesPerPackage":null,"excludedPathSegments":EXCLUDED,"selection":"breadth-first-codepoint-then-relative-path",
        "ranking":"lexical-score-desc-name-module-path-codepoint","defaultResultLimit":15,"maxResultLimit":64})
}
fn excluded(name: &str) -> bool {
    let lower = name.to_lowercase();
    EXCLUDED.contains(&lower.strip_suffix(".lean").unwrap_or(&lower))
}
pub fn allowed(relative: &str) -> bool {
    relative.ends_with(".lean") && !relative.split('/').any(excluded)
}
fn canonical_name(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}
fn repository(url: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)(?:^@?|github\.com[/:])([a-z0-9_.-]+/[a-z0-9_.-]+)$").unwrap()
    });
    let url = url.trim();
    let end = if url.to_ascii_lowercase().ends_with(".git") {
        url.len() - 4
    } else {
        url.len()
    };
    RE.captures(url[..end].trim_end_matches('/'))
        .map(|c| c[1].to_ascii_lowercase())
}
struct Package {
    name: String,
    rev: String,
    url: Option<String>,
    subdir: Option<String>,
}
fn inventory(root: &Path) -> Vec<Package> {
    let Ok(bytes) = fs::read(root.join("lake-manifest.json")) else {
        return vec![];
    };
    if bytes.len() > 2 * 1024 * 1024 {
        return vec![];
    }
    let Ok(manifest) = serde_json::from_slice::<Value>(&bytes) else {
        return vec![];
    };
    manifest
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let s = |key: &str| {
                p.get(key)?
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            };
            Some(Package {
                name: s("name")?,
                rev: s("rev")?,
                url: s("url"),
                subdir: s("subDir"),
            })
        })
        .collect()
}
fn safe_dir(dir: &str) -> Option<PathBuf> {
    let normalized = files::normalize(Path::new(dir));
    (!normalized.is_absolute() && !normalized.starts_with("..")).then_some(normalized)
}
fn source_root(root: &Path, package: &Package) -> Result<(PathBuf, String)> {
    let missing = "installed_package_source_missing";
    let lake = root.join(".lake");
    if fs::canonicalize(&lake).ok().as_ref() != Some(&lake) {
        return Err(missing.into());
    }
    let packages = fs::canonicalize(lake.join("packages")).map_err(|_| missing)?;
    let repository = package
        .url
        .as_deref()
        .and_then(repository)
        .unwrap_or_default();
    let acceptable = [
        canonical_name(&package.name),
        canonical_name(repository.rsplit('/').next().unwrap_or_default()),
    ];
    let mut entries = fs::read_dir(&packages)
        .map_err(|_| missing)?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(error)?;
    entries.sort_by_key(|e| e.file_name());
    let dir = entries
        .into_iter()
        .find(|entry| {
            entry.file_type().is_ok_and(|f| f.is_dir())
                && acceptable.contains(&canonical_name(&entry.file_name().to_string_lossy()))
        })
        .ok_or(missing)?;
    let mut path = dir.path();
    if let Some(subdir) = &package.subdir {
        path.push(safe_dir(subdir).ok_or(missing)?);
    }
    if fs::canonicalize(&path).ok().as_ref() != Some(&path)
        || !path.is_dir()
        || !path.starts_with(&packages)
        || path == packages
    {
        return Err(missing.into());
    }
    let relative = path
        .strip_prefix(&packages)
        .unwrap()
        .to_str()
        .ok_or(missing)?;
    let logical = format!(".lake/packages/{relative}");
    Ok((path, logical))
}
fn module_directories(root: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(root.join("lakefile.toml")) else {
        return vec![];
    };
    if text.len() > 256 * 1024 {
        return vec![];
    }
    let Ok(data) = toml::from_str::<toml::Value>(&text) else {
        return vec![];
    };
    let mut dirs: Vec<_> = data
        .get("lean_lib")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|lib| {
            let s = lib.get("srcDir")?.as_str()?.trim();
            if s.is_empty() {
                return None;
            }
            let normalized = safe_dir(s)?;
            let mut name = normalized.to_str()?.to_owned();
            if s.ends_with('/') && !name.is_empty() {
                name.push('/');
            }
            Some(name)
        })
        .collect();
    dirs.sort_by_key(|v| std::cmp::Reverse(v.encode_utf16().count()));
    dirs
}
fn lean_files(root: &Path) -> Result<Vec<String>> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(error)? {
            let entry = entry.map_err(error)?;
            let name = entry.file_name();
            let name = name.to_str().ok_or("installed_corpus_source_invalid")?;
            if excluded(name) {
                continue;
            }
            let ty = entry.file_type().map_err(error)?;
            if ty.is_dir() {
                dirs.push(entry.path());
            } else if ty.is_file() && name.ends_with(".lean") {
                files.push(
                    entry
                        .path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
    }
    files.sort_by(|a, b| super::compare(a, b));
    Ok(files)
}

/// Keep only identities across the two passes, so large checkouts fit in memory.
pub fn capture(root: &Path, scopes: &[String]) -> Result<(Vec<Entry>, BTreeSet<String>)> {
    if !(1..=2).contains(&scopes.len())
        || scopes.iter().collect::<HashSet<_>>().len() != scopes.len()
    {
        return Err("installed_corpus_invalid_scopes".into());
    }
    let packages = inventory(root);
    let mut entries = Vec::new();
    let mut env: BTreeSet<_> = [
        "lean-toolchain",
        "lake-manifest.json",
        "lakefile.lean",
        "lakefile.toml",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    for scope in scopes {
        let name = canonical_name(scope.rsplit('/').next().unwrap_or(scope));
        let repo = repository(scope);
        let package = packages
            .iter()
            .find(|p| {
                canonical_name(&p.name) == name
                    || (repo.is_some() && p.url.as_deref().and_then(repository) == repo)
            })
            .ok_or("installed_corpus_package_missing")?;
        let (dir, logical) = source_root(root, package)?;
        let source_dirs = module_directories(&dir);
        for file in lean_files(&dir)? {
            for config in ["lakefile.lean", "lakefile.toml"] {
                env.insert(format!("{logical}/{config}"));
            }
            let module = source_dirs.iter().find(|d| {
                d.is_empty()
                    || file == **d
                    || file
                        .strip_prefix(d.as_str())
                        .is_some_and(|s| s.starts_with('/'))
            });
            let stem = match module.filter(|s| !s.is_empty()) {
                Some(d) => file[d.len()..].trim_start_matches('/'),
                None => file.strip_prefix("src/").unwrap_or(&file),
            };
            let bytes = files::read(&dir.join(&file)).map_err(error)?;
            let text = files::utf8(&bytes)?;
            entries.push(Entry {
                identity: identity(&format!("{logical}/{file}"), text.as_bytes()),
                package_name: package.name.clone(),
                package_revision: Some(package.rev.clone()),
                source_module: stem.strip_suffix(".lean").unwrap().replace('/', "."),
            });
        }
    }
    Ok((entries, env))
}
