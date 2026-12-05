use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha512};
use std::{env::consts, fs, io, path::Path, process::Command, time::Duration};

const DIRECT_PACKAGES: &[&str] = &["diff", "katex", "lucide", "marked", "preact", "zod"];

pub(super) fn install(repo: &Path) -> io::Result<()> {
    let modules = repo.join("node_modules");
    if modules.symlink_metadata().is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", modules.display()),
        ));
    }
    let lock = read_lock(repo)?;
    let packages = &lock["packages"];
    let esbuild = platform_package()?;
    let esbuild_lock = locked_package(packages, &esbuild)?;
    if packages["esbuild"][2]["optionalDependencies"][&esbuild].as_str()
        != Some(esbuild_lock.version)
    {
        return Err(io::Error::other(format!(
            "esbuild platform pin differs for {esbuild}"
        )));
    }
    let workspace: Value = serde_json::from_slice(&fs::read(repo.join("package.json"))?)?;
    for name in DIRECT_PACKAGES.iter().copied().chain(["esbuild"]) {
        let declared = |manifest: &Value| {
            manifest["dependencies"][name]
                .as_str()
                .or_else(|| manifest["devDependencies"][name].as_str())
                .map(str::to_owned)
        };
        let locked = locked_package(packages, name)?;
        if declared(&workspace).as_deref() != Some(locked.version)
            || declared(&lock["workspaces"][""]).as_deref() != Some(locked.version)
        {
            return Err(io::Error::other(format!(
                "package.json and bun.lock pins differ for {name}"
            )));
        }
    }

    let dependencies = &packages["katex"][2]["dependencies"];
    let katex_dependencies = dependencies
        .as_object()
        .ok_or_else(|| io::Error::other("missing KaTeX dependencies in bun.lock"))?;
    let staged = tempfile::tempdir_in(repo)?;
    let destination = staged.path().join("node_modules");
    fs::create_dir(&destination)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .https_only(true)
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(io::Error::other)?;
        for name in DIRECT_PACKAGES
            .iter()
            .copied()
            .chain(katex_dependencies.keys().map(String::as_str))
            .chain([esbuild.as_str()])
        {
            let package = locked_package(packages, name)?;
            fetch(&client, &package, staged.path(), &destination).await?;
        }
        Ok::<_, io::Error>(())
    })?;
    fs::create_dir(destination.join(".bin"))?;
    fs::hard_link(
        destination.join(&esbuild).join("bin/esbuild"),
        destination.join(".bin/esbuild"),
    )?;
    fs::rename(destination, &modules)?;
    println!(
        "Installed locked browser dependencies in {}.",
        modules.display()
    );
    Ok(())
}

fn read_lock(repo: &Path) -> io::Result<Value> {
    let source = fs::read_to_string(repo.join("bun.lock"))?;
    // Preserve quoted strings while removing the trailing commas in Bun's lock format.
    let tokens = Regex::new(r#""(?:\\.|[^"\\])*"|,(\s*[}\]])"#).unwrap();
    let mut json = String::with_capacity(source.len());
    let mut cursor = 0;
    for capture in tokens.captures_iter(&source) {
        if let Some(trailing) = capture.get(1) {
            let comma = trailing.start() - 1;
            json.push_str(&source[cursor..comma]);
            cursor = comma + 1;
        }
    }
    json.push_str(&source[cursor..]);
    let lock: Value = serde_json::from_str(&json)?;
    if lock["lockfileVersion"] != 2 {
        return Err(io::Error::other("expected bun.lock version 2"));
    }
    Ok(lock)
}

fn platform_package() -> io::Result<String> {
    let suffix = match (consts::OS, consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("macos", "aarch64") => "darwin-arm64",
        (os, arch) => {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("No locked esbuild platform for {os}/{arch}"),
            ));
        }
    };
    Ok(format!("@esbuild/{suffix}"))
}

struct LockedPackage<'a> {
    name: &'a str,
    version: &'a str,
    url: String,
    integrity: &'a str,
}

fn locked_package<'a>(packages: &'a Value, name: &'a str) -> io::Result<LockedPackage<'a>> {
    let missing = || io::Error::other(format!("No locked npm archive for {name}"));
    // Package names are also relative installation paths.
    let names = Regex::new(r"^(?:@[a-z0-9_-]+/)?[a-z0-9_-]+$").unwrap();
    if !names.is_match(name) {
        return Err(missing());
    }
    let locked = &packages[name];
    let (ident, version) = locked[0]
        .as_str()
        .and_then(|id| id.rsplit_once('@'))
        .ok_or_else(missing)?;
    if ident != name || version.is_empty() {
        return Err(missing());
    }
    let registry_url = locked[1].as_str().ok_or_else(missing)?;
    let leaf = name.rsplit('/').next().expect("package leaf");
    let url = if registry_url.is_empty() {
        format!("https://registry.npmjs.org/{name}/-/{leaf}-{version}.tgz")
    } else {
        registry_url.to_owned()
    };
    let integrity = locked[3]
        .as_str()
        .and_then(|hash| hash.strip_prefix("sha512-"))
        .ok_or_else(missing)?;
    Ok(LockedPackage {
        name,
        version,
        url,
        integrity,
    })
}

async fn fetch(
    client: &reqwest::Client,
    package: &LockedPackage<'_>,
    stage: &Path,
    destination: &Path,
) -> io::Result<()> {
    let bytes = async {
        client
            .get(&package.url)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await
    }
    .await
    .map_err(|error| io::Error::other(format!("Downloading {}: {error}", package.name)))?;
    if STANDARD.encode(Sha512::digest(&bytes)) != package.integrity {
        return Err(io::Error::other(format!(
            "Locked SHA-512 mismatch for {}",
            package.name
        )));
    }
    let archive = stage.join("package.tgz");
    fs::write(&archive, bytes)?;
    let package_dir = destination.join(package.name);
    fs::create_dir_all(&package_dir)?;
    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(archive)
        .args([
            "--strip-components=1",
            "--no-same-owner",
            "--no-same-permissions",
            "-C",
        ])
        .arg(package_dir)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "Extracting {} failed: {status}",
            package.name
        )));
    }
    Ok(())
}
