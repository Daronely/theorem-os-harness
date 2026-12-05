//! Freeze the native CLI and build the headless runtime for compatibility manifests.
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ffi::CString;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const INPUTS: &[&str] = &[
    "bun.lock",
    "package.json",
    "tsconfig.json",
    "extraction.json",
    "scripts/build.ts",
    "bin/math.ts",
    "scripts/mathematics/searchLean.ts",
];
const TREES: &[&str] = &["src", "scripts", "bin", "resources", "skills"];
const BUNDLES: &[(&str, &str)] = &[
    ("math-solver", "scripts/mathematics/runMathProof.ts"),
    ("search-lean", "scripts/mathematics/searchLean.ts"),
    ("check-lean", "scripts/mathematics/checkLean.ts"),
];
const RESOURCES: &[&str] = &[
    "openai-cartier-support/environment.json",
    "openai-character-support/environment.json",
    "theorem-os-library/search-data.json",
];
const DESKTOP: &[&str] = &["electron", "react", "react-dom", "@office-ai/platform"];
const NATIVE_MANIFEST: &str = "theorem-os.native-build-manifest.v1";

pub(crate) fn resolve(input: &Path) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for part in std::env::current_dir()?.join(input).components() {
        if part == Component::ParentDir {
            path.pop();
        } else {
            path.push(part);
        }
    }
    Ok(path)
}

// Check the nearest existing ancestor without allowing even a dangling symlink.
pub(crate) fn canonical(path: &Path) -> Result<()> {
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Ok(_) if fs::canonicalize(parent).ok().as_deref() != Some(parent) => {
                return Err("math_path_invalid".into());
            }
            Ok(_) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err("math_path_invalid".into())
}

static PACKAGE_ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) fn set_package_root(root: &Path) -> std::result::Result<(), String> {
    let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
    PACKAGE_ROOT
        .set(root)
        .map_err(|_| "Package directory is already set".into())
}

pub(crate) fn root(explicit: Option<&str>) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        let path = resolve(Path::new(dir))?;
        canonical(&path)?;
        return Ok(path);
    }
    checkout()?.ok_or_else(|| "Cannot locate the TheoremOS checkout. Use --root DIRECTORY.".into())
}

pub(crate) fn is_checkout(root: &Path) -> bool {
    root.join("extraction.json").is_file() && root.join("scripts/build.ts").is_file()
}

fn checkout() -> Result<Option<PathBuf>> {
    if let Some(root) = PACKAGE_ROOT.get() {
        return Ok(Some(root.clone()));
    }
    for start in [std::env::current_dir()?, std::env::current_exe()?] {
        if let Some(dir) = start.ancestors().find(|p| is_checkout(p)) {
            return Ok(Some(dir.to_owned()));
        }
    }
    Ok(None)
}

pub(crate) fn native_root() -> Result<PathBuf> {
    if let Some(root) = checkout()? {
        return Ok(root);
    }
    let executable = fs::canonicalize("/proc/self/exe")?;
    Ok(executable
        .parent()
        .ok_or("Invalid executable path")?
        .to_owned())
}

fn identity(s: &Metadata) -> (u64, u64, u32, u64, i64, i64, i64, i64) {
    (
        s.dev(),
        s.ino(),
        s.mode(),
        s.len(),
        s.mtime(),
        s.mtime_nsec(),
        s.ctime(),
        s.ctime_nsec(),
    )
}

pub(crate) fn build_file(file: &Path, name: &Path) -> Result<Value> {
    canonical(file)?;
    let mut fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)?;
    let stat = fd.metadata()?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err("math_build_file_invalid".into());
    }
    let mut hasher = Sha256::new();
    let bytes = io::copy(&mut fd, &mut hasher)?;
    if identity(&fd.metadata()?) != identity(&stat)
        || identity(&file.symlink_metadata()?) != identity(&stat)
    {
        return Err("math_build_file_changed".into());
    }
    Ok(json!({"path":name, "bytes":bytes, "sha256":format!("{:x}",hasher.finalize())}))
}

