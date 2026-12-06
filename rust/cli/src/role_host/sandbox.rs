mod library_snapshot;

use super::{BASE_URL, BWRAP, CAPABILITY, CODEX, RoleInput};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Read,
    os::{fd::AsRawFd, unix::fs::PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{
    configuration::canonical_json,
    environment::Env,
    image::{self, Mounted, hash},
    packages,
    worker::Cancellation,
};
use theoremos_library::{io, lean_task};
use tokio::{process::Command, sync::watch, time::Instant};

type Result<T> = std::result::Result<T, String>;

struct CancelImage(watch::Sender<bool>);

impl Drop for CancelImage {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}
const CONTRACT: [(&str, usize); 3] = [
    ("INPUT.json", 8_000_000),
    ("ROLE.md", 256_000),
    ("OUTPUT.schema.json", 1_000_000),
];
pub(crate) const HARNESS: &str = "/opt/harness/bin/agent";
const PROFILE: &str = "/profile";
const PACKAGES: &str = "/opt/lean-packages";

pub struct Sandbox {
    directory: tempfile::TempDir,
    _image: Option<Mounted>,
    packages: Option<fs::File>,
    pub args: Vec<String>,
    pub receipt: Value,
    pub schema: Option<Value>,
    workspace: PathBuf,
}

enum Access<'a> {
    Authoring,
    Audit(Option<&'a Value>),
    Proof(&'a [(&'a Path, &'a str)]),
}

pub(super) fn err(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "math_path_invalid".into())
}

pub(crate) fn native(file: &Path) -> Result<PathBuf> {
    let path = fs::canonicalize(file).map_err(err)?;
    let mut reader = fs::File::open(&path).map_err(err)?;
    let mut magic = [0; 4];
    if !reader.metadata().map_err(err)?.is_file()
        || reader.metadata().map_err(err)?.permissions().mode() & 0o111 == 0
        || reader.read_exact(&mut magic).is_err()
        || &magic != b"\x7fELF"
    {
        return Err("formalization_sandbox_native_executable_required".into());
    }
    Ok(path)
}

pub(crate) fn codex(executable: &str) -> Result<(PathBuf, Option<PathBuf>)> {
    let path = Path::new(executable);
    let file = if path.is_absolute() {
        path.to_owned()
    } else {
        env::var_os("PATH")
            .into_iter()
            .flat_map(|paths| env::split_paths(&paths).collect::<Vec<_>>())
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(path))
            .find(|candidate| candidate.is_file())
            .ok_or("formalization_sandbox_codex_unavailable")?
    };
    let canonical = fs::canonicalize(file).map_err(err)?;
    let selected = if canonical.extension().is_some_and(|e| e == "js") {
        let root = canonical
            .parent()
            .and_then(Path::parent)
            .ok_or("formalization_sandbox_codex_launcher_unsupported")?;
        let package: Value =
            serde_json::from_str(&io::text(&root.join("package.json"), 128 * 1024)?)
                .map_err(err)?;
        if package["name"] != "@openai/codex" {
            return Err("formalization_sandbox_codex_launcher_unsupported".into());
        }
        let (platform, triple) = match env::consts::ARCH {
            "x86_64" => ("x64", "x86_64-unknown-linux-musl"),
            "aarch64" => ("arm64", "aarch64-unknown-linux-musl"),
            _ => return Err("formalization_sandbox_architecture_unsupported".into()),
        };
        let platform = format!("codex-linux-{platform}");
        [
            root.join("vendor"),
            root.join("node_modules/@openai")
                .join(&platform)
                .join("vendor"),
            root.with_file_name(platform).join("vendor"),
        ]
        .into_iter()
        .flat_map(|vendor| ["bin/codex", "codex/codex"].map(|bin| vendor.join(triple).join(bin)))
        .find_map(|file| native(&file).ok())
        .ok_or("formalization_sandbox_codex_native_unavailable")?
    } else {
        native(&canonical)?
    };
    let vendor = selected
        .parent()
        .and_then(Path::parent)
        .filter(|path| path.join("codex-package.json").is_file())
        .map(Path::to_owned);
    Ok((selected, vendor))
}

