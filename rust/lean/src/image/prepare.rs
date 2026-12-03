//! Prepare and verify a complete image. A mounted image stays alive until its caller releases it.
use super::{HELPER, Inventory, METADATA, content_digest, hash, holder, json_hash, seed};
use crate::{
    configuration::{canonical_json, configuration},
    image_cache::Cache,
    sealed, snapshot,
};
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs,
    io::Write,
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, String>;
fn err(e: std::io::Error) -> String {
    e.to_string()
}

struct ImageOutput(Option<PathBuf>);
impl Drop for ImageOutput {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}
fn lock(root: &Path, pin: &str, check: &impl Fn() -> Result<()>) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join(format!("{pin}.lock")))
        .map_err(err)?;
    let stat = file.metadata().map_err(err)?;
    if !stat.is_file() || stat.nlink() != 1 || stat.mode() & 0o777 != 0o600 {
        return Err("math_runtime_integrity".into());
    }
    while unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::WouldBlock {
            return Err(err(error));
        }
        check()?;
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    Ok(file)
}
fn capacity(directory: &Path, required: u128) -> Result<()> {
    let path = CString::new(directory.as_os_str().as_encoded_bytes())
        .map_err(|error| error.to_string())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(err(std::io::Error::last_os_error()));
    }
    let stat = unsafe { stat.assume_init() };
    if required + (64 << 20) > u128::from(stat.f_bavail) * u128::from(stat.f_frsize) {
        return Err(
            "Insufficient disk capacity for complete proof environment preparation.".into(),
        );
    }
    Ok(())
}
pub struct Mounted {
    _holder: holder::Holder,
    pub descriptor: Value,
}
pub async fn open(project: &Path, packages: &Path, cache: &Path, env: &Value) -> Result<Mounted> {
    mount_with(project, packages, cache, env, (HELPER, false), &|| Ok(())).await
}
pub async fn warm(project: &Path, packages: &Path, cache: &Path, env: &Value) -> Result<Value> {
    warm_with(project, packages, cache, env, HELPER).await
}
async fn warm_with(
    project: &Path,
    packages: &Path,
    cache_root: &Path,
    env: &Value,
    helper: &str,
) -> Result<Value> {
    Ok(
        mount_with(project, packages, cache_root, env, (helper, false), &|| {
            Ok(())
        })
        .await?
        .descriptor["stats"]
            .clone(),
    )
}
/// Keep the caller's signal loop responsive during filesystem enumeration and image publication.
pub async fn open_bounded(
    project: PathBuf,
    packages: PathBuf,
    cache: PathBuf,
    env: Value,
    timeout: Option<std::time::Duration>,
    cancel: crate::worker::Cancellation,
) -> Result<Mounted> {
    open_bounded_image(project, packages, cache, env, timeout, cancel, false).await
}

/// Source replay does not consume any artifacts from a package's .lake/build.
pub async fn open_sources_bounded(
    project: PathBuf,
    packages: PathBuf,
    cache: PathBuf,
    timeout: Option<std::time::Duration>,
    cancel: crate::worker::Cancellation,
) -> Result<Mounted> {
    open_bounded_image(
        project,
        packages,
        cache,
        json!({"PATH":"/usr/bin:/bin"}),
        timeout,
        cancel,
        true,
    )
    .await
}