/// Recompute the identities the host freezes in a v1 build manifest.
pub(crate) fn verify_manifest(path: &Path, root: &Path) -> Result<Vec<u8>> {
    canonical(path)?;
    if path.metadata()?.mode() & 0o222 != 0 {
        return Err("math_build_manifest_not_frozen".into());
    }
    let bytes = crate::edit::read(path, u64::MAX)?;
    let m: Value = serde_json::from_slice(&bytes)?;
    let bundle_root = root.join("out/main");
    let keys = [
        "schema",
        "buildId",
        "startedAt",
        "finishedAt",
        "source",
        "bundleRoot",
        "bundles",
    ];
    let valid = m
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
        && m["schema"] == "deepscientist.math.build-manifest.v1"
        && m["buildId"].as_str().is_some_and(|id| {
            regex::Regex::new(r"(?i)^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$")
                .unwrap()
                .is_match(id)
        })
        && ["startedAt", "finishedAt"].iter().all(|k| {
            m[k].as_str().is_some_and(|s| {
                s.ends_with('Z') && chrono::DateTime::parse_from_rfc3339(s).is_ok()
            })
        })
        && m["bundles"]
            .as_array()
            .is_some_and(|b| b.len() == BUNDLES.len());
    if !valid {
        return Err("math_build_manifest_invalid".into());
    }
    if m["source"]["root"] != json!(root) || m["bundleRoot"] != json!(bundle_root) {
        return Err("math_build_manifest_identity".into());
    }
    if source(root)? != m["source"] {
        return Err("math_build_source_changed".into());
    }
    for (name, _) in BUNDLES {
        let file = bundle_root.join(format!("{name}.js"));
        let expected = m["bundles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["path"] == json!(file))
            .ok_or("math_build_manifest_identity")?;
        if &build_file(&file, &file)? != expected {
            return Err("math_build_artifact_changed".into());
        }
    }
    Ok(bytes)
}

fn native_runtime() -> Result<Value> {
    // Use the running image, even if the package has since replaced its executable.
    let mut image = File::open("/proc/self/exe")?;
    let before = image.metadata()?;
    let mut hasher = Sha256::new();
    let bytes = io::copy(&mut image, &mut hasher)?;
    if identity(&before) != identity(&image.metadata()?) || bytes != before.len() {
        return Err("math_build_file_changed".into());
    }
    Ok(json!({"bytes":bytes,"sha256":format!("{:x}",hasher.finalize())}))
}

pub(crate) fn is_native_manifest(path: &Path) -> bool {
    crate::edit::read(path, 4096)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|doc| doc["schema"] == NATIVE_MANIFEST)
}

pub(crate) fn verify_solver_manifest(path: &Path, root: &Path) -> Result<Vec<u8>> {
    if !is_native_manifest(path) {
        return verify_manifest(path, root);
    }
    canonical(path)?;
    if path.metadata()?.mode() & 0o222 != 0 {
        return Err("math_build_manifest_not_frozen".into());
    }
    let bytes = crate::edit::read(path, 4096)?;
    let doc: Value = serde_json::from_slice(&bytes)?;
    if doc["sourceRoot"] != json!(root) {
        return Err("math_build_manifest_identity".into());
    }
    let id = doc["buildId"]
        .as_str()
        .ok_or("math_build_manifest_invalid")?;
    if !regex::Regex::new(r"^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$")?.is_match(id)
        || doc.as_object().is_none_or(|fields| fields.len() != 4)
        || doc["schema"] != NATIVE_MANIFEST
    {
        return Err("math_build_manifest_invalid".into());
    }
    if doc["runtime"] != native_runtime()? {
        return Err("math_build_artifact_changed".into());
    }
    Ok(bytes)
}

fn collect(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    canonical(dir)?;
    for entry in dir.read_dir()? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Err("math_build_source_symlink".into());
        }
        if kind.is_dir() {
            collect(&entry.path(), paths)?;
        } else if kind.is_file() {
            paths.push(entry.path());
        } else {
            return Err("math_build_source_invalid".into());
        }
    }
    Ok(())
}

fn source(root: &Path) -> Result<Value> {
    let mut paths: Vec<_> = INPUTS.iter().map(|p| root.join(p)).collect();
    for tree in TREES {
        let dir = root.join(tree);
        if dir.try_exists()? {
            collect(&dir, &mut paths)?;
        }
    }
    // JS's default sort orders UTF-16 code units, including supplementary characters.
    paths.sort_by(|a, b| {
        a.to_string_lossy()
            .encode_utf16()
            .cmp(b.to_string_lossy().encode_utf16())
    });
    paths.dedup();
    let inputs: Vec<_> = paths
        .iter()
        .map(|p| build_file(p, p))
        .collect::<Result<_>>()?;
    let provenance: Value = serde_json::from_slice(&fs::read(root.join("extraction.json"))?)?;
    let commit = provenance["sourceCommit"]
        .as_str()
        .ok_or("math_build_source_invalid")?;
    if provenance["schema"] != "deepscientist.math.extraction.v1"
        || !(40..=64).contains(&commit.len())
        || !commit
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err("math_build_source_invalid".into());
    }
    Ok(json!({"root":root,"commit":commit,"submodules":[],"inputs":inputs}))
}

