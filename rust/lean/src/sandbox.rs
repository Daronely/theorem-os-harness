//! Bubblewrap mount order shared by the host verifier and the statement checker.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bwrap {
    pub candidate_root: String,
    #[serde(default)]
    pub project_relative: String,
    pub toolchain_root: String,
    pub toolchain_bin: String,
    #[serde(default)]
    pub runtime_root: String,
    #[serde(default)]
    pub lake_packages_path: String,
    pub lake_packages_mount_path: Option<String>,
    pub writable_package_overlay: Option<bool>,
    pub lake_packages_fd: Option<u32>,
    pub frozen_lean_modules_fd: Option<u32>,
    pub lean_launcher_path: Option<String>,
    pub lake_package_overrides_path: Option<String>,
    pub lake_manifest_path: Option<String>,
    pub command: String,
    pub command_args: Vec<String>,
    #[serde(default)]
    pub test_counter: String,
    #[serde(default)]
    pub test_axioms: String,
}

/// A failed Linux namespace setup is an unavailable evaluator, even if the wrapper exited with code 1.
pub fn namespace_denied(report: &Value) -> bool {
    static DENIED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:uid_map|gid_map|(?:unshare|bwrap):.*(?:operation not permitted|permission denied)|(?:namespace|clone|loopback).*(?:operation not permitted|permission denied))").unwrap()
    });
    ["stdout", "stderr"]
        .iter()
        .any(|key| report[*key].as_str().is_some_and(|v| DENIED.is_match(v)))
}

impl Bwrap {
    pub fn arguments(&self, frozen: bool) -> Result<Vec<String>, String> {
        self.arguments_with_lean_threads(frozen, 1)
    }

