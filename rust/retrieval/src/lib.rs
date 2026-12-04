//! Freeze installed Lean package identities for reproducible local retrieval.
mod additive;
mod aliases;
pub mod cache;
mod concepts;
mod declarations;
mod packet;
pub mod search;
pub use files::single_text;
mod files;
mod goal;
mod headers;
mod notation;
mod premises;
mod query;
mod shape;
mod specialization;
mod syntax;
pub use declarations::searchable;
mod installed;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const SCHEMA: &str = "deepscientist.math.retrieval-corpus.v1";
const ALGORITHM: &str = "installed-lexical-v1-codepoint";
pub const FREEZE_USAGE: &str =
    "Usage: theorem-os freeze-retrieval --workspace DIR --scope PACKAGE --output NEW_FILE";
fn compare(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn optional<'de, D, T>(reader: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(reader).map(Some)
}
fn nullable<'de, D, T>(reader: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(reader)
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Identity {
    path: String,
    sha256: String,
    bytes: u64,
}
fn identity(path: &str, bytes: &[u8]) -> Identity {
    Identity {
        path: path.into(),
        sha256: format!("{:x}", Sha256::digest(bytes)),
        bytes: bytes.len() as u64,
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    identity: Identity,
    package_name: String,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    package_revision: Option<String>,
    source_module: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    path: String,
    #[serde(deserialize_with = "nullable")]
    identity: Option<Identity>,
}
fn environment(root: &Path, package_root: Option<&str>, path: &str) -> Result<Option<Identity>> {
    let file = files::source_file(root, package_root, path)?;
    match files::read(&file) {
        Ok(bytes) => Ok(Some(identity(path, &bytes))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(error(e)),
    }
}
fn relative(s: &str) -> bool {
    s.encode_utf16().count() <= 1024
        && !s.contains('\\')
        && s.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
fn length(s: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&s.encode_utf16().count())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Corpus {
    schema: String,
    algorithm: String,
    policy: Value,
    scopes: Vec<String>,
    environment: Vec<Environment>,
    sources: Vec<Entry>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    origin_sha256: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    project_subdirectory: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    package_source_root: Option<String>,
    #[serde(
        default,
        deserialize_with = "optional",
        skip_serializing_if = "Option::is_none"
    )]
    implementation: Option<Implementation>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Implementation {
    sha256: String,
    bytes: u64,
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_identity(id: &Identity) -> bool {
    relative(&id.path) && valid_digest(&id.sha256) && id.bytes <= MAX_BYTES
}

impl Corpus {
    fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA
            || self.algorithm != ALGORITHM
            || self.policy != installed::policy()
            || !(1..=2).contains(&self.scopes.len())
            || self.scopes.iter().any(|s| !length(s, 1, 128))
            || !(2..=9).contains(&self.environment.len())
            || self.sources.is_empty()
            || self
                .origin_sha256
                .as_ref()
                .is_some_and(|s| !valid_digest(s))
            || self
                .project_subdirectory
                .as_ref()
                .is_some_and(|s| !relative(s))
            || self
                .package_source_root
                .as_ref()
                .is_some_and(|s| !Path::new(s).is_absolute())
            || self.implementation.as_ref().is_some_and(|i| {
                !valid_digest(&i.sha256) || !(1..=256 * 1024 * 1024).contains(&i.bytes)
            })
            || self.environment.iter().any(|e| {
                !relative(&e.path) || e.identity.as_ref().is_some_and(|id| !valid_identity(id))
            })
            || self.sources.iter().any(|e| {
                !valid_identity(&e.identity)
                    || !length(&e.package_name, 1, 256)
                    || e.package_revision
                        .as_ref()
                        .is_some_and(|s| !length(s, 0, 256))
                    || !length(&e.source_module, 1, 1024)
            })
        {
            return Err("math_corpus_invalid_manifest".into());
        }
        if self
            .sources
            .iter()
            .map(|e| &e.identity.path)
            .collect::<HashSet<_>>()
            .len()
            != self.sources.len()
            || self
                .environment
                .iter()
                .map(|e| &e.path)
                .collect::<HashSet<_>>()
                .len()
                != self.environment.len()
            || self.scopes.iter().collect::<HashSet<_>>().len() != self.scopes.len()
        {
            return Err("math_corpus_duplicate_entry".into());
        }
        let present = |p: &str| {
            self.environment
                .iter()
                .any(|e| e.path == p && e.identity.is_some())
        };
        if !present("lean-toolchain")
            || !present("lake-manifest.json")
            || (self.package_source_root.is_some() && !present(".lake/package-overrides.json"))
        {
            return Err("math_corpus_environment_missing".into());
        }
        for entry in &self.sources {
            let rest = entry
                .identity
                .path
                .strip_prefix(".lake/packages/")
                .ok_or("math_corpus_source_outside_packages")?;
            if !installed::allowed(rest) {
                return Err("math_corpus_source_excluded".into());
            }
        }
        Ok(())
    }
    fn check_environment(&self, root: &Path) -> Result<()> {
        for e in &self.environment {
            if environment(root, self.package_source_root.as_deref(), &e.path)? != e.identity {
                return Err("math_corpus_environment_changed".into());
            }
        }
        Ok(())
    }
    fn collect(root: &Path, scopes: Vec<String>) -> Result<Self> {
        let (sources, paths) = installed::capture(root, &scopes)?;
        let mut paths: Vec<_> = paths.into_iter().collect();
        paths.sort_by(|a, b| compare(a, b));
        let environment = paths
            .into_iter()
            .map(|path| {
                Ok(Environment {
                    identity: environment(root, None, &path)?,
                    path,
                })
            })
            .collect::<Result<_>>()?;
        let corpus = Self {
            schema: SCHEMA.into(),
            algorithm: ALGORITHM.into(),
            policy: installed::policy(),
            scopes,
            environment,
            sources,
            origin_sha256: None,
            project_subdirectory: None,
            package_source_root: None,
            implementation: None,
        };
        corpus.validate()?;
        Ok(corpus)
    }
    fn recheck(&self, root: &Path) -> Result<()> {
        let (recaptured, _) = installed::capture(root, &self.scopes)?;
        if recaptured != self.sources {
            return Err("math_corpus_capture_changed".into());
        }
        self.check_environment(root)
    }
    fn capture(root: &Path, scopes: Vec<String>) -> Result<Self> {
        let mut corpus = Self::collect(root, scopes)?;
        corpus.recheck(root)?;
        corpus
            .sources
            .sort_by(|a, b| compare(&a.identity.path, &b.identity.path));
        Ok(corpus)
    }
}

pub fn freeze(args: &[String]) -> Result<Value> {
    let (mut workspace, mut scopes, mut output) = (None, Vec::new(), None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if !matches!(key, "--workspace" | "--scope" | "--output") {
            return Err(format!("Unknown argument: {key}"));
        }
        let value = inline
            .or_else(|| {
                args.next()
                    .map(String::as_str)
                    .filter(|s| !s.starts_with('-'))
            })
            .ok_or(FREEZE_USAGE)?;
        match key {
            "--workspace" => workspace = Some(value),
            "--output" => output = Some(value),
            _ => scopes.push(value.to_owned()),
        };
    }
    let root = workspace.filter(|s| !s.is_empty()).ok_or(FREEZE_USAGE)?;
    let destination = output.filter(|s| !s.is_empty()).ok_or(FREEZE_USAGE)?;
    if scopes.is_empty() {
        return Err(FREEZE_USAGE.into());
    }
    let corpus = Corpus::capture(&fs::canonicalize(root).map_err(error)?, scopes)?;
    let mut value = serde_json::to_value(&corpus).map_err(error)?;
    value.sort_all_objects();
    let bytes = serde_json::to_vec(&value).map_err(error)?;
    let path = files::normalize(&std::env::current_dir().map_err(error)?.join(destination));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .map_err(error)?;
    file.write_all(&bytes).map_err(error)?;
    file.set_permissions(fs::Permissions::from_mode(0o400))
        .map_err(error)?;
    file.sync_all().map_err(error)?;
    drop(file);
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path.parent().ok_or("invalid output path")?)
        .and_then(|dir| dir.sync_all())
        .map_err(error)?;
    Ok(
        json!({"path":path,"sha256":format!("{:x}",Sha256::digest(&bytes)),"sourceFiles":corpus.sources.len(),"solverInvoked":false}),
    )
}

/// Open a new scanner for each lookup. Every source is checked against its frozen
/// digest, including files that do not contribute any matches.
pub struct Scanner {
    root: std::path::PathBuf,
    package_root: Option<String>,
    project_subdirectory: Option<String>,
    entries: std::vec::IntoIter<Entry>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub source_file: String,
    pub source_module: String,
    pub package_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_revision: Option<String>,
    pub source: String,
    pub sha256: String,
}

pub fn capture(root: &Path, scopes: Vec<String>) -> Result<Value> {
    let corpus = Corpus::capture(&fs::canonicalize(root).map_err(error)?, scopes)?;
    serde_json::to_value(corpus).map_err(error)
}

impl Scanner {
    pub fn open(root: &Path, manifest: &str) -> Result<Self> {
        let corpus: Corpus = serde_json::from_str(manifest).map_err(error)?;
        corpus.validate()?;
        let root = fs::canonicalize(root)
            .map_err(error)?
            .join(corpus.project_subdirectory.as_deref().unwrap_or(""));
        if fs::canonicalize(&root).map_err(error)? != root {
            return Err("math_corpus_project_path_invalid".into());
        }
        corpus.check_environment(&root)?;
        Ok(Self {
            root,
            package_root: corpus.package_source_root,
            project_subdirectory: corpus.project_subdirectory,
            entries: corpus.sources.into_iter(),
        })
    }
    pub fn next_source(&mut self) -> Result<Option<Source>> {
        let Some(entry) = self.entries.next() else {
            return Ok(None);
        };
        let id = entry.identity;
        let file = files::source_file(&self.root, self.package_root.as_deref(), &id.path)?;
        let bytes = files::read(&file).map_err(error)?;
        if bytes.len() as u64 != id.bytes || format!("{:x}", Sha256::digest(&bytes)) != id.sha256 {
            return Err("math_corpus_source_changed".into());
        }
        let source = files::utf8(&bytes)?.to_owned();
        let source_file = if self.package_root.is_some() {
            file.to_str().ok_or("math_corpus_invalid_file")?.into()
        } else if let Some(dir) = &self.project_subdirectory {
            format!("{dir}/{}", id.path)
        } else {
            id.path
        };
        Ok(Some(Source {
            source_file,
            source_module: entry.source_module,
            package_name: entry.package_name,
            package_revision: entry.package_revision,
            source,
            sha256: id.sha256,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The publication pass must detect a change to either the set of files, a
    /// selected file, its dependency revision or the project configuration.
    #[test]
    fn rejects_changes_before_publication() {
        for mutation in ["source", "scope", "revision", "toolchain"] {
            let fixture = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(fixture.path()).unwrap();
            let pkg = root.join(".lake/packages/offline");
            fs::create_dir_all(&pkg).unwrap();
            let file = pkg.join("Core.lean");
            let manifest = root.join("lake-manifest.json");
            let toolchain = root.join("lean-toolchain");
            let dependency =
                |rev: &str| json!({"packages":[{"name":"offline","rev":rev}]}).to_string();
            fs::write(&file, "theorem test : True := by trivial").unwrap();
            fs::write(&toolchain, "fixture").unwrap();
            fs::write(&manifest, dependency("r1")).unwrap();
            let corpus = Corpus::collect(&root, vec!["offline".into()]).unwrap();
            match mutation {
                "source" => fs::write(file, "opaque replaced : Nat := 0"),
                "scope" => fs::write(pkg.join("Extra.lean"), "opaque extra : Nat := 0"),
                "revision" => fs::write(manifest, dependency("r2")),
                _ => fs::write(toolchain, "other"),
            }
            .unwrap();
            assert_eq!(
                corpus.recheck(&root).unwrap_err(),
                if mutation == "toolchain" {
                    "math_corpus_environment_changed"
                } else {
                    "math_corpus_capture_changed"
                }
            );
        }
    }
}