fn compile(root: &Path, output: &Path, native: Option<&str>) -> Result<()> {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        other => other,
    };
    let platform = std::env::consts::OS;
    let compiler = root.join(format!(
        "node_modules/@esbuild/{platform}-{arch}/bin/esbuild"
    ));
    let meta = output.join("metafile.json");
    let mut command = Command::new(&compiler);
    command.current_dir(root).args([
        "--bundle",
        "--platform=node",
        "--format=cjs",
        "--loader:.py=text",
        "--loader:.lean=text",
        "--tsconfig=tsconfig.json",
        "--log-level=warning",
    ]);
    command
        .arg(format!("--outdir={}", output.display()))
        .arg(format!("--metafile={}", meta.display()));
    for (name, entry) in BUNDLES {
        command.arg(format!("{name}={entry}"));
    }
    let mut resource_digests = serde_json::Map::new();
    for name in RESOURCES {
        let relative = Path::new("resources").join(name);
        let bytes = fs::read(root.join(&relative))?;
        let target = output.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        write_frozen(&target, &bytes, 0o444)?;
        resource_digests.insert(
            (*name).into(),
            format!("{:x}", Sha256::digest(&bytes)).into(),
        );
    }
    command.arg(format!(
        "--define:__THEOREMOS_RESOURCE_DIGESTS__={}",
        Value::Object(resource_digests)
    ));
    if let Some(hash) = native {
        command.arg(format!(
            "--define:__THEOREMOS_NATIVE_PROCESS_SHA256__=\"{hash}\""
        ));
    }
    // Reject these import edges in the input graph, including unused modules
    // and package subpaths. Never ship the external references as runtime stubs.
    for package in DESKTOP {
        command.arg(format!("--external:{package}"));
    }
    let status = command
        .status()
        .map_err(|e| format!("{}: {e}", compiler.display()))?;
    if !status.success() {
        return Err(format!("esbuild failed ({status})").into());
    }
    let graph: Value = serde_json::from_slice(&fs::read(&meta)?)?;
    for input in graph["inputs"]
        .as_object()
        .ok_or("Invalid esbuild metafile")?
        .values()
    {
        for import in input["imports"]
            .as_array()
            .ok_or("Invalid esbuild imports")?
        {
            let path = import["path"]
                .as_str()
                .ok_or("Invalid esbuild import path")?;
            if DESKTOP.iter().any(|p| {
                path == *p
                    || path
                        .strip_prefix(p)
                        .is_some_and(|rest| rest.starts_with('/'))
            }) {
                return Err(format!("Desktop dependency is forbidden: {path}").into());
            }
        }
    }
    fs::remove_file(meta)?;
    Ok(())
}

fn write_frozen(file: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let mut fd = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(file)?;
    fd.write_all(bytes)?;
    fd.set_permissions(Permissions::from_mode(mode))?;
    fd.sync_all()?;
    Ok(())
}

fn publish_bundle(staging: &Path, out: &Path) -> Result<()> {
    // On a rebuild, exchange the whole directory. Readers see either old or new
    // binaries, and the temporary directory guard removes the displaced generation.
    if let Err(e) = fs::rename(staging, out) {
        if !matches!(e.raw_os_error(), Some(libc::ENOTEMPTY | libc::EEXIST)) {
            return Err(e.into());
        }
        let old = CString::new(staging.as_os_str().as_bytes())?;
        let new = CString::new(out.as_os_str().as_bytes())?;
        // SAFETY: both paths are NUL-terminated live buffers for this call.
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                old.as_ptr(),
                libc::AT_FDCWD,
                new.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        } != 0
        {
            return Err(io::Error::last_os_error().into());
        }
    }
    Ok(())
}

fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub(crate) fn build(args: &[String]) -> Result<Value> {
    let option = |name: &str| -> Result<Option<&str>> {
        args.iter()
            .position(|a| a == name)
            .map(|i| {
                args.get(i + 1)
                    .filter(|v| !v.is_empty() && !v.starts_with("--"))
                    .map(String::as_str)
                    .ok_or_else(|| format!("Missing value for {name}").into())
            })
            .transpose()
    };
    let addon = option("--native-process")?.map(Path::new);
    let compatibility = args.iter().any(|arg| arg == "--compatibility") || addon.is_some();
    if compatibility && args.iter().any(|arg| arg == "--native-only") {
        return Err(
            "--native-only cannot be combined with --compatibility or --native-process".into(),
        );
    }
    let native = !compatibility;
    let root = match option("--root")? {
        None if native => native_root()?,
        dir => root(dir)?,
    };
    let installed = native && !is_checkout(&root);
    let state = match option("--state-root")? {
        Some(dir) => resolve(Path::new(dir))?,
        None if installed => std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::home_dir().map(|home| home.join(".local/state")))
            .ok_or("Set --state-root or XDG_STATE_HOME to save native build manifests.")?
            .join("theorem-os"),
        None => root
            .parent()
            .ok_or("Invalid source root")?
            .join(".deepscientist-math-standalone-state"),
    };
    if !installed && state.starts_with(&root) {
        return Err("math_build_state_root_must_be_external".into());
    }
    canonical(&state)?;
    if native {
        return build_native(&root, &state);
    }
    if addon.is_some_and(|path| !path.is_absolute() || !cfg!(target_os = "linux")) {
        return Err("math_native_process_requires_absolute_linux_path".into());
    }
    let addon = addon.map(fs::read).transpose()?;
    let hash = addon.as_ref().map(|b| format!("{:x}", Sha256::digest(b)));
    let started = timestamp();
    let before = source(&root)?;
    let out = root.join("out");
    canonical(&out)?;
    fs::create_dir_all(&out)?;
    let staging = tempfile::Builder::new()
        .prefix(".build-")
        .tempdir_in(&out)?;
    compile(&root, staging.path(), hash.as_deref())?;
    if let (Some(bytes), Some(hash)) = (&addon, &hash) {
        write_frozen(&staging.path().join("theoremos-process.node"), bytes, 0o444)?;
        write_frozen(
            &staging.path().join("theoremos-process.sha256"),
            format!("{hash}\n").as_bytes(),
            0o444,
        )?;
    }
    if source(&root)? != before {
        return Err("math_runtime_build_inputs_changed".into());
    }
    let bundle_root = out.join("main");
    let mut bundles = Vec::new();
    for (stem, _) in BUNDLES {
        let name = format!("{stem}.js");
        let file = staging.path().join(&name);
        File::open(&file)?.sync_all()?;
        bundles.push(build_file(&file, &bundle_root.join(name))?);
    }
    // The worker image is built as root and read by the unprivileged solver.
    fs::set_permissions(staging.path(), Permissions::from_mode(0o755))?;
    File::open(staging.path())?.sync_all()?;
    let (directory, id, staged_manifest) = stage_manifest(&state)?;
    let manifest = directory.join("manifest.json");
    let mut doc = json!({"schema":"deepscientist.math.build-manifest.v1","buildId":id,"startedAt":started,"finishedAt":timestamp(),
        "source":before,"bundleRoot":bundle_root,"bundles":bundles});
    write_manifest(&staged_manifest, &mut doc)?;
    publish_bundle(staging.path(), &bundle_root)?;
    File::open(&out)?.sync_all()?;
    publish_manifest(&staged_manifest, &directory)?;
    Ok(
        json!({"buildId":id,"buildManifestRef":manifest,"bundleRoot":bundle_root,"bundleCount":bundles.len()}),
    )
}

fn stage_manifest(state: &Path) -> Result<(PathBuf, String, tempfile::TempDir)> {
    let builds = state.join("builds");
    canonical(&builds)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&builds)?;
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_string();
    let directory = builds.join(&id);
    let staged_manifest = tempfile::Builder::new()
        .prefix(".build-")
        .tempdir_in(&builds)?;
    Ok((directory, id, staged_manifest))
}

fn write_manifest(staged: &tempfile::TempDir, doc: &mut Value) -> Result<()> {
    doc.sort_all_objects();
    write_frozen(
        &staged.path().join("manifest.json"),
        &serde_json::to_vec(doc)?,
        0o400,
    )?;
    File::open(staged.path())?.sync_all()?;
    Ok(())
}

fn publish_manifest(staged: &tempfile::TempDir, directory: &Path) -> Result<()> {
    fs::rename(staged.path(), directory)?;
    File::open(directory.parent().ok_or("math_path_invalid")?)?.sync_all()?;
    Ok(())
}

fn build_native(root: &Path, state: &Path) -> Result<Value> {
    let runtime = native_runtime()?;
    let (directory, id, staged) = stage_manifest(state)?;
    let mut doc =
        json!({"schema":NATIVE_MANIFEST,"buildId":id,"sourceRoot":root,"runtime":runtime});
    write_manifest(&staged, &mut doc)?;
    publish_manifest(&staged, &directory)?;
    Ok(json!({"buildId":id,"buildManifestRef":directory.join("manifest.json"),"bundleCount":0}))
}

pub fn run(args: &[String]) -> std::result::Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "Usage: theorem-os build [--root DIRECTORY] [--state-root DIRECTORY] [--native-only | --compatibility [--native-process ABSOLUTE_LIBRARY]]\nFreeze the running Rust executable for standalone workflows. --native-only is an alias for the default. Use --compatibility or --native-process to build the historical headless solver bundle."
        );
        return Ok(());
    }
    println!("{}", build(args).map_err(|e| e.to_string())?);
    Ok(())
}
