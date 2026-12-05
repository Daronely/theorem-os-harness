//! Install the frozen library into a worker image using the prebuilt Mathlib packages.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env,
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{configuration::canonical_json, image::hash, sources};
use theoremos_library::{author::OpenRelease, io as library_io, lean_task};
use tokio::process::Command;

const ROOT: &str = "/opt/theoremos-library";
const PACKAGES: &str = "/opt/theoremos-mathlib/.lake/packages";
const CATALOG: &str = "release/catalog.json";
const DEFAULT_CATALOG: &str = "/opt/theorem-os/resources/theorem-os-library/release/catalog.json";
const CATALOG_LIMIT: usize = 128 * 1024 * 1024;
const USAGE: &str =
    "Usage: theoremos-prepare-web-library [--root DIR] [--packages DIR] [--lean EXECUTABLE]";
type Result<T> = std::result::Result<T, Box<dyn Error>>;

struct Options {
    root: PathBuf,
    packages: PathBuf,
    lean: PathBuf,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    rev: String,
}

fn options() -> Result<Option<Options>> {
    let (mut root, mut packages, mut lean) = (ROOT.to_owned(), PACKAGES.to_owned(), "lean".into());
    let mut args = env::args().skip(1);
    while let Some(argument) = args.next() {
        let (flag, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(flag, value)| {
                (flag, Some(value.to_owned()))
            });
        let target = match flag {
            "--root" => &mut root,
            "--packages" => &mut packages,
            "--lean" => &mut lean,
            "-h" | "--help" => return Ok(None),
            _ => return Err(format!("Unknown option {flag}. {USAGE}").into()),
        };
        *target = inline
            .or_else(|| args.next().filter(|value| !value.starts_with("--")))
            .ok_or_else(|| format!("Option {flag} needs a value."))?;
    }
    let lean = if lean.contains('/') {
        library_io::absolute(Path::new(&lean))?
    } else {
        lean.into()
    };
    Ok(Some(Options {
        root: library_io::absolute(Path::new(&root))?,
        packages: library_io::absolute(Path::new(&packages))?,
        lean,
    }))
}

fn release() -> Result<(OpenRelease, String)> {
    let file = env::var_os("THEOREMOS_LIBRARY_CATALOG").filter(|v| !v.is_empty());
    let pin = env::var_os("THEOREMOS_LIBRARY_CATALOG_SHA256").filter(|v| !v.is_empty());
    if file.is_some() != pin.is_some() {
        return Err("web_library_catalog_pin_missing".into());
    }
    let file = library_io::resolve(Path::new(
        file.as_deref().unwrap_or(DEFAULT_CATALOG.as_ref()),
    ))?;
    let mut bytes = Vec::new();
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&file)?
        .take((CATALOG_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > CATALOG_LIMIT {
        return Err("math_runtime_file_too_large".into());
    }
    let digest = hash(&bytes);
    if pin.as_ref().is_some_and(|pin| pin != digest.as_str()) {
        return Err("math_library_catalog_changed".into());
    }
    let text = String::from_utf8(bytes)?;
    let release = OpenRelease::from_text(
        file.to_str().ok_or("Invalid catalog path")?.to_owned(),
        &text,
        &digest,
    )?;
    Ok((release, text))
}

async fn check_toolchain(lean: &Path, toolchain: &str) -> Result<()> {
    let expected = toolchain
        .strip_prefix("leanprover/lean4:v")
        .ok_or("web_library_toolchain_changed")?;
    let mut command = Command::new(lean);
    command.arg("--version").kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(30), command.output()).await??;
    if !output.status.success()
        || !output
            .stdout
            .starts_with(format!("Lean (version {expected},").as_bytes())
    {
        return Err("web_library_toolchain_changed".into());
    }
    Ok(())
}

async fn package_libraries(root: &Path, manifest: &str) -> Result<Vec<PathBuf>> {
    let manifest: Value = serde_json::from_str(manifest)?;
    let packages: Vec<Package> = serde_json::from_value(manifest["packages"].clone())?;
    let mut libraries = Vec::new();
    for package in packages {
        let directory = root.join(&package.name);
        let mut command = Command::new("git");
        command
            .arg("-C")
            .arg(&directory)
            .args(["rev-parse", "HEAD"])
            .kill_on_drop(true);
        let changed = || format!("web_library_package_changed: {}", package.name);
        let output = tokio::time::timeout(Duration::from_secs(30), command.output())
            .await
            .map_err(|error| format!("{}: {error}", changed()))?
            .map_err(|error| format!("{}: {error}", changed()))?;
        if !output.status.success() || std::str::from_utf8(&output.stdout)?.trim() != package.rev {
            return Err(changed().into());
        }
        let library = directory.join(".lake/build/lib/lean");
        if library.try_exists()? {
            libraries.push(library);
        }
    }
    Ok(libraries)
}