    pub fn arguments_with_lean_threads(
        &self,
        frozen: bool,
        lean_threads: usize,
    ) -> Result<Vec<String>, String> {
        let project = if self.project_relative.is_empty() {
            "/workspace".to_owned()
        } else {
            format!("/workspace/{}", self.project_relative)
        };
        let packages = self
            .lake_packages_mount_path
            .clone()
            .unwrap_or_else(|| format!("{project}/.lake/packages"));
        let mut args: Vec<String> = [
            "--unshare-user",
            "--uid",
            "0",
            "--gid",
            "0",
            "--unshare-net",
            "--unshare-pid",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/bin",
            "/bin",
            "--symlink",
            "usr/sbin",
            "/sbin",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
            if frozen { "--ro-bind" } else { "--bind" },
            &self.candidate_root,
            "/workspace",
            "--tmpfs",
            "/tmp",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--dir",
            "/toolchains",
            "--dir",
            "/runtime",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut mount = |kind: &str, source: &str, target: &str| {
            args.extend([kind.to_owned(), source.to_owned(), target.to_owned()])
        };
        if frozen {
            mount(
                "--bind",
                &format!("{}/.lake", self.candidate_root),
                "/workspace/.lake",
            );
        }
        if let Some(fd) = self.frozen_lean_modules_fd {
            mount("--ro-bind-fd", &fd.to_string(), "/frozen-lean-modules");
        }
        if let Some(fd) = self.lake_packages_fd {
            mount("--ro-bind-fd", &fd.to_string(), &packages);
        } else if !self.lake_packages_path.is_empty() {
            mount(
                if self.writable_package_overlay == Some(true) {
                    "--bind"
                } else {
                    "--ro-bind"
                },
                &self.lake_packages_path,
                &packages,
            );
        }
        if let Some(overrides) = self
            .lake_package_overrides_path
            .as_ref()
            .filter(|p| !p.is_empty())
        {
            mount(
                "--ro-bind",
                overrides,
                &format!("{project}/.lake/package-overrides.json"),
            );
        }
        if let Some(manifest) = self.lake_manifest_path.as_ref().filter(|p| !p.is_empty()) {
            mount(
                "--ro-bind",
                manifest,
                &format!("{project}/lake-manifest.json"),
            );
        }
        if !self.toolchain_root.is_empty() {
            mount("--ro-bind", &self.toolchain_root, "/toolchains/elan");
        }
        if let Some(launcher) = self
            .lean_launcher_path
            .as_ref()
            .filter(|p| !p.is_empty() && !self.toolchain_bin.is_empty())
        {
            let bin = std::path::Path::new(&self.toolchain_bin)
                .strip_prefix("/toolchains/elan")
                .map_err(|_| "math_lean_launcher_path_invalid")?;
            let host_bin = std::path::Path::new(&self.toolchain_root).join(bin);
            mount(
                "--ro-bind",
                &host_bin
                    .parent()
                    .ok_or("math_lean_launcher_path_invalid")?
                    .to_string_lossy(),
                "/runtime/pinned-lean",
            );
            mount(
                "--ro-bind",
                launcher,
                &format!("{}/lean", self.toolchain_bin),
            );
        }
        if !self.runtime_root.is_empty() {
            mount("--ro-bind", &self.runtime_root, "/runtime/node");
        }
        let mut path = String::new();
        if !self.runtime_root.is_empty() {
            path.push_str("/runtime/node:/runtime/node/bin:");
        }
        if !self.toolchain_bin.is_empty() {
            path.push_str(&self.toolchain_bin);
            path.push(':');
        }
        path.push_str("/usr/local/bin:/usr/bin:/bin");
        args.extend(["--chdir".into(), project]);
        let lean_threads = lean_threads.to_string();
        for (key, value) in [
            ("PATH", path.as_str()),
            ("HOME", "/tmp"),
            ("TMPDIR", "/tmp"),
            ("LANG", "C.UTF-8"),
            ("ELAN_HOME", "/toolchains/elan"),
            ("LEAN_NUM_THREADS", lean_threads.as_str()),
            ("LEAN_STACK_SIZE_KB", "8192"),
            ("DEEPSCIENTIST_TEST_LEAN_COUNTER", &self.test_counter),
            ("DEEPSCIENTIST_TEST_LEAN_AXIOMS", &self.test_axioms),
        ] {
            args.extend(["--setenv".into(), key.into(), value.into()]);
        }
        args.extend(["--","/bin/sh","-ceu","ulimit -v 33554432 2>/dev/null || true; ulimit -u 4096 2>/dev/null || true; ulimit -n 4096 2>/dev/null || true; exec \"$@\"","--",&self.command].iter().map(|s|s.to_string()));
        args.extend_from_slice(&self.command_args);
        Ok(args)
    }
}

/// Lake sets its module search path before starting the compiler. The hosted
/// diagnostics runner and the standalone runner use the same argument list.
pub fn lake_module(source_root: &str, output: &str, file: &str) -> Vec<String> {
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let directory = Path::new(output)
        .parent()
        .unwrap_or(Path::new("."))
        .to_string_lossy();
    vec![
        "env".into(),
        "/bin/sh".into(),
        "-ceu".into(),
        format!(
            "mkdir -p {}\nexec lean --json -j1 -R {} -o {} {}",
            quote(&directory),
            quote(source_root),
            quote(output),
            quote(file)
        ),
    ]
}

/// A linked package directory only selects its mount point. Package contents always
/// come from the independently authorized cache or descriptor.
pub fn package_mount(project: &Path, checkout: &Path) -> Result<Option<PathBuf>, String> {
    const INVALID: &str = "Lean sandbox Lake package mount target must be a regular directory.";
    const RESERVED: &[&str] = &[
        "/usr",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/etc",
        "/workspace",
        "/proc",
        "/dev",
        "/sys",
        "/run",
        "/toolchains",
        "/runtime",
    ];
    let packages = project.join(".lake/packages");
    if packages.is_symlink() {
        let target = packages.canonicalize().map_err(|e| e.to_string())?;
        let checkout = checkout.canonicalize().map_err(|e| e.to_string())?;
        if target.components().count() < 3
            || !target.is_dir()
            || target.starts_with(checkout)
            || RESERVED.iter().any(|p| target.starts_with(p))
            || target == Path::new("/tmp")
        {
            return Err(INVALID.into());
        }
        return Ok(Some(target));
    }
    for directory in [project.join(".lake"), packages] {
        match directory.symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => (),
            Ok(_) => return Err(INVALID.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => fs::DirBuilder::new()
                .mode(0o700)
                .create(directory)
                .map_err(|e| e.to_string())?,
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(None)
}

pub struct PackageFiles {
    pub overrides: PathBuf,
    pub manifest: Option<PathBuf>,
}
/// Lake 4.8 needs a path manifest. Current Lake reads a separate overrides file.
pub fn package_files(
    project: &Path,
    sandbox_project: &Path,
    packages: &Path,
    linked_target: Option<&Path>,
    temp: &Path,
    sealed: bool,
) -> Result<Option<PackageFiles>, String> {
    use std::io::Write;
    let target = project.join(".lake/package-overrides.json");
    if !target.exists() {
        if !sealed {
            return Ok(None);
        }
        let file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&target)
            .map_err(|e| e.to_string())?;
        writeln!(&file, "{}", json!({"schemaVersion":"1.2.0","packages":[]}))
            .map_err(|e| e.to_string())?;
    }
    let mut manifest: Value = serde_json::from_slice(
        &fs::read(project.join("lake-manifest.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let mut entries = manifest["packages"]
        .as_array()
        .ok_or("Sealed environment contains an invalid package manifest.")?
        .clone();
    let mount = linked_target
        .map(Path::to_owned)
        .unwrap_or_else(|| sandbox_project.join(".lake/packages"));
    for entry in &mut entries {
        let name = entry["name"]
            .as_str()
            .ok_or("Sealed environment contains an invalid package name.")?;
        let plain = name
            .strip_prefix('«')
            .and_then(|s| s.strip_suffix('»'))
            .filter(|s| !s.is_empty())
            .unwrap_or(name);
        if [name, plain]
            .iter()
            .any(|s| matches!(*s, "" | "." | "..") || s.contains(['/', '\\', '\0']))
        {
            return Err("Sealed environment contains an invalid package name.".into());
        }
        let chosen = [name, plain]
            .into_iter()
            .find(|s| packages.join(s).is_dir())
            .ok_or("Sealed environment package is absent.")?;
        let path = mount.join(chosen);
        entry["dir"] = json!(path);
        entry["type"] = "path".into();
    }
    let save = |name: &str, value: &Value| -> Result<PathBuf, String> {
        let path = temp.join(name);
        let mut fd = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| e.to_string())?;
        writeln!(fd, "{value}").map_err(|e| e.to_string())?;
        Ok(path)
    };
    let overrides = save(
        "package-overrides.json",
        &json!({"schemaVersion":"1.2.0","packages":entries}),
    )?;
    let legacy = if manifest["version"] == 7 {
        manifest["packages"] = entries.into();
        Some(save("lake-manifest.json", &manifest)?)
    } else {
        None
    };
    Ok(Some(PackageFiles {
        overrides,
        manifest: legacy,
    }))
}

pub(crate) fn unshare_command(spec: &Bwrap, temp: &Path) -> Result<Vec<String>, String> {
    let root = temp.join("sandbox");
    for dir in ["usr", "workspace", "tmp", "proc", "dev", "toolchains/elan"] {
        fs::create_dir_all(root.join(dir)).map_err(|e| e.to_string())?;
    }
    for name in ["bin", "sbin", "lib", "lib64"] {
        std::os::unix::fs::symlink(format!("usr/{name}"), root.join(name))
            .map_err(|e| e.to_string())?;
    }
    let mut args = [
        "--user",
        "--map-root-user",
        "--net",
        "--mount",
        "--pid",
        "--fork",
        "--kill-child=SIGKILL",
        "/bin/sh",
        "-ceu",
        include_str!("../resources/unshare-lean.sh"),
        "--",
        root.to_str().ok_or("math_path_invalid")?,
        &spec.candidate_root,
        &spec.project_relative,
        &spec.toolchain_root,
        &spec.toolchain_bin,
        &spec.runtime_root,
        "/workspace/.deepscientist-test-counter",
        &spec.test_axioms,
        &spec.lake_packages_path,
        spec.lake_package_overrides_path.as_deref().unwrap_or(""),
        spec.lake_manifest_path.as_deref().unwrap_or(""),
        &spec.command,
    ]
    .map(str::to_owned)
    .to_vec();
    args.extend_from_slice(&spec.command_args);
    Ok(args)
}
pub(crate) fn container_command(spec: &Bwrap, image: &str) -> Vec<String> {
    let project = if spec.project_relative.is_empty() {
        "/workspace".into()
    } else {
        format!("/workspace/{}", spec.project_relative)
    };
    let mut args = [
        "run",
        "--rm",
        "--network=none",
        "--pull=never",
        "--read-only",
        "--pids-limit=256",
        "--memory=8g",
        "--cpus=4",
        "--ulimit",
        "nofile=4096:4096",
        "--ulimit",
        "fsize=67108864:67108864",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--user",
    ]
    .map(str::to_owned)
    .to_vec();
    args.push(format!("{}:{}", unsafe { libc::getuid() }, unsafe {
        libc::getgid()
    }));
    args.extend(
        [
            "--tmpfs",
            "/tmp:rw,nosuid,nodev,mode=1777",
            "--tmpfs",
            "/etc:ro,nosuid,nodev,noexec,mode=755",
        ]
        .map(str::to_owned),
    );
    let mut mount = |src: &str, dst: &str, flags: &str| {
        if !src.is_empty() {
            args.extend([
                "--mount".into(),
                format!("type=bind,src={src},dst={dst}{flags}"),
            ]);
        }
    };
    mount(&spec.candidate_root, "/workspace", "");
    mount(&spec.toolchain_root, "/toolchains/elan", ",ro");
    mount(&spec.runtime_root, "/runtime/node", ",ro");
    mount(
        &spec.lake_packages_path,
        &format!("{project}/.lake/packages"),
        ",ro",
    );
    mount(
        spec.lake_package_overrides_path.as_deref().unwrap_or(""),
        &format!("{project}/.lake/package-overrides.json"),
        ",ro",
    );
    mount(
        spec.lake_manifest_path.as_deref().unwrap_or(""),
        &format!("{project}/lake-manifest.json"),
        ",ro",
    );
    args.extend(["--workdir".into(), project]);
    let mut path = String::new();
    if !spec.runtime_root.is_empty() {
        path.push_str("/runtime/node:/runtime/node/bin:");
    }
    if !spec.toolchain_bin.is_empty() {
        path.push_str(&spec.toolchain_bin);
        path.push(':');
    }
    path.push_str("/usr/local/bin:/usr/bin:/bin");
    for (key, value) in [
        ("PATH", path.as_str()),
        ("HOME", "/tmp"),
        ("TMPDIR", "/tmp"),
        ("LANG", "C.UTF-8"),
        ("ELAN_HOME", "/toolchains/elan"),
        ("LEAN_NUM_THREADS", "1"),
        ("LEAN_STACK_SIZE_KB", "8192"),
        ("DEEPSCIENTIST_TEST_LEAN_COUNTER", &spec.test_counter),
        ("DEEPSCIENTIST_TEST_LEAN_AXIOMS", &spec.test_axioms),
    ] {
        if !value.is_empty() {
            args.extend(["--env".into(), format!("{key}={value}")]);
        }
    }
    args.push(image.into());
    args.push(spec.command.clone());
    args.extend_from_slice(&spec.command_args);
    args
}
