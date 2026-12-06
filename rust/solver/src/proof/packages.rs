//! Resolve proof dependencies from a frozen Lake manifest.
//! The verifier can use pinned sources, a sealed image, or a host-authorized compiled cache.
use super::{Result, checkpoint::Snapshot, hash, imports, string};
use crate::statement::packages;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const UNSUPPORTED: &str = "native_proof_package_layout_unsupported";
const BINDING: &str = "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT";
const COMPILED: &str = "nativeMathlibImage";

mod layout;
struct Library {
    roots: Vec<String>,
    globs: Vec<String>,
    source_only: bool,
    setup: Option<Value>,
    source: PathBuf,
}

pub struct MathlibImage {
    packages: packages::Packages,
}

pub struct InstalledMathlib {
    descriptor: Value,
}

impl InstalledMathlib {
    pub fn identity(&self) -> &Value {
        &self.descriptor["identity"]
    }

    pub fn bind(&self, env: &mut theoremos_lean::environment::Env) {
        env.insert(COMPILED.into(), self.descriptor.to_string().into());
    }
}

fn installed_identity(root: &Path, manifest: &[u8], names: &[String]) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(b"theoremos.installed-mathlib.v1\0");
    digest.update(manifest);
    for name in names {
        // Host-authorized artifacts stay on disk. Include their metadata in the
        // binding so cache replacement invalidates acceptance and resume.
        let build = root.join(name).join(".lake/build/lib/lean");
        digest.update(name.as_bytes());
        if !build.try_exists().map_err(|err| err.to_string())? {
            continue;
        }
        if build.canonicalize().ok().as_ref() != Some(&build) {
            return Err(UNSUPPORTED.into());
        }
        let mut remaining = vec![build];
        while let Some(dir) = remaining.pop() {
            digest.update(
                dir.strip_prefix(root)
                    .unwrap()
                    .as_os_str()
                    .as_encoded_bytes(),
            );
            let mut entries = fs::read_dir(&dir)
                .map_err(|err| err.to_string())?
                .collect::<std::io::Result<Vec<_>>>()
                .map_err(|err| err.to_string())?;
            entries.sort_unstable_by_key(|entry| entry.file_name());
            for entry in entries {
                let meta = entry.metadata().map_err(|err| err.to_string())?;
                if meta.is_dir() {
                    remaining.push(entry.path());
                } else if meta.is_file() {
                    digest.update(entry.file_name().as_encoded_bytes());
                    for value in [
                        meta.dev(),
                        meta.ino(),
                        meta.len(),
                        meta.mtime() as u64,
                        meta.mtime_nsec() as u64,
                        meta.ctime() as u64,
                        meta.ctime_nsec() as u64,
                    ] {
                        digest.update(value.to_le_bytes());
                    }
                } else {
                    return Err(UNSUPPORTED.into());
                }
            }
        }
    }
    Ok(format!("{:x}", digest.finalize()))
}

pub(super) fn open_installed(
    project: &Path,
    workspace: &Path,
    env: &Value,
) -> Result<Option<InstalledMathlib>> {
    let Some(roots) = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"].as_str() else {
        return Ok(None);
    };
    let bytes = fs::read(project.join("lake-manifest.json")).map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let names = package_names(&manifest)?;
    for configured in roots
        .split(':')
        .map(str::trim)
        .filter(|root| !root.is_empty())
    {
        let Ok(root) = Path::new(configured).canonicalize() else {
            continue;
        };
        if root.starts_with(workspace)
            || theoremos_lean::packages::verified_cache(project, project, configured).as_ref()
                != Some(&root)
            || !root
                .join("mathlib/.lake/build/lib/lean/Mathlib.olean")
                .is_file()
            || names.iter().any(|name| {
                let package = root.join(name);
                package.canonicalize().ok().as_ref() != Some(&package)
            })
        {
            continue;
        }
        let meta = fs::metadata(&root).map_err(|e| e.to_string())?;
        let identity = installed_identity(&root, &bytes, &names)?;
        return Ok(Some(InstalledMathlib {
            descriptor: json!({
                "mode": "installed", "rootPath": root, "identity": identity,
                "manifestHash": hash(&bytes), "device": meta.dev().to_string(),
                "inode": meta.ino().to_string(),
            }),
        }));
    }
    Ok(None)
}

impl MathlibImage {
    pub fn identity(&self) -> &Value {
        self.packages.identity()
    }

