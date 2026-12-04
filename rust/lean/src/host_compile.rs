//! Start Lake inside Bubblewrap with a descriptor for the verified package directory.
use crate::{health::Binding, sandbox, sealed, tools};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use theoremos_supervision::capture;
use tokio::process::Command;

pub(crate) struct Sandbox {
    pub spec: sandbox::Bwrap,
    pub package_fd: Option<fs::File>,
    pub temp: tempfile::TempDir,
    pub backends: Vec<(&'static str, PathBuf)>,
}
impl Sandbox {
    pub fn command(
        &self,
        backend: &str,
        executable: &Path,
        env: &Value,
    ) -> Result<(Command, Option<tokio::net::UnixStream>), String> {
        let mut cmd = Command::new(executable);
        cmd.current_dir(&self.spec.candidate_root).env_clear();
        for key in ["PATH", "LANG", "LC_ALL"] {
            if let Some(value) = env[key].as_str().filter(|s| !s.is_empty()) {
                cmd.env(key, value);
            }
        }
        let namespace = match backend {
            "bwrap" => {
                let mut spec = self.spec.clone();
                if let Some(fd) = &self.package_fd {
                    spec.lake_packages_fd = Some(capture::inherit(
                        &mut cmd,
                        fd.try_clone().map_err(|e| e.to_string())?.into(),
                    ) as u32);
                }
                let (info, ns) = capture::namespace_pipe(&mut cmd).map_err(|e| e.to_string())?;
                cmd.arg("--info-fd")
                    .arg(info.to_string())
                    .args(spec.arguments(false)?);
                Some(ns)
            }
            "unshare" => {
                cmd.args(sandbox::unshare_command(&self.spec, self.temp.path())?);
                None
            }
            "docker" | "podman" => {
                cmd.args(sandbox::container_command(
                    &self.spec,
                    env["DEEPSCIENTIST_MATH_SANDBOX_IMAGE"]
                        .as_str()
                        .unwrap_or(""),
                ));
                None
            }
            _ => return Err("unknown sandbox backend".into()),
        };
        Ok((cmd, namespace))
    }
}
pub(crate) fn unavailable(message: &str) -> Value {
    let digest = |s: &str| format!("{:x}", Sha256::digest(s));
    json!({"started":false,"exitCode":null,"signal":null,"stdout":"","stderr":message,"stdoutSha256":digest(""),"stderrSha256":digest(message),"timedOut":false,"aborted":false,"errorCode":"SANDBOX_UNAVAILABLE","errorMessage":message,"durationMs":0})
}
pub(crate) const UNAVAILABLE: &str = "Lean verification capability unavailable: this host does not permit the required Linux namespace or container sandbox.";
pub(crate) async fn prepare(
    project: &Path,
    binding: Option<&Binding>,
    env: &Value,
    source_root: &str,
    output: &str,
    file: &str,
) -> Result<Sandbox, String> {
    let err = |e: std::io::Error| e.to_string();
    let packages = binding.map(|b| b.root.clone()).or_else(|| {
        crate::packages::verified_cache(
            project,
            project,
            env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
                .as_str()
                .unwrap_or(""),
        )
    });
    let linked = if packages.is_some() {
        sandbox::package_mount(project, project)?
    } else {
        None
    };
    static IMAGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)@sha256:[0-9a-f]{64}$").unwrap());
    let pinned = env["DEEPSCIENTIST_MATH_SANDBOX_IMAGE"]
        .as_str()
        .is_some_and(|s| IMAGE.is_match(s));
    let mut backends: Vec<_> = ["unshare", "bwrap", "docker", "podman"]
        .into_iter()
        .filter(|kind| matches!(*kind, "bwrap" | "unshare") || pinned)
        .filter_map(|kind| crate::executable(kind, env).map(|p| (kind, p)))
        .collect();
    let preferred = env["DEEPSCIENTIST_MATH_SANDBOX_BACKEND"]
        .as_str()
        .filter(|kind| backends.iter().any(|(b, _)| b == kind))
        .or_else(|| {
            backends
                .iter()
                .map(|(b, _)| *b)
                .find(|kind| matches!(*kind, "docker" | "podman"))
        });
    backends.sort_by_key(|(kind, _)| Some(*kind) != preferred);
    if binding.is_some() || linked.is_some() {
        backends.retain(|(kind, _)| *kind == "bwrap");
    }
    if backends.is_empty() {
        return Err(if binding.is_some(){"Sealed proof environments require the bwrap file-descriptor mount backend."}else{"Lean verification capability unavailable: this host has no supported Linux sandbox backend (unshare, bwrap, Docker, or Podman)."}.into());
    }
    let package_fd = if let Some(binding) = binding {
        let before = binding.root.metadata().map_err(err)?;
        let fd = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(&binding.root)
            .map_err(err)?;
        let actual = fd.metadata().map_err(err)?;
        sealed::verify(project, &binding.descriptor, &binding.root, false)?;
        if !actual.is_dir() || before.dev() != actual.dev() || before.ino() != actual.ino() {
            return Err(
                "Sealed proof environment descriptor changed before sandbox execution.".into(),
            );
        }
        Some(fd)
    } else {
        None
    };
    let temp = tempfile::Builder::new()
        .prefix("theoremos-lean-sandbox-")
        .tempdir()
        .map_err(err)?;
    let home = std::env::home_dir().unwrap_or_default();
    let trusted = tools::trusted_home(env, env, &home).unwrap_or_default();
    let bin = tools::selected_bin(project, env, &trusted).await;
    let root = bin.as_ref().and_then(|b| b.parent()).unwrap_or(&trusted);
    let launcher = if bin.is_some() && binding.is_some() {
        let file = temp.path().join("lean-launcher");
        let mut fd = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o555)
            .open(&file)
            .map_err(err)?;
        fd.write_all(b"#!/bin/sh\nif [ \"$#\" = 1 ] && [ \"$1\" = --print-prefix ]; then printf '%s\\n' '/toolchains/elan'; exit 0; fi\nexec /runtime/pinned-lean/bin/lean \"$@\" -j1\n").map_err(err)?;
        fs::set_permissions(&file, fs::Permissions::from_mode(0o555)).map_err(err)?;
        Some(file)
    } else {
        None
    };
    let overrides = if let Some(packages) = &packages {
        sandbox::package_files(
            project,
            Path::new("/workspace"),
            packages,
            linked.as_deref(),
            temp.path(),
            binding.is_some(),
        )?
    } else {
        None
    };
    let string = |p: PathBuf| p.to_string_lossy().into_owned();
    let runtime = env["DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT"]
        .as_str()
        .and_then(|p| fs::canonicalize(p).ok())
        .filter(|p| p.is_dir());
    let (command, command_args) = if crate::configuration::lakefile(project).is_some() {
        ("lake", sandbox::lake_module(source_root, output, file))
    } else {
        // Each staged module may import only objects harvested from its local dependencies.
        let script = r#"mkdir -p -- "${3%/*}"; export LEAN_PATH="$1"; exec lean --json -j1 -R "$2" -o "$3" "$4""#;
        let args = [
            "-ceu",
            script,
            "--",
            crate::worker::library_dir(project),
            source_root,
            output,
            file,
        ];
        ("/bin/sh", args.into_iter().map(str::to_owned).collect())
    };
    let spec = sandbox::Bwrap {
        candidate_root: project.to_string_lossy().into_owned(),
        runtime_root: runtime.map_or_else(String::new, string),
        toolchain_root: root.to_string_lossy().into_owned(),
        toolchain_bin: if bin.is_some() {
            "/toolchains/elan/bin".into()
        } else {
            String::new()
        },
        lake_packages_path: packages.map(string).unwrap_or_default(),
        lake_packages_mount_path: linked.map(string),
        lean_launcher_path: launcher.map(string),
        lake_package_overrides_path: overrides.as_ref().map(|o| string(o.overrides.clone())),
        lake_manifest_path: overrides.and_then(|o| o.manifest.map(string)),
        command: command.into(),
        command_args,
        test_counter: if env["DEEPSCIENTIST_TEST_LEAN_COUNTER"]
            .as_str()
            .is_some_and(|p| !p.is_empty())
        {
            "/workspace/.deepscientist-test-counter".into()
        } else {
            String::new()
        },
        test_axioms: env["DEEPSCIENTIST_TEST_LEAN_AXIOMS"]
            .as_str()
            .unwrap_or("")
            .into(),
        ..Default::default()
    };
    Ok(Sandbox {
        spec,
        package_fd,
        temp,
        backends,
    })
}
