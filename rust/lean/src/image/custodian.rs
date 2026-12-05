//! Owner of the immutable image, FUSE server, and Unix leases for the Rust CLI.
mod leases;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::UnixListener,
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static RELEASED: AtomicBool = AtomicBool::new(false);
pub fn enable_native_holder() {
    ENABLED.store(true, Ordering::Relaxed);
}
pub(super) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}
extern "C" fn release(_: libc::c_int) {
    RELEASED.store(true, Ordering::Relaxed);
}
fn released() -> io::Result<bool> {
    if RELEASED.load(Ordering::Relaxed) {
        return Ok(true);
    }
    let mut stdin = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    let polled = unsafe { libc::poll(&mut stdin, 1, 0) };
    if polled == -1 {
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
    if polled > 0 {
        let mut buf = [0; 4096];
        if io::stdin().read(&mut buf)? == 0 {
            RELEASED.store(true, Ordering::Relaxed);
            return Ok(true);
        }
    }
    Ok(false)
}
fn active() -> io::Result<()> {
    if released()? {
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "custodian released",
        ))
    } else {
        Ok(())
    }
}
fn fail(message: &'static str) -> io::Error {
    io::Error::other(message)
}
fn emit(value: Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()
}
#[derive(Default)]
struct Request<'a> {
    source: Option<&'a Path>,
    image: Option<&'a Path>,
    scratch: Option<&'a Path>,
    tools: Option<&'a str>,
    expected: Option<&'a str>,
    export: Option<&'a Path>,
}
impl<'a> Request<'a> {
    fn parse(args: &'a [String]) -> io::Result<Self> {
        let mut req = Self::default();
        let mut pairs = args.chunks_exact(2);
        for pair in &mut pairs {
            let value = pair[1].as_str();
            match pair[0].as_str() {
                "--source" => req.source = Some(value.as_ref()),
                "--image" => req.image = Some(value.as_ref()),
                "--scratch-dir" => req.scratch = Some(value.as_ref()),
                "--export-image" => req.export = Some(value.as_ref()),
                "--expected-image-sha256" => req.expected = Some(value),
                "--check-tools" if matches!(value, "mount" | "build") => req.tools = Some(value),
                _ => return Err(fail("invalid sealed environment arguments")),
            }
        }
        if !pairs.remainder().is_empty()
            || [
                req.source.is_some(),
                req.image.is_some(),
                req.tools.is_some(),
            ]
            .into_iter()
            .filter(|v| *v)
            .count()
                != 1
        {
            return Err(fail("expected source, image, or tool check"));
        }
        Ok(req)
    }
}
fn executable(names: &[&str]) -> io::Result<PathBuf> {
    let paths = env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into());
    names
        .iter()
        .flat_map(|name| env::split_paths(&paths).map(move |dir| dir.join(name)))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        })
        .ok_or_else(|| {
            fail("sealed dependency environment requires squashfuse, fusermount, and mksquashfs")
        })
}
fn tool(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        if self.0.try_wait().is_ok_and(|v| v.is_some()) {
            return;
        }
        unsafe {
            libc::kill(self.0.id() as i32, libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if self.0.try_wait().is_ok_and(|v| v.is_some()) {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn capacity(dir: &Path, bytes: u64) -> io::Result<()> {
    let cpath = std::ffi::CString::new(dir.as_os_str().as_encoded_bytes())?;
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe { libc::statvfs(cpath.as_ptr(), stat.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let stat = unsafe { stat.assume_init() };
    if u128::from(bytes) + (64 << 20) > u128::from(stat.f_bavail) * u128::from(stat.f_frsize) {
        return Err(fail("insufficient available disk for dependency image"));
    }
    Ok(())
}
fn source_bytes(source: &Path) -> io::Result<u64> {
    if !source.symlink_metadata()?.is_dir() {
        return Err(fail("sealed source must be a materialized directory"));
    }
    let mut total = 0u64;
    let mut dirs = vec![source.to_owned()];
    while let Some(dir) = dirs.pop() {
        active()?;
        for file in fs::read_dir(dir)? {
            let file = file?;
            let meta = file.metadata()?;
            if meta.is_dir() {
                dirs.push(file.path());
            } else if meta.is_file() {
                total = total
                    .checked_add(meta.len())
                    .ok_or_else(|| fail("dependency image too large"))?;
            }
        }
    }
    Ok(total)
}
fn stream(input: &mut File, mut write: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
    let mut buf = vec![0; 1 << 20];
    loop {
        active()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        write(&buf[..n])?;
    }
    Ok(())
}
fn image(req: &Request<'_>, dir: &Path, compressor: Option<&Path>) -> io::Result<(File, String)> {
    let path = dir.join("dependencies.squashfs");
    if let Some(source) = req.source {
        capacity(dir, source_bytes(source)?)?;
        let mut process = Process(
            tool(compressor.ok_or_else(|| fail("missing compressor"))?)
                .arg(source)
                .arg(&path)
                .args([
                    "-noappend",
                    "-quiet",
                    "-no-progress",
                    "-processors",
                    "2",
                    "-mem",
                    "128M",
                    "-comp",
                    "gzip",
                    "-Xcompression-level",
                    "1",
                ])
                .spawn()?,
        );
        loop {
            active()?;
            if let Some(status) = process.0.try_wait()? {
                if !status.success() {
                    return Err(fail("mksquashfs failed"));
                }
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    } else {
        let mut input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(req.image.unwrap())?;
        let info = input.metadata()?;
        if !info.is_file() {
            return Err(fail("squashfs image must be a regular file"));
        }
        capacity(dir, info.len())?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        stream(&mut input, |chunk| output.write_all(chunk))?;
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400))?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)?;
    fs::remove_file(&path)?;
    let mut header = [0; 4];
    if file.read_at(&mut header, 0)? != 4 || &header != b"hsqs" {
        return Err(fail("image is not squashfs"));
    }
    let mut sha = Sha256::new();
    stream(&mut file, |chunk| {
        sha.update(chunk);
        Ok(())
    })?;
    let hash = format!("{:x}", sha.finalize());
    if req.expected.is_some_and(|want| want != hash) {
        return Err(fail("cached image digest changed"));
    }
    if let Some(target) = req.export {
        file.rewind()?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(target)?;
        stream(&mut file, |chunk| output.write_all(chunk))?;
        output.sync_all()?;
        output.set_permissions(fs::Permissions::from_mode(0o400))?;
    }
    Ok((file, hash))
}
struct Mount<'a> {
    path: &'a Path,
    unmount: &'a Path,
    server: Process,
}
impl Drop for Mount<'_> {
    fn drop(&mut self) {
        let _ = tool(self.unmount).arg("-uz").arg(self.path).status();
    }
}
fn run(args: &[String]) -> io::Result<()> {
    let req = Request::parse(args)?;
    let ptrace = fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")?
        .trim()
        .parse::<u64>()
        .map_err(io::Error::other)?;
    if unsafe { libc::prctl(libc::PR_SET_PTRACER, 0, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let fuse = executable(&["snapfuse", "squashfuse"])?;
    let unmount = executable(&["fusermount3", "fusermount"])?;
    let compressor = (req.source.is_some() || req.tools == Some("build"))
        .then(|| executable(&["mksquashfs"]))
        .transpose()?;
    if req.tools.is_some() {
        return emit(json!({"state":"ready"}));
    }
    unsafe {
        libc::signal(libc::SIGTERM, release as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, release as *const () as libc::sighandler_t);
    }
    active()?;
    // Keep the FUSE mount and lease socket on a short path. Image bytes can
    // live on the disk selected by the caller.
    let temp = tempfile::Builder::new()
        .prefix("math-sealed-environment-")
        .tempdir_in(super::root())?;
    let point = temp.path().join("mount");
    fs::create_dir(&point)?;
    let (image, hash) = image(
        &req,
        req.scratch.unwrap_or_else(|| temp.path()),
        compressor.as_deref(),
    )?;
    let fd = image.as_raw_fd();
    let mut command = tool(&fuse);
    command
        .args(["-f", "-o", "ro"])
        .arg(format!("/proc/self/fd/{fd}"))
        .arg(&point);
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut mount = Mount {
        path: &point,
        unmount: &unmount,
        server: Process(command.spawn()?),
    };
    let original = temp.path().metadata()?.dev();
    let root = loop {
        active()?;
        if mount.server.0.try_wait()?.is_some() {
            return Err(fail("squashfuse failed"));
        }
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&point)?;
        if root.metadata()?.dev() != original {
            break root;
        }
        thread::sleep(Duration::from_millis(25));
    };
    let mut random = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut random)?;
    let token = random
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let socket = temp.path().join("lease.sock");
    let listener = UnixListener::bind(&socket)?;
    let meta = root.metadata()?;
    let pid = std::process::id();
    let size = image.metadata()?.len();
    active()?;
    emit(
        json!({"state":"ready","pid":pid,"rootFd":root.as_raw_fd(),"rootPath":format!("/proc/{pid}/fd/{}",root.as_raw_fd()),
        "device":meta.dev(),"inode":meta.ino(),"imageFd":fd,"imageBytes":size,"imageSha256":hash,"seals":0,
        "serverPid":mount.server.0.id(),"ptraceScope":ptrace,"leaseSocket":socket,"leaseToken":token}),
    )?;
    leases::hold(listener, &token, size, &mut mount.server.0, released)
}

pub fn native_custodian(args: &[String]) -> u8 {
    match run(args) {
        Ok(()) => 0,
        Err(err)
            if err.kind() == io::ErrorKind::Interrupted && RELEASED.load(Ordering::Relaxed) =>
        {
            0
        }
        Err(err) => {
            let _ = emit(json!({"state":"blocked","error":err.to_string()}));
            1
        }
    }
}