    pub fn bind(&self, env: &mut theoremos_lean::environment::Env) {
        env.insert(
            COMPILED.into(),
            self.packages.descriptor().to_string().into(),
        );
    }
}

pub(super) async fn open_mathlib(
    project: &Path,
    cache: &Path,
    env: &Value,
    timeout: Duration,
) -> Result<MathlibImage> {
    let roots = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"].as_str()
        .filter(|value| !value.trim().is_empty())
        .ok_or("Full Mathlib requires an installed package tree authorized by DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS.")?;
    let scratch = tempfile::tempdir().map_err(|e| e.to_string())?;
    let start = Instant::now();
    let remaining = || {
        if timeout.is_zero() {
            Ok(Duration::ZERO)
        } else {
            timeout
                .checked_sub(start.elapsed())
                .filter(|left| !left.is_zero())
                .ok_or_else(|| "math_preparation_stopped".to_owned())
        }
    };
    let packages = packages::open_in(
        project,
        project,
        scratch.path(),
        cache,
        roots,
        packages::Image::Compiled {
            seed: env["DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED"]
                .as_str()
                .filter(|seed| !seed.is_empty()),
        },
        &remaining,
    )
    .await?
    .ok_or(UNSUPPORTED)?;
    if !packages
        .sealed_root()
        .join("mathlib/.lake/build/lib/lean/Mathlib.olean")
        .is_file()
    {
        return Err("The authorized Lean 4.36 cache is missing Mathlib.olean.".into());
    }
    Ok(MathlibImage { packages })
}

pub(super) struct Compiled {
    pub(crate) root: fs::File,
    pub(crate) search: String,
    pub(crate) identity: Value,
    pub(crate) installed: bool,
}

pub(super) fn compiled(project: &Path, env: &Value) -> Result<Option<Compiled>> {
    let Some(descriptor) = env[COMPILED].as_str() else {
        return Ok(None);
    };
    let bytes = fs::read(project.join("lake-manifest.json")).map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let names = package_names(&manifest)?;
    let binding =
        theoremos_lean::environment::Env::from_iter([(BINDING.into(), descriptor.into())]);
    let descriptor: Value = serde_json::from_str(descriptor).map_err(|e| e.to_string())?;
    let installed = descriptor["mode"] == "installed";
    let (root, identity) = if installed {
        let root = PathBuf::from(string(&descriptor, "rootPath")?);
        let authorized = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
            .as_str()
            .unwrap_or("");
        if descriptor["manifestHash"] != hash(&bytes)
            || !authorized
                .split(':')
                .map(str::trim)
                .any(|p| !p.is_empty() && fs::canonicalize(p).ok().as_ref() == Some(&root))
            || theoremos_lean::packages::verified_cache(
                project,
                project,
                root.to_str().ok_or(UNSUPPORTED)?,
            )
            .as_ref()
                != Some(&root)
        {
            return Err(UNSUPPORTED.into());
        }
        (root, string(&descriptor, "identity")?.to_owned())
    } else {
        theoremos_lean::health::verified_packages(project, &binding)?.ok_or(UNSUPPORTED)?
    };
    let root_path = root;
    let root = fs::File::open(&root_path).map_err(|e| e.to_string())?;
    let meta = root.metadata().map_err(|e| e.to_string())?;
    let number = |key| {
        descriptor[key]
            .as_str()
            .and_then(|value| value.parse::<u64>().ok())
    };
    if number("device") != Some(meta.dev()) || number("inode") != Some(meta.ino()) {
        return Err(UNSUPPORTED.into());
    }
    if installed && installed_identity(&root_path, &bytes, &names)? != identity {
        return Err("math_installed_packages_changed".into());
    }
    let mut search = "LEAN_PATH=/workspace/.lake".to_owned();
    for name in names {
        search.push_str(&format!(
            ":/workspace/.lake/packages/{name}/.lake/build/lib/lean"
        ));
    }
    Ok(Some(Compiled {
        root,
        search,
        identity: identity.into(),
        installed,
    }))
}