fn toolchain(pin: &str, environment: &Env) -> Result<PathBuf> {
    let name = pin.replace('/', "--").replace(':', "---");
    environment
        .get("ELAN_HOME")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .into_iter()
        .chain(
            environment
                .get("DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS")
                .and_then(Value::as_str)
                .into_iter()
                .flat_map(|paths| env::split_paths(paths).collect::<Vec<_>>()),
        )
        .chain(env::home_dir().map(|home| home.join(".elan")))
        .flat_map(|root| [root.join("toolchains").join(&name), root])
        .filter_map(|path| fs::canonicalize(path).ok())
        .find(|path| {
            path.join("lib/lean").is_dir()
                && native(&path.join("bin/lean")).is_ok()
                && native(&path.join("bin/lake")).is_ok()
        })
        .ok_or_else(|| "formalization_sandbox_lean_toolchain_unavailable".into())
}

pub(crate) fn bind(
    args: &mut Vec<String>,
    source: &Path,
    target: &str,
    read_only: bool,
) -> Result<()> {
    args.extend([
        if read_only { "--ro-bind" } else { "--bind" }.into(),
        path_text(source)?.into(),
        target.into(),
    ]);
    Ok(())
}

fn set_env(args: &mut Vec<String>, key: &str, value: &str) {
    args.extend(["--setenv".into(), key.into(), value.into()]);
}

fn staged(path: &Path, data: &str) -> Result<()> {
    fs::write(path, data).map_err(err)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o400)).map_err(err)
}

fn protocol_text(path: &Path, limit: usize) -> Result<String> {
    // This reader also rejects links and inode changes and preserves UTF-8 bytes.
    String::from_utf8(crate::edit::read(path, limit as u64).map_err(err)?).map_err(err)
}

impl Sandbox {
    pub async fn prepare(input: &RoleInput<'_>) -> Result<Self> {
        let environment = crate::formalize::resume::environment()?;
        Self::prepare_with_environment(input, &environment).await
    }

    pub async fn prepare_with_environment(
        input: &RoleInput<'_>,
        environment: &theoremos_lean::environment::Env,
    ) -> Result<Self> {
        let (executable, vendor) = codex(input.role["executable"].as_str().unwrap_or_default())?;
        Self::prepare_inner(
            input,
            &executable,
            CODEX,
            vendor.as_deref(),
            environment,
            Access::Authoring,
        )
        .await
    }

    pub(crate) async fn prepare_audit(
        input: &RoleInput<'_>,
        environment: &Env,
        library: Option<&Value>,
    ) -> Result<Self> {
        let (executable, vendor) = codex(input.role["executable"].as_str().unwrap_or_default())?;
        Self::prepare_inner(
            input,
            &executable,
            CODEX,
            vendor.as_deref(),
            environment,
            Access::Audit(library),
        )
        .await
    }

    pub(crate) async fn prepare_harness(input: &RoleInput<'_>, executable: &Path) -> Result<Self> {
        let executable = native(executable)?;
        let environment = crate::formalize::resume::environment()?;
        Self::prepare_inner(
            input,
            &executable,
            HARNESS,
            None,
            &environment,
            Access::Authoring,
        )
        .await
    }

    pub(crate) async fn prepare_proof_harness(
        input: &RoleInput<'_>,
        executable: &Path,
        environment: &Env,
        files: &[(&Path, &str)],
    ) -> Result<Self> {
        let executable = native(executable)?;
        Self::prepare_inner(
            input,
            &executable,
            HARNESS,
            None,
            environment,
            Access::Proof(files),
        )
        .await
    }

