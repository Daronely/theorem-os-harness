//! Run closed-term queries in a private snapshot of a mapped worker project.
use crate::{
    artifacts,
    configuration::{FILES, canonical, canonical_json, identity},
    environment::Env,
    sealed, sources, type_query,
    worker::{self, Cancellation},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink},
    path::Path,
    time::Duration,
};

type Result<T> = std::result::Result<T, String>;
type FileIdentity = (u64, u64, u64, u32, i64, i64, i64, i64);
const MAX_TYPE: usize = 24_000;
pub struct Query<'a> {
    pub file: &'a str,
    pub context: &'a str,
    pub ty: &'a str,
    pub term: Option<&'a str>,
}
fn hash(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn read(file: &Path, limit: u64) -> Result<(Vec<u8>, FileIdentity)> {
    canonical(file)?;
    let err = |e: std::io::Error| e.to_string();
    let mut fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)
        .map_err(err)?;
    let before = fd.metadata().map_err(err)?;
    if !before.is_file() || before.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if before.len() > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let mut bytes = Vec::new();
    (&mut fd)
        .take(before.len().saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(err)?;
    let key = identity(&before);
    let current = file.symlink_metadata().map_err(err)?;
    if key != identity(&fd.metadata().map_err(err)?)
        || key != identity(&current)
        || current.nlink() != 1
        || before.len() != bytes.len() as u64
    {
        return Err("math_runtime_integrity".into());
    }
    Ok((bytes, key))
}
fn write(file: &Path, data: &str) -> Result<()> {
    canonical(file)?;
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(file.parent().ok_or("math_path_invalid")?)
        .map_err(|e| e.to_string())?;
    OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
        .and_then(|mut f| f.write_all(data.as_bytes()))
        .map_err(|e| e.to_string())
}
fn modules(root: &Path, file: &str) -> Result<Vec<Value>> {
    let modules = sources::graph(
        root.to_str().ok_or("math_path_invalid")?,
        &[file.to_owned()],
    )?;
    Ok(modules
        .into_iter()
        .map(|m| json!({"file":m.file,"sourceRoot":m.source_root,"module":m.module}))
        .collect())
}
fn config_files(root: &Path) -> Vec<&'static str> {
    FILES
        .iter()
        .copied()
        .filter(|f| root.join(f).exists())
        .collect()
}
struct Source {
    file: String,
    key: FileIdentity,
    digest: String,
    source: String,
}
fn assert_sources(project: &Path, sources: &[Source]) -> Result<()> {
    for s in sources {
        let (bytes, key) = read(&project.join(&s.file), 4_000_000)?;
        if s.key != key || s.digest != hash(bytes) {
            return Err("math_type_diagnostics_source_changed".into());
        }
    }
    Ok(())
}
// The clone is newly created. Its only package tree is the already verified worker mount.
fn bind_packages(clone: &Path, packages: &Path) -> Result<()> {
    let lake = clone.join(".lake");
    canonical(&lake)?;
    fs::create_dir_all(&lake).map_err(|e| e.to_string())?;
    let tree = lake.join("packages");
    if packages.exists() {
        let root = packages.canonicalize().map_err(|e| e.to_string())?;
        if !root.is_dir() {
            return Err("math_lean_packages_not_directory".into());
        }
        symlink(root, &tree).map_err(|e| e.to_string())?;
    }
    write_overrides(clone)
}
pub fn write_overrides(clone: &Path) -> Result<()> {
    let lake = clone.join(".lake");
    let tree = lake.join("packages");
    let manifest = clone.join("lake-manifest.json");
    if manifest.exists() {
        let v: Value =
            serde_json::from_slice(&read(&manifest, 4_000_000)?.0).map_err(|e| e.to_string())?;
        let mut packages = v["packages"]
            .as_array()
            .ok_or("math_invalid_package_name")?
            .clone();
        for pkg in &mut packages {
            let raw = pkg["name"].as_str().ok_or("math_invalid_package_name")?;
            let name = raw
                .strip_prefix('«')
                .and_then(|s| s.strip_suffix('»'))
                .filter(|s| !s.is_empty())
                .unwrap_or(raw);
            if matches!(name, "" | "." | "..") || name.contains(['/', '\\', '\0']) {
                return Err("math_invalid_package_name".into());
            }
            let dir = tree.join(name);
            pkg["type"] = "path".into();
            pkg["dir"] = json!(dir);
        }
        write(
            &lake.join("package-overrides.json"),
            &format!("{}\n", json!({"schemaVersion":"1.2.0","packages":packages})),
        )?;
    }
    Ok(())
}