fn package_names(manifest: &Value) -> Result<Vec<String>> {
    manifest["packages"]
        .as_array()
        .ok_or(UNSUPPORTED)?
        .iter()
        .map(|row| {
            let raw = string(row, "name")?;
            let name = raw
                .strip_prefix('«')
                .and_then(|s| s.strip_suffix('»'))
                .unwrap_or(raw);
            if !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || name.is_empty()
            {
                return Err(UNSUPPORTED.into());
            }
            Ok(name.to_owned())
        })
        .collect()
}
impl Library {
    fn contains(&self, name: &str) -> bool {
        let child_of = |parent: &str| {
            name.strip_prefix(parent)
                .is_some_and(|s| s.starts_with('.'))
        };
        self.roots.iter().any(|root| root == name || child_of(root))
            || self.globs.iter().any(|glob| match glob.strip_suffix(".+") {
                Some(root) => child_of(root),
                None => match glob.strip_suffix(".*") {
                    Some(root) => root == name || child_of(root),
                    None => glob == name,
                },
            })
    }
}
fn simple_libraries(image: &packages::Packages, manifest: &Value) -> Result<Vec<Library>> {
    let mut libs = Vec::new();
    for package in manifest["packages"].as_array().ok_or(UNSUPPORTED)? {
        let raw_name = string(package, "name")?;
        let name = raw_name
            .strip_prefix('«')
            .and_then(|name| name.strip_suffix('»'))
            .unwrap_or(raw_name);
        let root = Path::new(name);
        if package.get("configFile").is_none_or(Value::is_null)
            && image.verified_source(&root.join("lakefile.lean")).is_some()
        {
            return Err(UNSUPPORTED.into());
        }
        if package
            .get("configFile")
            .and_then(Value::as_str)
            .is_some_and(|f| f != "lakefile.toml")
        {
            return Err(UNSUPPORTED.into());
        }
        let config: toml::Table = toml::from_str(
            &fs::read_to_string(
                image
                    .verified_source(&root.join("lakefile.toml"))
                    .ok_or(UNSUPPORTED)?,
            )
            .map_err(|_| UNSUPPORTED)?,
        )
        .map_err(|_| UNSUPPORTED)?;
        // Compiling with the pinned lean executable reproduces default Lake libraries.
        // Custom elaborator arguments, plugins and build targets need their Lake build.
        if !config.keys().all(|key| {
            matches!(
                key.as_str(),
                "name"
                    | "version"
                    | "description"
                    | "license"
                    | "keywords"
                    | "homepage"
                    | "defaultTargets"
                    | "require"
                    | "srcDir"
                    | "lean_lib"
            )
        }) {
            return Err(UNSUPPORTED.into());
        }
        for lib in config
            .get("lean_lib")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
        {
            let module = lib
                .get("name")
                .and_then(toml::Value::as_str)
                .filter(|name| imports::external_module(name))
                .ok_or(UNSUPPORTED)?;
            if !lib.as_table().is_some_and(|table| {
                table
                    .keys()
                    .all(|key| matches!(key.as_str(), "name" | "srcDir"))
            }) {
                return Err(UNSUPPORTED.into());
            }
            let mut source = root.to_owned();
            for dir in [config.get("srcDir"), lib.get("srcDir")]
                .into_iter()
                .flatten()
            {
                let dir = dir.as_str().ok_or(UNSUPPORTED)?;
                if dir == "." {
                    continue;
                }
                if !Path::new(dir)
                    .components()
                    .all(|c| matches!(c, Component::Normal(_)))
                {
                    return Err(UNSUPPORTED.into());
                }
                source.push(dir);
            }
            libs.push(Library {
                roots: vec![module.into()],
                globs: vec![],
                source_only: true,
                setup: None,
                source,
            });
        }
    }
    Ok(libs)
}

fn add_imports(source: &str, pending: &mut Vec<String>) -> Result<()> {
    for import in theoremos_lean::header::header(source)?.imports {
        if !imports::compiler_module(&import.name)
            && !import.name.starts_with("Submission.Library.")
        {
            pending.push(import.name);
        }
    }
    Ok(())
}

pub(super) enum LoadError {
    Environment(String),
    CandidateImport(String),
}

impl From<String> for LoadError {
    fn from(message: String) -> Self {
        Self::Environment(message)
    }
}

impl From<LoadError> for String {
    fn from(error: LoadError) -> Self {
        match error {
            LoadError::Environment(message) | LoadError::CandidateImport(message) => message,
        }
    }
}

