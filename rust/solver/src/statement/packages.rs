//! Resolve the committed Lake lockfile against the project's installed packages,
//! then pass only the sealed image to the statement checker.
use super::{Result, error, git_bytes, git_input, relative};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{image, sandbox, sealed, worker::Cancellation};

const UNAVAILABLE: &str = "math_statement_pinned_packages_unavailable";
const INVALID: &str = "math_statement_requires_git_pinned_packages";

struct CancelImageOnDrop(tokio::sync::watch::Sender<bool>);

impl Drop for CancelImageOnDrop {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

pub(crate) struct Packages {
    image: image::Mounted,
    fd: fs::File,
    files: sandbox::PackageFiles,
    verified_sources: BTreeSet<PathBuf>,
}
impl Packages {
    pub fn identity(&self) -> &Value {
        &self.image.descriptor["identity"]
    }
    pub(crate) fn descriptor(&self) -> &Value {
        &self.image.descriptor
    }
    /// Access the same verified directory inode that is passed to Bubblewrap.
    pub(crate) fn sealed_root(&self) -> PathBuf {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}", self.fd.as_raw_fd()))
    }
    pub(crate) fn verified_source(&self, relative: &Path) -> Option<PathBuf> {
        self.verified_sources
            .contains(relative)
            .then(|| self.sealed_root().join(relative))
    }
    pub fn mount(
        &self,
        cmd: &mut tokio::process::Command,
        spec: &mut sandbox::Bwrap,
    ) -> Result<()> {
        let fd = self.fd.try_clone().map_err(error)?;
        spec.lake_packages_fd =
            Some(theoremos_supervision::capture::inherit(cmd, fd.into()) as u32);
        spec.lake_package_overrides_path =
            Some(self.files.overrides.to_string_lossy().into_owned());
        spec.lake_manifest_path = self
            .files
            .manifest
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned());
        Ok(())
    }
}

fn package_name(raw: &str) -> Result<&str> {
    let name = raw
        .strip_prefix('«')
        .and_then(|s| s.strip_suffix('»'))
        .unwrap_or(raw);
    if matches!(name, "" | "." | "..") || name.contains(['/', '\\', '\0']) {
        return Err(INVALID.into());
    }
    Ok(name)
}

fn pins(lake: &toml::Table, manifest: &Value) -> Result<BTreeMap<String, String>> {
    let rows = manifest["packages"].as_array().ok_or(INVALID)?;
    let mut pins = BTreeMap::new();
    for row in rows {
        let name = package_name(row["name"].as_str().ok_or(INVALID)?)?;
        let rev = row["rev"].as_str().ok_or(INVALID)?;
        if row["type"] != "git"
            || !row["subDir"].is_null()
            || !matches!(rev.len(), 40 | 64)
            || !rev.bytes().all(|b| b.is_ascii_hexdigit())
            || pins.insert(name.to_owned(), rev.to_owned()).is_some()
        {
            return Err(INVALID.into());
        }
    }
    for require in lake
        .get("require")
        .map(|v| v.as_array().ok_or(INVALID))
        .transpose()?
        .into_iter()
        .flatten()
    {
        let name = package_name(
            require
                .get("name")
                .and_then(|n| n.as_str())
                .ok_or(INVALID)?,
        )?;
        if require.get("path").is_some() || !pins.contains_key(name) {
            return Err(INVALID.into());
        }
        let row = rows
            .iter()
            .find(|row| row["name"].as_str().and_then(|s| package_name(s).ok()) == Some(name))
            .unwrap();
        if require
            .get("git")
            .and_then(|v| v.as_str())
            .is_some_and(|url| row["url"] != url)
            || require
                .get("rev")
                .and_then(|v| v.as_str())
                .is_some_and(|rev| row["inputRev"] != rev && row["rev"] != rev)
        {
            return Err(INVALID.into());
        }
    }
    if !pins.is_empty()
        && manifest
            .get("packagesDir")
            .is_some_and(|dir| dir != ".lake/packages")
    {
        return Err(INVALID.into());
    }
    Ok(pins)
}

pub(super) fn validate_pinned_lake(lakefile: &str, manifest: &str) -> Result<()> {
    let lake: toml::Table = toml::from_str(lakefile).map_err(error)?;
    let manifest: Value = serde_json::from_str(manifest).map_err(error)?;
    if lake.get("name").and_then(toml::Value::as_str).is_none()
        || lake.get("packagesDir").is_some()
        || lake.get("lakeDir").is_some()
        || pins(&lake, &manifest)?.is_empty()
    {
        return Err(INVALID.into());
    }
    Ok(())
}