pub async fn check(
    project: &Path,
    q: Query<'_>,
    host: Env,
    timeout: Option<Duration>,
    cancel: Cancellation,
    progress: impl Fn(&str),
) -> Result<Value> {
    if q.ty.trim_matches(crate::space).is_empty()
        || q.ty.len() > MAX_TYPE
        || q.context.trim_matches(crate::space).is_empty()
        || q.context.encode_utf16().count() > 1000
        || q.term
            .is_some_and(|s| s.trim_matches(crate::space).is_empty() || s.len() > 12000)
    {
        return Err("math_type_diagnostics_input_invalid".into());
    }
    let prepared = worker::resolve(project, &host).await?;
    let mut environment = json!({"environmentDigest":prepared.digest});
    if let Some(ref tool) = prepared.tool {
        environment["toolIdentity"] = json!(tool);
    }
    let graph = modules(project, q.file)?;
    let configs = config_files(project);
    let snapshot = graph
        .iter()
        .map(|m| m["file"].as_str().unwrap())
        .chain(configs.iter().copied())
        .map(|file| {
            let (bytes, key) = read(&project.join(file), 4_000_000)?;
            Ok(Source {
                file: file.to_owned(),
                key,
                digest: hash(&bytes),
                source: String::from_utf8_lossy(&bytes).into_owned(),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let files: Vec<Value> = snapshot
        .iter()
        .map(|s| json!({"file":s.file,"digest":s.digest}))
        .collect();
    let source_digest = hash(canonical_json(&json!(files)));
    let projection = type_query::projection(
        &json!({"files":snapshot.iter().map(|s|json!({"file":s.file,"source":s.source})).collect::<Vec<_>>(),
        "modules":graph,"file":q.file,"context":q.context,"type":q.ty,"expression":q.term}),
    )?;
    let uuid = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let relative = format!(".lake/type-diagnostics/{}", uuid.trim());
    let directory = project.join(&relative);
    canonical(&directory)?;
    let mkdir = |path: &Path, recursive: bool| {
        DirBuilder::new()
            .mode(0o700)
            .recursive(recursive)
            .create(path)
            .map_err(|e| e.to_string())
    };
    mkdir(directory.parent().unwrap(), true)?;
    mkdir(&directory, false)?;
    let clone = directory.join("project");
    mkdir(&clone, false)?;
    for file in projection["files"].as_array().unwrap() {
        write(
            &clone.join(file["file"].as_str().unwrap()),
            file["source"].as_str().unwrap(),
        )?;
    }
    assert_sources(project, &snapshot)?;
    let default_packages = project.join(".lake/packages");
    let binding = prepared.binding.as_ref();
    bind_packages(
        &clone,
        binding.map_or(default_packages.as_path(), |b| b.root.as_path()),
    )?;
    let verify = || match binding {
        Some(b) => sealed::verify(project, &b.descriptor, &b.root, b.mapped),
        None => Ok(()),
    };
    verify()?;
    if let Some(original) = binding {
        let clone_binding = crate::health::Binding::resolve(&prepared.env, &clone)?
            .ok_or("math_type_diagnostics_environment_changed")?;
        if clone_binding.mapped != original.mapped
            || clone_binding.descriptor["identity"] != original.descriptor["identity"]
        {
            return Err("math_type_diagnostics_environment_changed".into());
        }
    }
    let query = projection["query"].as_str().unwrap();
    let commands = projection["commands"].as_str().unwrap();
    write(&clone.join(query), commands)?;
    let mut report = worker::files(
        &clone,
        &[query.into()],
        host.clone(),
        timeout,
        cancel.clone(),
        progress,
    )
    .await?;
    let aborted = cancel.stopped() || report["aborted"] == true;
    report["aborted"] = aborted.into();

    assert_sources(project, &snapshot)?;
    if project.canonicalize().ok().as_deref() != Some(project)
        || graph != modules(project, q.file)?
        || configs != config_files(project)
        || prepared.digest != worker::resolve(project, &host).await?.digest
    {
        return Err("math_type_diagnostics_environment_or_sources_changed".into());
    }
    verify()?;
    let evidence = if q.term.is_some() {
        "advisory-application-elaboration"
    } else {
        "advisory-type-elaboration"
    };
    let mut manifest = json!({"schema":"theoremos.lean-type-diagnostics.v1","authority":evidence,"proofAcceptance":"not-assessed","sourceDigest":source_digest,
        "projectionDigest":projection["digest"],"queryDigest":hash(commands),"files":files,"context":q.context,"requestedType":q.ty,"environment":environment,"diagnostics":report});
    if let Some(term) = q.term {
        manifest["requestedExpression"] = term.into();
        report["expression"] = term.into();
    }
    if report["exitCode"] == 0 && report["timedOut"] != true && !aborted {
        let value: Value = serde_json::from_slice(
            &read(
                &clone.join(projection["output"].as_str().unwrap()),
                u64::MAX,
            )?
            .0,
        )
        .map_err(|e| e.to_string())?;
        let ty = value["type"]
            .as_str()
            .filter(|s| !s.trim_matches(crate::space).is_empty() && s.len() <= MAX_TYPE)
            .ok_or("math_type_diagnostics_export_invalid")?;
        manifest["elaboratedType"] = ty.into();
        report["type"] = ty.into();
        if q.term.is_some() {
            let constants = value["constants"]
                .as_array()
                .filter(|v| {
                    v.len() <= 4096
                        && v.iter()
                            .all(|c| c.as_str().is_some_and(|s| s.encode_utf16().count() <= 1000))
                })
                .ok_or("math_type_diagnostics_export_invalid")?;
            manifest["constants"] = json!(constants);
            report["constants"] = json!(constants);
        }
    }
    let encoded = canonical_json(&manifest);
    artifacts::save(&directory.join("manifest.json"), &encoded)?;
    report["status"] = if report["type"].is_string() {
        "elaborated"
    } else {
        "failed"
    }
    .into();
    report["sourceSnapshotDigest"] = source_digest.into();
    report["projectionDigest"] = projection["digest"].clone();
    report["context"] = q.context.into();
    report["sourceFiles"] = files.into();
    report["environment"] = environment;
    report["artifact"] = json!({"path":format!("{relative}/manifest.json"),"digest":hash(encoded)});
    for r in report["diagnosticArtifacts"]
        .as_array_mut()
        .ok_or("missing diagnostic artifacts")?
    {
        r["path"] = format!(
            "{relative}/project/{}",
            r["path"]
                .as_str()
                .ok_or("missing diagnostic artifact path")?
        )
        .into();
    }
    report["evidence"] = evidence.into();
    report["proofAcceptance"] = "not-assessed".into();
    Ok(report)
}