async fn open_bounded_image(
    project: PathBuf,
    packages: PathBuf,
    cache: PathBuf,
    env: Value,
    timeout: Option<std::time::Duration>,
    cancel: crate::worker::Cancellation,
    source_only: bool,
) -> Result<Mounted> {
    let started = std::time::Instant::now();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let check = || {
            if cancel.stopped() {
                return Err("This operation was aborted".into());
            }
            if timeout.is_some_and(|limit| started.elapsed() >= limit) {
                return Err("Sealed proof environment preparation deadline exceeded.".into());
            }
            Ok(())
        };
        runtime.block_on(mount_with(
            &project,
            &packages,
            &cache,
            &env,
            (HELPER, source_only),
            &check,
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn mount_with(
    project: &Path,
    packages: &Path,
    cache_root: &Path,
    env: &Value,
    (helper, source_only): (&str, bool),
    check: &impl Fn() -> Result<()>,
) -> Result<Mounted> {
    let inventory = Inventory::capture(project, packages, source_only, helper, &mut || check())?;
    let cache = Cache::open(cache_root)?;
    let _guard = lock(cache_root, &inventory.fingerprint, check)?;
    let current = Inventory::capture(project, packages, source_only, helper, &mut || check())?;
    if current.fingerprint != inventory.fingerprint {
        return Err("Proof environment dependency changed while waiting for preparation.".into());
    }
    let mut cached = cache.read(&current.fingerprint);
    loop {
        let result = warm_once(
            project,
            packages,
            &cache,
            &current,
            cached.as_ref(),
            env,
            (helper, source_only),
            check,
        )
        .await;
        if cached.is_some()
            && result.as_ref().is_err_and(|e| {
                [
                    "cached image digest changed",
                    "Cached proof environment image changed",
                    "image is not squashfs",
                ]
                .iter()
                .any(|message| e.contains(message))
            })
        {
            cache.invalidate(&current.fingerprint)?;
            cached = None;
        } else {
            return result;
        }
    }
}
#[allow(clippy::too_many_arguments)]
async fn warm_once(
    project: &Path,
    packages: &Path,
    cache: &Cache,
    input: &Inventory,
    cached: Option<&Value>,
    env: &Value,
    (helper, source_only): (&str, bool),
    check: &impl Fn() -> Result<()>,
) -> Result<Mounted> {
    check()?;
    let seed = if cached.is_none()
        && let Some(path) = env["DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED"]
            .as_str()
            .filter(|s| !s.is_empty())
    {
        let contents = if source_only { "sources" } else { "complete" };
        seed::read(Path::new(path), &hash(helper), &input.config, contents)?
    } else {
        None
    };
    let previous = cached.or(seed.as_ref());
    holder::preflight(helper, env, previous.is_some()).await?;
    let native_holder = helper == HELPER && super::custodian::enabled();
    let scratch = if native_holder {
        cache.root()
    } else {
        Path::new("/var/tmp")
    };
    let required = if let Some(entry) = previous {
        u128::from(entry["imageBytes"].as_u64().unwrap()) * if cached.is_some() { 1 } else { 2 }
    } else {
        u128::from(input.bytes) * 3
    };
    capacity(scratch, required)?;
    let temporary = tempfile::Builder::new()
        .prefix("math-proof-environment-")
        .tempdir_in(scratch)
        .map_err(err)?;
    let source = temporary.path().join("packages");
    fs::create_dir(&source).map_err(err)?;
    let mut buffer = vec![0u8; 1 << 20];
    let mut files = Vec::new();
    if cached.is_none() {
        for file in &input.inputs {
            let target = seed.is_none().then(|| source.join(&file.relative));
            let mut copy =
                snapshot::copy_file(&file.source, target.as_deref(), &mut buffer, &mut || {
                    check()
                })?;
            copy.as_object_mut().unwrap().shift_remove("bytes");
            copy["path"] = json!(file.relative);
            files.push(copy);
        }
    }
    let stats = cached
        .map(|c| c["stats"].clone())
        .unwrap_or_else(|| json!({"files":files.len(),"bytes":input.bytes,"publications":1}));
    let mut metadata = if let Some(seed) = &seed {
        if seed["metadata"]["sourceIdentity"] != content_digest(&files)?
            || seed["metadata"]["stats"] != stats
        {
            return Err("Proof environment seed does not match the authorized source.".into());
        }
        seed["metadata"].clone()
    } else {
        json!({"schema":"deepscientist.math.proof-environment-inputs.v1","sourceCacheRoot":packages,"config":input.config,"sourceIdentity":json_hash(&json!(files)),"stats":stats})
    };
    if source_only {
        metadata["contents"] = "sources".into();
    }
    let metadata = canonical_json(&metadata);
    let verify_source = |buffer: &mut [u8]| -> Result<()> {
        let fresh = snapshot::inputs(packages, source_only, &mut || check())?;
        if json!(fresh) != json!(input.inputs) {
            return Err("Proof environment dependency set changed during preparation.".into());
        }
        for (file, expected) in input.inputs.iter().zip(&files) {
            let actual = snapshot::copy_file(&file.source, None, buffer, &mut || check())?;
            if actual["digest"] != expected["digest"] || actual["identity"] != expected["identity"]
            {
                return Err("Proof environment dependency changed during preparation.".into());
            }
        }
        if configuration(project)? != input.config {
            return Err(
                "Proof environment project configuration changed during preparation.".into(),
            );
        }
        Ok(())
    };
    if previous.is_none() {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(source.join(METADATA))
            .and_then(|mut fd| fd.write_all(metadata.as_bytes()))
            .map_err(err)?;
        verify_source(&mut buffer)?;
    }
    let mut args = Vec::new();
    if native_holder {
        args.extend([
            "--scratch-dir".into(),
            temporary.path().to_str().ok_or("math_path_invalid")?.into(),
        ]);
    }
    if let Some(entry) = previous {
        let image = if cached.is_some() {
            cache.image_path(entry)?
        } else {
            PathBuf::from(entry["imagePath"].as_str().unwrap())
        };
        args.extend([
            "--image".into(),
            image.to_string_lossy().into_owned(),
            "--expected-image-sha256".into(),
            entry["imageSha256"].as_str().unwrap().into(),
        ]);
    } else {
        args.extend(["--source".into(), source.to_string_lossy().into_owned()]);
    }
    let mut export = ImageOutput(None);
    if cached.is_none() {
        let path = cache.create_image_path(&input.fingerprint)?;
        args.extend(["--export-image".into(), path.to_string_lossy().into_owned()]);
        export.0 = Some(path);
    }
    let (holder, ready) = holder::Holder::start(helper, env, &args, check)?;
    if let Some(entry) = previous
        && (entry["imageSha256"] != ready["imageSha256"]
            || entry["imageBytes"] != ready["imageBytes"])
    {
        return Err(if cached.is_some() {
            "Cached proof environment image changed."
        } else {
            "Proof environment seed image changed."
        }
        .into());
    }
    let metadata_hash = cached
        .map(|c| c["metadataHash"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| hash(&metadata));
    let (descriptor, mount) =
        holder::descriptor(project, &ready, &metadata_hash, &stats, source_only)?;
    if cached.is_none() {
        holder::verify_files(&mount, &files, &mut buffer, check)?;
    }
    sealed::verify(project, &descriptor, &mount, false)?;
    if previous.is_none() {
        verify_source(&mut buffer)?;
    }
    if Inventory::capture(project, packages, source_only, helper, &mut || check())?.fingerprint
        != input.fingerprint
    {
        return Err("Proof environment dependency changed during preparation.".into());
    }
    if let Some(path) = &export.0 {
        cache.publish(&json!({"schema":"deepscientist.math.proof-environment-cache.v1","fingerprint":input.fingerprint,"imageName":path.file_name().unwrap().to_str().unwrap(),"imageSha256":descriptor["imageSha256"],"imageBytes":descriptor["imageBytes"],"metadataHash":metadata_hash,"stats":stats}))?;
        export.0.take();
    }
    Ok(Mounted {
        _holder: holder,
        descriptor,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    // Use an owned directory FD in place of FUSE on CI. The production verifier still
    // checks the live process, directory identity, metadata, file set, modes and bytes.
    const DIRECTORY_HOLDER: &str = r#"
import argparse, hashlib, json, os, shutil, sys, tarfile, tempfile
from pathlib import Path
p=argparse.ArgumentParser()
for arg in ['source','image','check-tools','expected-image-sha256','export-image']:
    p.add_argument('--'+arg)
a=p.parse_args()
if a.check_tools:
    print('{"state":"ready"}',flush=True)
    sys.exit(0)
with tempfile.TemporaryDirectory() as temp:
    root=Path(temp)
    image=root/'packages.tar'
    mount=root/'mount'
    if a.source:
        with tarfile.open(image,'w') as tar:tar.add(a.source,arcname='.')
    else:
        shutil.copyfile(a.image,image)
    sha=hashlib.sha256(image.read_bytes()).hexdigest()
    if not a.source and a.expected_image_sha256!=sha:
        print('{"state":"blocked","error":"cached image digest changed"}',flush=True)
        sys.exit(1)
    if a.export_image:
        shutil.copyfile(image,a.export_image)
        os.chmod(a.export_image,0o400)
    with tarfile.open(image) as tar:tar.extractall(mount)
    if os.environ.get('CORRUPT') == '1':
        target=mount/'Public.lean'
        target.chmod(0o600)
        target.write_text('corrupt')
        target.chmod(0o400)
    fd=os.open(mount,os.O_RDONLY|os.O_DIRECTORY)
    m=os.fstat(fd)
    print(json.dumps({'state':'ready','pid':os.getpid(),'rootFd':fd,'rootPath':f'/proc/{os.getpid()}/fd/{fd}',
          'imageSha256':sha,'imageBytes':image.stat().st_size,'device':m.st_dev,'inode':m.st_ino,'seals':0,
          'leaseSocket':'/fixture/sock','leaseToken':'fixture-token-12345678'}),flush=True)
    sys.stdin.buffer.read()
"#;
    #[tokio::test]
    async fn preparation_deadline_interrupts_a_contended_image_lock() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let packages = temp.path().join("packages");
        let cache = temp.path().join("cache");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&packages).unwrap();
        fs::write(
            packages.join("Local.lean"),
            "theorem localFact : True := True.intro",
        )
        .unwrap();
        let identity =
            Inventory::capture(&project, &packages, false, HELPER, &mut || Ok(())).unwrap();
        Cache::open(&cache).unwrap();
        let _held = lock(&cache, &identity.fingerprint, &|| Ok(())).unwrap();
        let (_sender, receive) = tokio::sync::watch::channel(false);
        let result = open_bounded(
            project,
            packages,
            cache,
            json!({}),
            Some(std::time::Duration::from_millis(50)),
            crate::worker::Cancellation::new(receive),
        )
        .await;
        assert_eq!(
            result.err().as_deref(),
            Some("Sealed proof environment preparation deadline exceeded.")
        );
    }
    #[tokio::test]
    async fn checks_mounted_bytes_and_reuses_only_an_authenticated_image() {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().join("project");
        let packages = tmp.path().join("packages");
        let cache = tmp.path().join("cache");
        fs::create_dir(&project).unwrap();
        fs::create_dir(&packages).unwrap();
        fs::write(packages.join("Public.lean"), "import Mathlib\n").unwrap();
        let result = warm_with(
            &project,
            &packages,
            &cache,
            &json!({"CORRUPT":"1"}),
            DIRECTORY_HOLDER,
        )
        .await;
        assert!(result.unwrap_err().contains("bytes differ"));
        let expected = json!({"files":1,"bytes":15,"publications":1});
        let stats = warm_with(&project, &packages, &cache, &json!({}), DIRECTORY_HOLDER)
            .await
            .unwrap();
        assert_eq!(stats, expected);
        let first = fs::read_dir(&cache)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().is_some_and(|e| e == "squashfs"))
            .unwrap();
        assert_eq!(
            warm_with(&project, &packages, &cache, &json!({}), DIRECTORY_HOLDER)
                .await
                .unwrap(),
            expected
        );
        // A corrupt cache hit must be discarded and rebuilt from the authorized source.
        fs::set_permissions(&first, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let bytes = fs::read(&first).unwrap();
        fs::write(&first, vec![0u8; bytes.len()]).unwrap();
        fs::set_permissions(&first, std::os::unix::fs::PermissionsExt::from_mode(0o400)).unwrap();
        assert_eq!(
            warm_with(&project, &packages, &cache, &json!({}), DIRECTORY_HOLDER)
                .await
                .unwrap(),
            expected
        );
        let pin = Inventory::capture(&project, &packages, false, DIRECTORY_HOLDER, &mut || Ok(()))
            .unwrap()
            .fingerprint;
        let current = Cache::open(&cache).unwrap();
        assert_ne!(
            current.image_path(&current.read(&pin).unwrap()).unwrap(),
            first
        );
    }
}