    async fn prepare_inner(
        input: &RoleInput<'_>,
        executable: &Path,
        executable_mount: &str,
        vendor: Option<&Path>,
        environment: &Env,
        access: Access<'_>,
    ) -> Result<Self> {
        let workspace = io::resolve(input.workspace)?;
        if !workspace.is_dir() {
            return Err("formalization_sandbox_input_unavailable".into());
        }
        let configuration = lean_task::current_environment(input.environment)
            .ok_or("formalization_sandbox_environment_invalid")?;
        let pin = configuration["toolchain"].as_str().unwrap();
        let lean = toolchain(pin, environment)?;
        let launcher = native(&env::current_exe().map_err(err)?)?;
        let directory = tempfile::Builder::new()
            .prefix("theoremos-role-")
            .tempdir()
            .map_err(err)?;
        let root = directory.path();
        let mut hashes = Vec::new();
        let is_proof = matches!(access, Access::Proof(_));
        for (name, limit) in CONTRACT.into_iter().filter(|_| !is_proof) {
            let file = workspace.join(name);
            io::canonical(&file)?;
            let text = protocol_text(&file, limit)?;
            if name == "OUTPUT.schema.json" {
                let schema: Value = serde_json::from_str(&text).map_err(err)?;
                if input
                    .output_schema
                    .is_some_and(|expected| canonical_json(&schema) != canonical_json(expected))
                {
                    return Err("formalization_sandbox_output_schema_mismatch".into());
                }
            }
            staged(&root.join(name), &text)?;
            hashes.push(hash(text));
        }
        let mut lean_path = vec!["/opt/lean/lib/lean".to_owned()];
        let library = if let Access::Audit(Some(pin)) = access {
            let snapshot = root.join("library");
            let receipt = library_snapshot::stage(&snapshot, pin, configuration)?;
            lean_path.push(format!(
                "{}/{}",
                library_snapshot::ROOT,
                library_snapshot::BUILD
            ));
            Some((snapshot, receipt))
        } else {
            None
        };
        let (image, packages_file, packages_receipt, mathlib) = if configuration["mathlibRevision"]
            .is_string()
        {
            let project = root.join("project");
            fs::create_dir(&project).map_err(err)?;
            let files = lean_task::bytes_for(configuration)?;
            for name in ["lean-toolchain", "lakefile.toml", "lake-manifest.json"] {
                fs::write(project.join(name), files[name].as_str().unwrap()).map_err(err)?;
            }
            let trusted = environment
                .get("DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let packages = packages::verified_cache(&project, &project, trusted)
                .ok_or("formalization_sandbox_pinned_mathlib_unavailable")?;
            let cache = image::cache_root();
            let vars = json!({"PATH":environment.get("PATH").and_then(Value::as_str).unwrap_or("/usr/bin:/bin")});
            let (cancel, receive) = watch::channel(false);
            let _cancel_on_drop = CancelImage(cancel);
            let timeout = Some(input.deadline.saturating_duration_since(Instant::now()));
            let cancel = Cancellation::new(receive);
            let mounted = match access {
                Access::Authoring | Access::Proof(_) => {
                    image::open_bounded(project, packages, cache, vars, timeout, cancel).await?
                }
                Access::Audit(_) => {
                    image::open_sources_bounded(project, packages, cache, timeout, cancel).await?
                }
            };
            let descriptor = &mounted.descriptor;
            let mount = fs::File::open(descriptor["rootPath"].as_str().unwrap()).map_err(err)?;
            let manifest: Value =
                serde_json::from_str(files["lake-manifest.json"].as_str().unwrap()).map_err(err)?;
            let package_lib = if pin.ends_with(":v4.8.0") {
                ".lake/build/lib"
            } else {
                ".lake/build/lib/lean"
            };
            let mut mathlib = false;
            for package in manifest["packages"]
                .as_array()
                .ok_or("formalization_sandbox_manifest_invalid")?
            {
                let name = package["name"]
                    .as_str()
                    .filter(|name| {
                        !name.is_empty()
                            && name
                                .bytes()
                                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    })
                    .ok_or("formalization_sandbox_package_name_invalid")?;
                mathlib |= name == "mathlib";
                lean_path.push(format!("{PACKAGES}/{name}/{package_lib}"));
            }
            let mut receipt =
                json!({"kind":"sealed","root":PACKAGES,"identity":descriptor["identity"]});
            if matches!(access, Access::Audit(_)) {
                if descriptor["contents"] != "sources" {
                    return Err("formalization_sandbox_package_contents_changed".into());
                }
                receipt["contents"] = "sources".into();
            }
            (Some(mounted), Some(mount), receipt, mathlib)
        } else {
            (None, None, json!({"kind":"none"}), false)
        };

        let mut args = [
            "--unshare-user",
            "--uid",
            "0",
            "--gid",
            "0",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--cap-drop",
            "ALL",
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
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/role",
            "--dir",
            "/run",
            "--dir",
            "/opt/formalization",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        bind(&mut args, &workspace, "/workspace", false)?;
        for (name, _) in CONTRACT.into_iter().filter(|_| !is_proof) {
            bind(
                &mut args,
                &root.join(name),
                &format!("/workspace/{name}"),
                true,
            )?;
        }
        if let Access::Proof(files) = access {
            for (source, target) in files {
                bind(&mut args, source, target, true)?;
            }
        }
        if let Some(vendor) = vendor {
            bind(&mut args, vendor, "/opt/codex", true)?;
        }
        bind(&mut args, executable, executable_mount, true)?;
        bind(&mut args, &lean, "/opt/lean", true)?;
        bind(
            &mut args,
            &launcher,
            "/opt/formalization/role-launcher",
            true,
        )?;
        if packages_file.is_some() {
            args.extend(["--ro-bind-fd".into(), "3".into(), PACKAGES.into()]);
        }
        if let Some((snapshot, _)) = &library {
            bind(&mut args, snapshot, library_snapshot::ROOT, true)?;
        }
        args.extend(["--chdir".into(), "/workspace".into()]);
        for (key, value) in [
            (
                "PATH",
                "/opt/codex/codex-path:/opt/codex/path:/opt/lean/bin:/usr/bin:/bin",
            ),
            ("HOME", "/home/role"),
            ("CODEX_HOME", PROFILE),
            ("TMPDIR", "/tmp"),
            ("LANG", "C.UTF-8"),
            ("LAKE_HOME", "/tmp/lake"),
            ("ELAN_HOME", "/tmp/elan"),
            ("LEAN_NUM_THREADS", "1"),
            ("LEAN_PATH", &lean_path.join(":")),
        ] {
            set_env(&mut args, key, value);
        }
        if mathlib {
            set_env(&mut args, "MATHLIB_ROOT", "/opt/lean-packages/mathlib");
        }
        let mut receipt = json!({
            "schema":"theorem-os.formalization-sandbox.v2",
            "backend":"bwrap","workspace":"/workspace","profile":PROFILE,
            "namespaces":["user","mount","pid","ipc","uts","net"],"network":"role-model-relay-only",
            "credentials":"host-only","input":if is_proof {"proof-worktree"} else {"read-only"},"toolchain":pin,
            "environmentDigest":configuration["dependencyDigest"],
            "executableSha256":hash(fs::read(executable).map_err(err)?),
            "inputSha256":hashes.first(),"roleInstructionsSha256":hashes.get(1),"outputSchemaSha256":hashes.get(2),
            "packages":packages_receipt,
        });
        if let Some((_, library_receipt)) = library {
            receipt["library"] = library_receipt;
        }
        Ok(Self {
            directory,
            _image: image,
            packages: packages_file,
            args,
            receipt,
            schema: input.output_schema.cloned(),
            workspace,
        })
    }

    pub fn socket(&self) -> PathBuf {
        self.directory.path().join("model.sock")
    }

    pub fn descriptors(&self) -> Vec<i32> {
        self.packages.iter().map(AsRawFd::as_raw_fd).collect()
    }

    pub(crate) fn configure_harness(
        &mut self,
        environment: &std::collections::BTreeMap<String, String>,
        files: &std::collections::BTreeMap<String, String>,
    ) -> Result<()> {
        let profile = self.directory.path().join("profile");
        fs::create_dir(&profile).map_err(err)?;
        bind(&mut self.args, &profile, PROFILE, false)?;
        for (name, content) in files {
            let file = profile.join(name);
            fs::create_dir_all(file.parent().unwrap()).map_err(err)?;
            staged(&file, content)?;
            bind(&mut self.args, &file, &format!("{PROFILE}/{name}"), true)?;
        }
        let socket = self.socket();
        bind(&mut self.args, &socket, "/run/model.sock", true)?;
        for (key, value) in environment {
            set_env(&mut self.args, key, value);
        }
        self.receipt["providerId"] = "cli".into();
        Ok(())
    }

    pub(crate) fn harness_prompt(
        &self,
        args: &mut Vec<String>,
        text: &str,
        stdin: bool,
    ) -> Result<tempfile::NamedTempFile> {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new_in(self.directory.path()).map_err(err)?;
        file.write_all(text.as_bytes()).map_err(err)?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o400))
            .map_err(err)?;
        bind(args, file.path(), "/run/role-prompt", true)?;
        if stdin {
            set_env(args, "FORMALIZATION_ROLE_STDIN", "/run/role-prompt");
        }
        Ok(file)
    }