pub(super) async fn load(
    problem: &Value,
    snapshot: &mut Snapshot,
    env: &Value,
    compiled: Option<&Compiled>,
    timeout: Duration,
) -> std::result::Result<Option<Value>, LoadError> {
    if let Some(image) = compiled {
        return Ok(Some(image.identity.clone()));
    }
    let started = Instant::now();
    let remaining = || {
        if timeout.is_zero() {
            Ok(Duration::ZERO)
        } else {
            timeout
                .checked_sub(started.elapsed())
                .filter(|v| !v.is_zero())
                .ok_or_else(|| "math_proof_check_timeout".to_owned())
        }
    };
    let project = snapshot.project.path();
    let workspace =
        Path::new(string(problem, "workspace")?).join(string(problem, "projectRelative")?);
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let trusted_caches = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
        .as_str()
        .unwrap_or("");
    let Some(image) = packages::open(
        project,
        &workspace,
        temp.path(),
        trusted_caches,
        true,
        &remaining,
    )
    .await?
    else {
        return Ok(None);
    };
    let manifest: Value = serde_json::from_slice(
        &fs::read(project.join("lake-manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let libs = match simple_libraries(&image, &manifest) {
        Ok(libs) => libs,
        Err(_) => {
            layout::read(
                &image,
                project,
                &manifest,
                (&snapshot.toolchain, env),
                remaining()?,
            )
            .await?
        }
    };
    let mut frozen = Vec::new();
    add_imports(
        string(&problem["contract"], "formalStatement")?,
        &mut frozen,
    )?;
    for module in snapshot.modules.values() {
        add_imports(module, &mut frozen)?;
    }
    let candidate = theoremos_lean::header::header(&snapshot.source)?
        .imports
        .into_iter()
        .map(|import| import.name)
        .filter(|name| {
            if problem.get("lakeProject").is_some() {
                imports::external_module(name) && !name.starts_with("Submission.Library.")
            } else {
                name == "Mathlib" || name.starts_with("Mathlib.")
            }
        })
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    // Resolve frozen dependencies first, so a candidate cannot turn an environment
    // problem in the original task into a rejected proof.
    for (mut pending, candidate) in [(frozen, false), (candidate, true)] {
        while let Some(name) = pending.pop() {
            remaining()?;
            if !seen.insert(name.clone()) {
                continue;
            }
            let unsupported = || {
                let message = format!("{UNSUPPORTED}: {name}");
                if candidate {
                    LoadError::CandidateImport(message)
                } else {
                    LoadError::Environment(message)
                }
            };
            if candidate && name == "Mathlib" {
                return Err(LoadError::CandidateImport(
                    "Use explicit Mathlib modules for this task. The full Mathlib import requires a sealed compiled image."
                        .into(),
                ));
            }
            if !imports::external_module(&name) {
                return Err(unsupported());
            }
            let file = format!("{}.lean", name.replace('.', "/"));
            let mut matches = libs
                .iter()
                .filter(|lib| lib.contains(&name))
                .filter_map(|lib| {
                    image
                        .verified_source(&lib.source.join(&file))
                        .map(|path| (lib, path))
                });
            let (lib, path) = matches.next().ok_or_else(unsupported)?;
            if matches.next().is_some() || !lib.source_only {
                return Err(unsupported());
            }
            if let Some(setup) = &lib.setup {
                let mut setup = setup.clone();
                setup["name"] = name.into();
                snapshot.module_setups.insert(file.clone(), setup);
            }
            let source = fs::read_to_string(path).map_err(|e| e.to_string())?;
            add_imports(&source, &mut pending)?;
            snapshot.modules.insert(file, source);
        }
    }
    // The mount receipt also measures generated cache artifacts. Kernel replay consumes
    // the lockfile and verified sources, so its reusable identity covers precisely those.
    let mut sources = seen
        .into_iter()
        .map(|name| {
            let file = format!("{}.lean", name.replace('.', "/"));
            let digest = hash(&snapshot.modules[&file]);
            (file, digest)
        })
        .collect::<Vec<_>>();
    sources.sort();
    let mut identity = serde_json::json!([
        problem["trustedFiles"]["lean-toolchain"],
        problem["trustedFiles"]["lakefile.toml"],
        problem["trustedFiles"]["lake-manifest.json"],
        sources
    ]);
    if !snapshot.module_setups.is_empty() {
        identity
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!(snapshot.module_setups));
    }
    Ok(Some(
        hash(serde_json::to_vec(&identity).map_err(|e| e.to_string())?).into(),
    ))
}