async fn verify_cache(
    root: &Path,
    pins: &BTreeMap<String, String>,
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<()> {
    let actual = fs::read_dir(root)
        .map_err(|_| UNAVAILABLE)?
        .map(|entry| {
            entry
                .map_err(error)?
                .file_name()
                .into_string()
                .map_err(|_| UNAVAILABLE.to_string())
        })
        .collect::<Result<BTreeSet<_>>>()?;
    let expected: BTreeSet<_> = pins.keys().cloned().collect();
    if expected != actual {
        return Err(UNAVAILABLE.into());
    }
    for (name, rev) in pins {
        let path = root.join(name);
        if path.canonicalize().ok().as_deref() != Some(&path) {
            return Err(UNAVAILABLE.into());
        }
        let repo = path.to_str().ok_or(UNAVAILABLE)?;
        let output = git_bytes(repo, &["rev-parse", "--show-toplevel", "HEAD"], remaining)
            .await
            .map_err(|_| UNAVAILABLE)?;
        let identity = format!("{repo}\n{rev}\n");
        if output != identity.as_bytes() {
            return Err(UNAVAILABLE.into());
        }
    }
    Ok(())
}

// A sealed image flattens in-package links into regular files. Authenticate the
// link text and compare the flattened bytes to the target's pinned Git blob.
async fn linked_blob(
    repo: &str,
    rev: &str,
    path: &str,
    oid: &str,
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<(String, String)> {
    let link = git_bytes(repo, &["cat-file", "blob", oid], remaining).await?;
    let link = std::str::from_utf8(&link).map_err(error)?;
    if fs::read_link(Path::new(repo).join(path))
        .map_err(error)?
        .as_os_str()
        != std::ffi::OsStr::new(link)
    {
        return Err(UNAVAILABLE.into());
    }
    let mut target = Path::new(path).parent().ok_or(UNAVAILABLE)?.to_path_buf();
    for component in Path::new(link).components() {
        match component {
            Component::Normal(part) => target.push(part),
            Component::CurDir => (),
            Component::ParentDir if target.pop() => (),
            _ => return Err(UNAVAILABLE.into()),
        }
    }
    let target = target.to_str().ok_or(UNAVAILABLE)?;
    let entry = git_bytes(
        repo,
        &["--literal-pathspecs", "ls-tree", "-z", rev, "--", target],
        remaining,
    )
    .await?;
    let (meta, file) = std::str::from_utf8(&entry)
        .map_err(error)?
        .strip_suffix('\0')
        .and_then(|s| s.split_once('\t'))
        .ok_or(UNAVAILABLE)?;
    let (mode, oid) = meta.split_once(" blob ").ok_or(UNAVAILABLE)?;
    if file != target || !matches!(mode, "100644" | "100755") {
        return Err(UNAVAILABLE.into());
    }
    Ok((mode.into(), oid.into()))
}

// Git HEAD alone says nothing about edits in the installed checkout. Hash the
// actual sealed files with the package's Git object format before using them.
async fn verify_sources(
    repo: &Path,
    mount: &Path,
    rev: &str,
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<BTreeSet<PathBuf>> {
    let repo = repo.to_str().ok_or(UNAVAILABLE)?;
    let entries = git_bytes(repo, &["ls-tree", "-rz", rev], remaining).await?;
    let mut files = Vec::new();
    let mut expected = Vec::new();
    let mut tracked = BTreeSet::new();
    for entry in std::str::from_utf8(&entries)
        .map_err(error)?
        .split_terminator('\0')
    {
        let (meta, path) = entry.split_once('\t').ok_or(UNAVAILABLE)?;
        if path
            .split('/')
            .any(|part| part == "Solution" || part.starts_with("Solution."))
        {
            continue;
        }
        let (mode, oid) = meta.split_once(" blob ").ok_or(UNAVAILABLE)?;
        let linked;
        let (mode, oid) = if mode == "120000" && relative(path) {
            linked = linked_blob(repo, rev, path, oid, remaining).await?;
            (linked.0.as_str(), linked.1.as_str())
        } else {
            (mode, oid)
        };
        if !relative(path) || !matches!(mode, "100644" | "100755") {
            return Err(UNAVAILABLE.into());
        }
        let file = mount.join(path);
        let meta = fs::metadata(&file).map_err(|_| UNAVAILABLE)?;
        if !meta.is_file() || (meta.mode() & 0o111 != 0) != (mode == "100755") {
            return Err(UNAVAILABLE.into());
        }
        tracked.insert(PathBuf::from(path));
        let absolute = file.to_str().ok_or(UNAVAILABLE)?;
        if absolute.contains('\n') {
            return Err(UNAVAILABLE.into());
        }
        // Absolute paths always begin with '/', so --stdin-paths reads their names literally.
        files.extend_from_slice(absolute.as_bytes());
        files.push(b'\n');
        expected.extend_from_slice(oid.as_bytes());
        expected.push(b'\n');
    }
    let actual = git_input(
        repo,
        &["hash-object", "--no-filters", "--stdin-paths"],
        &files,
        remaining,
    )
    .await?;
    if actual != expected {
        return Err(UNAVAILABLE.into());
    }
    // Lake's generated build products are authenticated by the image digest.
    // Outside its build directory, only committed package files are inputs.
    let mut directories = vec![PathBuf::new()];
    while let Some(relative) = directories.pop() {
        remaining()?;
        for item in fs::read_dir(mount.join(&relative)).map_err(error)? {
            let item = item.map_err(error)?;
            let file = relative.join(item.file_name());
            if file == Path::new(".lake") {
                continue;
            }
            if item.file_type().map_err(error)?.is_dir() {
                directories.push(file);
            } else if !tracked.contains(file.as_path()) {
                let name = repo.rsplit('/').next().unwrap_or(repo);
                return Err(format!(
                    "{UNAVAILABLE}: untracked file {name}/{}",
                    file.display()
                ));
            }
        }
    }
    tracked.retain(|path| {
        path == Path::new("lakefile.toml") || path.extension().is_some_and(|s| s == "lean")
    });
    Ok(tracked)
}

pub(crate) async fn open(
    project: &Path,
    workspace: &Path,
    temp: &Path,
    trusted_caches: &str,
    source_only: bool,
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<Option<Packages>> {
    open_in(
        project,
        workspace,
        temp,
        &temp.join("image-cache"),
        trusted_caches,
        if source_only {
            Image::Sources
        } else {
            Image::Compiled { seed: None }
        },
        remaining,
    )
    .await
}

pub(crate) enum Image<'a> {
    Sources,
    Compiled { seed: Option<&'a str> },
}

pub(crate) async fn open_in(
    project: &Path,
    workspace: &Path,
    temp: &Path,
    cache: &Path,
    trusted_caches: &str,
    image_kind: Image<'_>,
    remaining: &impl Fn() -> Result<Duration>,
) -> Result<Option<Packages>> {
    let lake = toml::from_str(&fs::read_to_string(project.join("lakefile.toml")).map_err(error)?)
        .map_err(error)?;
    let manifest =
        serde_json::from_slice(&fs::read(project.join("lake-manifest.json")).map_err(error)?)
            .map_err(error)?;
    let pins = pins(&lake, &manifest)?;
    if pins.is_empty() {
        return Ok(None);
    }
    let root = theoremos_lean::packages::verified_cache(workspace, project, trusted_caches)
        .ok_or(UNAVAILABLE)?;
    verify_cache(&root, &pins, remaining).await?;
    // The output cache lives with this disposable check, outside the writable project mount.
    let (cancel_sender, signal) = tokio::sync::watch::channel(false);
    let _cancel_on_drop = CancelImageOnDrop(cancel_sender);
    let limit = remaining()?;
    let timeout = (!limit.is_zero()).then_some(limit);
    let cancel = Cancellation::new(signal);
    let mounted = match image_kind {
        Image::Sources => {
            image::open_sources_bounded(
                project.to_owned(),
                root.clone(),
                cache.to_owned(),
                timeout,
                cancel,
            )
            .await?
        }
        Image::Compiled { seed } => {
            let mut environment = json!({"PATH":"/usr/bin:/bin"});
            if let Some(path) = seed {
                environment["DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED"] = path.into();
            }
            image::open_bounded(
                project.to_owned(),
                root.clone(),
                cache.to_owned(),
                environment,
                timeout,
                cancel,
            )
            .await?
        }
    };
    verify_cache(&root, &pins, remaining).await?;
    let mount = PathBuf::from(mounted.descriptor["rootPath"].as_str().ok_or(UNAVAILABLE)?);
    // Open the live holder's directory once and bind that descriptor into each namespace.
    let fd = fs::File::open(&mount).map_err(error)?;
    let meta = fd.metadata().map_err(error)?;
    let identity = |key: &str| {
        mounted.descriptor[key]
            .as_str()
            .and_then(|id| id.parse::<u64>().ok())
    };
    if identity("device") != Some(meta.dev()) || identity("inode") != Some(meta.ino()) {
        return Err(UNAVAILABLE.into());
    }
    sealed::verify(project, &mounted.descriptor, &mount, false)?;
    let mut verified_sources = BTreeSet::new();
    for (name, rev) in &pins {
        let files = verify_sources(&root.join(name), &mount.join(name), rev, remaining).await?;
        verified_sources.extend(files.into_iter().map(|file| Path::new(name).join(file)));
    }
    sandbox::package_mount(project, project)?;
    let files = sandbox::package_files(project, Path::new("/workspace"), &mount, None, temp, true)?
        .ok_or(UNAVAILABLE)?;
    Ok(Some(Packages {
        image: mounted,
        fd,
        files,
        verified_sources,
    }))
}