    pub(crate) fn inherit_packages(&self, command: &mut Command) {
        if let Some(file) = &self.packages {
            let fd = file.as_raw_fd();
            unsafe {
                command.pre_exec(move || {
                    if fd != 3 && libc::dup2(fd, 3) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
    }

    pub fn configure(
        &mut self,
        provider: &str,
        model: &str,
        effort: &str,
        token: &str,
    ) -> Result<()> {
        let profile = self.directory.path().join("profile");
        fs::create_dir(&profile).map_err(err)?;
        let mut config = json!({
            "model":model,"model_provider":provider,"model_reasoning_effort":effort,
            "web_search":"disabled","approval_policy":"never",
            "sandbox_mode":"danger-full-access","allow_login_shell":false,
            "model_providers":{(provider):{"name":"Isolated role model relay","base_url":BASE_URL,
                "wire_api":"responses","env_key":CAPABILITY,"requires_openai_auth":false,
                "request_max_retries":0,"stream_max_retries":0}},
            "features":{"apps":false,"plugins":false,"multi_agent":false,"multi_agent_v2":false,
                "goals":false,"shell_snapshot":false,"view_image":false},
            "shell_environment_policy":{"inherit":"all","exclude":[CAPABILITY]},
            "history":{"persistence":"none"},"analytics":{"enabled":false},
        });
        let catalog = if provider == "sub2api" {
            config["model_catalog_json"] = "/profile/models.json".into();
            include_str!("models.json")
        } else {
            r#"{"models":[]}"#
        };
        let config = toml::to_string(&config).map_err(err)?;
        bind(&mut self.args, &profile, PROFILE, false)?;
        for (name, content) in [("config.toml", config.as_str()), ("models.json", catalog)] {
            let file = profile.join(name);
            staged(&file, content)?;
            bind(&mut self.args, &file, &format!("{PROFILE}/{name}"), true)?;
        }
        let socket = self.socket();
        bind(&mut self.args, &socket, "/run/model.sock", true)?;
        set_env(&mut self.args, CAPABILITY, token);
        self.receipt["providerId"] = provider.into();
        self.receipt["profileDigest"] =
            hash(canonical_json(&json!({"config":config,"catalog":catalog}))).into();
        Ok(())
    }

    pub async fn check(&mut self, deadline: Instant) -> Result<()> {
        let namespace_ids = ["user", "mnt", "pid", "ipc", "uts", "net"]
            .map(|name| {
                fs::read_link(format!("/proc/self/ns/{name}"))
                    .map(|link| link.to_string_lossy().into_owned())
            })
            .into_iter()
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(err)?;
        let mut command = Command::new(BWRAP);
        command.env_clear().args(&self.args).args([
            "--",
            "/opt/formalization/role-launcher",
            "__role-canary",
            &json!(namespace_ids).to_string(),
            path_text(&self.workspace)?,
            self.receipt["toolchain"].as_str().unwrap(),
            self.receipt["inputSha256"].as_str().unwrap_or("-"),
            self.receipt["roleInstructionsSha256"]
                .as_str()
                .unwrap_or("-"),
            self.receipt["outputSchemaSha256"].as_str().unwrap_or("-"),
        ]);
        self.inherit_packages(&mut command);
        let time = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(15));
        let result =
            theoremos_supervision::capture::run(command, 2048, Some(time), std::future::pending())
                .await
                .map_err(err)?;
        if result["exitCode"] != 0 {
            return Err(format!(
                "formalization_sandbox_canary_failed: {}",
                result["stderr"].as_str().unwrap_or("").trim()
            ));
        }
        self.receipt["canary"] = "passed".into();
        Ok(())
    }
}

pub fn canary(args: &[String]) -> Result<u8> {
    let [namespaces, host, pin, input, instructions, schema] = args else {
        return Err("formalization_sandbox_canary_invalid".into());
    };
    let ids: Vec<String> = serde_json::from_str(namespaces).map_err(err)?;
    let names = ["user", "mnt", "pid", "ipc", "uts", "net"];
    if ids.len() != names.len() || Path::new(host).exists() {
        return Err("formalization_sandbox_host_visible".into());
    }
    for (name, identity) in names.into_iter().zip(ids) {
        if fs::read_link(format!("/proc/self/ns/{name}")).map_err(err)? == Path::new(&identity) {
            return Err(format!("formalization_sandbox_namespace_shared:{name}"));
        }
    }
    for ((name, limit), expected) in CONTRACT
        .into_iter()
        .zip([input, instructions, schema])
        .filter(|(_, expected)| *expected != "-")
    {
        let path = Path::new("/workspace").join(name);
        if hash(protocol_text(&path, limit)?) != *expected
            || fs::OpenOptions::new().append(true).open(&path).is_ok()
        {
            return Err(format!("formalization_sandbox_protocol_changed:{name}"));
        }
    }
    let version = std::process::Command::new("/opt/lean/bin/lean")
        .arg("--version")
        .output()
        .map_err(err)?;
    let expected = pin
        .strip_prefix("leanprover/lean4:v")
        .ok_or("formalization_sandbox_toolchain_invalid")?;
    if !version.status.success()
        || !String::from_utf8_lossy(&version.stdout).contains(&format!("Lean (version {expected},"))
    {
        return Err("formalization_sandbox_toolchain_changed".into());
    }
    Ok(0)
}