fn write_read_only(path: &Path, contents: &[u8]) -> io::Result<()> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o444)
        .open(path)?
        .write_all(contents)
}

async fn install(
    Options {
        root,
        packages,
        lean,
    }: Options,
) -> Result<()> {
    let (release, catalog) = release()?;
    let manifest = release.manifest();
    let environment =
        lean_task::current_environment("mathlib").expect("Pinned Mathlib environment");
    let toolchain = manifest.toolchain();
    if environment["toolchain"] != toolchain
        || environment["dependencyDigest"] != manifest.environment_digest
    {
        return Err("web_library_release_changed".into());
    }
    if fs::symlink_metadata(&root).is_ok() {
        return Err("Use a new Web library installation directory.".into());
    }
    check_toolchain(&lean, toolchain).await?;
    let configuration = lean_task::bytes_for(environment)?;
    let libraries = package_libraries(
        &packages,
        configuration["lake-manifest.json"]
            .as_str()
            .ok_or("Missing pinned Mathlib manifest")?,
    )
    .await?;

    fs::create_dir_all(root.parent().ok_or("Choose an installation directory.")?)?;
    fs::create_dir(&root)?;
    for (file, content) in configuration {
        fs::write(
            root.join(file),
            content.as_str().expect("Configuration file text"),
        )?;
    }
    let build = root.join(".lake/build/lib/lean");
    fs::create_dir_all(&build)?;
    let objects = root.join("release/objects");
    fs::create_dir_all(&objects)?;
    write_read_only(&root.join(CATALOG), catalog.as_bytes())?;
    let mut files = Vec::new();
    for module in &manifest.modules {
        let source = release.module_source(module)?;
        let file = root.join(&module.file);
        fs::create_dir_all(file.parent().expect("A catalog module has a parent"))?;
        fs::write(file, &source)?;
        let object = objects.join(format!("{}.lean", module.sha256));
        if !object.try_exists()? {
            write_read_only(&object, source.as_bytes())?;
        }
        files.push(module.file.clone());
    }

    let lean_path = env::join_paths(std::iter::once(&build).chain(libraries.iter()))?;
    let mut modules = Vec::new();
    for module in sources::graph(root.to_str().ok_or("Invalid installation path")?, &files)? {
        let output = build.join(module.module.replace('.', "/") + ".olean");
        fs::create_dir_all(output.parent().expect("A compiled module has a parent"))?;
        let mut command = Command::new(&lean);
        command
            .args(["-j", "2", "-R"])
            .arg(&root)
            .arg("-o")
            .arg(&output)
            .arg("-i")
            .arg(output.with_extension("ilean"))
            .arg(root.join(&module.file))
            .current_dir(&root)
            .env("LEAN_PATH", &lean_path)
            .env("LEAN_NUM_THREADS", "2")
            .kill_on_drop(true);
        let failed = || format!("web_library_compile_failed: {}", module.file);
        let status = tokio::time::timeout(Duration::from_secs(120), command.status())
            .await
            .map_err(|error| format!("{}: {error}", failed()))?
            .map_err(|error| format!("{}: {error}", failed()))?;
        if !status.success() {
            return Err(format!("{}: {status}", failed()).into());
        }
        modules.push(json!({
            "file": module.file,
            "sourceDigest": module.source_digest,
            "oleanDigest": hash(fs::read(&output)?),
        }));
        println!("Compiled {}", module.module);
    }
    let identity = release.identity();
    let catalog_digest = &identity["catalogDigest"];
    let receipt = json!({
        "schema": "theorem-os.web-library-build.v1",
        "toolchain": toolchain,
        "mathlibRevision": environment["mathlibRevision"],
        "environmentDigest": manifest.environment_digest,
        "catalogDigest": catalog_digest,
        "library": identity,
        "catalog": { "file": CATALOG, "sha256": catalog_digest },
        "modules": modules,
    });
    let mut file = File::create_new(root.join("build-receipt.json"))?;
    writeln!(file, "{}", canonical_json(&receipt))?;
    println!(
        "Installed {} Web library modules in {}.",
        modules.len(),
        root.display()
    );
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match options()? {
        Some(options) => install(options).await,
        None => {
            println!("{USAGE}");
            Ok(())
        }
    }
}
