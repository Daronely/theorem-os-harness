//! Environment preflight. All subprocesses receive the same credential-filtered math environment as Lean.
mod project;
mod provider;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    env,
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::environment;
type Result<T> = std::result::Result<T, String>;
const HELP: &str = "Usage: theorem-os doctor [--project DIR] [--codex FILE] [--network] [--lean-only] [--prepare] [--cache-dir DIR] [--json]\nChecks local tools, login, sandbox permissions and pinned project dependencies without model calls.\n--lean-only skips Codex checks for the preset tutorial replay.\n--prepare also builds or mounts and verifies the reusable immutable dependency image.\n--network also checks the provider HTTP route without credentials or inference.\nExit 1 means a required check failed; warnings do not change the exit code.";

#[derive(Default)]
struct Checks(Vec<Value>);
impl Checks {
    fn add(&mut self, id: &str, status: &str, message: impl Into<String>, fix: Option<&str>) {
        let mut value = json!({"id":id,"status":status,"message":message.into()});
        if let Some(fix) = fix {
            value["fix"] = fix.into();
        }
        self.0.push(value);
    }
    fn outcome(&mut self, id: &str, success: bool, ok: &str, fail: &str, fix: &str) {
        if success {
            self.add(id, "pass", ok, None);
        } else {
            self.add(id, "fail", fail, Some(fix));
        }
    }
    fn tool(
        &mut self,
        env: &Value,
        id: &str,
        names: &[&str],
        fix: &str,
        required: bool,
    ) -> Option<PathBuf> {
        let file = names.iter().find_map(|name| executable(name, env));
        match &file {
            Some(file) => self.add(id, "pass", format!("{id}: {}", file.display()), None),
            None => self.add(
                id,
                if required { "fail" } else { "warn" },
                format!("{id}: not found."),
                Some(fix),
            ),
        }
        file
    }
    fn finish(self, as_json: bool) -> u8 {
        let failed = self.0.iter().any(|c| c["status"] == "fail");
        if as_json {
            let report =
                json!({"status":if failed {"needs_attention"} else {"ready"},"checks":self.0});
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        } else {
            println!("TheoremOS environment check\n");
            for check in self.0 {
                println!(
                    "[{}] {}",
                    check["status"].as_str().unwrap().to_uppercase(),
                    check["message"].as_str().unwrap()
                );
                if let Some(fix) = check["fix"].as_str() {
                    println!("       {fix}");
                }
            }
            println!(
                "\n{}\nThis check does not start a model session or verify a proof.",
                if failed {
                    "Resolve the failures above, then run doctor again."
                } else {
                    "Basic checks passed. Review any warnings, then run the problem startup preflight."
                }
            );
        }
        u8::from(failed)
    }
}
fn access(path: &Path, mode: i32) -> bool {
    CString::new(path.as_os_str().as_bytes())
        .is_ok_and(|s| unsafe { libc::access(s.as_ptr(), mode) == 0 })
}
fn executable(name: &str, env: &Value) -> Option<PathBuf> {
    let candidates = if name.contains('/') {
        vec![theoremos_library::io::absolute(Path::new(name)).ok()?]
    } else {
        env["PATH"]
            .as_str()
            .unwrap_or("")
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(|dir| Path::new(dir).join(name))
            .collect()
    };
    candidates
        .into_iter()
        .find(|path| access(path, libc::X_OK) && path.is_file())
}
async fn probe(file: &Path, args: &[&str], at: &Path, env: &Value, timeout: u64) -> Value {
    let mut command = tokio::process::Command::new(file);
    command.args(args).current_dir(at).env_clear().envs(
        env.as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|s| (k, s))),
    );
    theoremos_supervision::capture::run(
        command,
        2000,
        Some(Duration::from_secs(timeout)),
        std::future::pending(),
    )
    .await
    .unwrap_or(Value::Null)
}
#[derive(Default)]
struct Options {
    project: Option<String>,
    codex: Option<String>,
    cache_dir: Option<String>,
    network: bool,
    lean_only: bool,
    json: bool,
    prepare: bool,
    help: bool,
}
fn options(args: &[String]) -> Result<Options> {
    let mut opts = Options::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if matches!(key, "--project" | "--codex" | "--cache-dir") {
            let value = inline
                .or_else(|| {
                    iter.next()
                        .filter(|v| !v.starts_with('-'))
                        .map(String::as_str)
                })
                .ok_or_else(|| format!("Option '{key}' needs an argument"))?
                .to_owned();
            match key {
                "--project" => opts.project = Some(value),
                "--codex" => opts.codex = Some(value),
                _ => opts.cache_dir = Some(value),
            }
        } else if inline.is_none() {
            match key {
                "--network" => opts.network = true,
                "--lean-only" => opts.lean_only = true,
                "--json" => opts.json = true,
                "--prepare" => opts.prepare = true,
                "--help" | "-h" => opts.help = true,
                _ => return Err(format!("Unknown option '{key}'")),
            }
        } else {
            return Err(format!("Option '{key}' does not take an argument"));
        }
    }
    Ok(opts)
}

async fn diagnose(o: &Options) -> Result<Checks> {
    let mut checks = Checks::default();
    if o.project.as_ref().is_some_and(|p| p.trim().is_empty()) {
        checks.add(
            "project-toolchain",
            "fail",
            "--project requires a nonempty directory.",
            Some("Pass the Lean project directory or omit --project for host checks."),
        );
        return Ok(checks);
    }
    checks.add("platform", "pass", "System: linux", None);
    let home = env::var("HOME").unwrap_or_default();
    let supplied = env::var("DEEPSCIENTIST_MATH_ENV_FILE").unwrap_or_default();
    let file = if supplied.trim().is_empty() {
        format!("{home}/.config/deepscientist-math/math.env")
    } else {
        supplied.trim().to_string()
    };
    let source = env::vars().map(|(k, v)| (k, v.into())).collect();
    let env = if supplied.is_empty() || access(Path::new(&file), libc::R_OK) {
        environment::resolve(source, &file, std::slice::from_ref(&home)).ok()
    } else {
        None
    };
    let Some(env) = env.map(Value::Object) else {
        checks.add("environment","fail","The mathematics environment file is missing, unreadable or invalid.",Some("Check DEEPSCIENTIST_MATH_ENV_FILE and the template at examples/imo2026/math.env.example."));
        return Ok(checks);
    };
    checks.add(
        "environment",
        "pass",
        if Path::new(&file).exists() {
            format!("Environment: {file}")
        } else {
            "Using the current shell environment.".into()
        },
        None,
    );
    let node = checks.tool(
        &env,
        "node",
        &["node"],
        "Install Node.js 22 or newer to use the compatibility build tools.",
        false,
    );
    let bun = checks.tool(
        &env,
        "bun",
        &["bun"],
        "Install Bun 1.2 or newer to use the compatibility runtime.",
        false,
    );
    let git = checks.tool(
        &env,
        "git",
        &["git"],
        "Install Git and add it to PATH.",
        true,
    );
    checks.tool(
        &env,
        "python",
        &["/usr/bin/python3"],
        "Install Python 3 at /usr/bin/python3.",
        true,
    );
    checks.tool(
        &env,
        "flock",
        &["/usr/bin/flock"],
        "Install util-linux, including /usr/bin/flock.",
        true,
    );
    let lean = checks.tool(
        &env,
        "lean",
        &["lean"],
        "Install Elan and the Lean toolchain required by the problem.",
        true,
    );
    checks.tool(
        &env,
        "lake",
        &["lake"],
        "Add the Lean / Elan bin directory to PATH in your mathematics environment.",
        true,
    );
    let codex_path = o
        .codex
        .as_ref()
        .filter(|s| !s.is_empty())
        .cloned()
        .or_else(|| {
            env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
                .ok()
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "codex".into());
    let codex = if o.lean_only {
        None
    } else {
        checks.tool(
            &env,
            "codex",
            &[&codex_path],
            "Install Codex CLI or pass --codex /absolute/path/to/codex.",
            true,
        )
    };
    let bwrap = checks.tool(
        &env,
        "bwrap",
        &["bwrap"],
        "Install Bubblewrap and enable unprivileged user namespaces.",
        true,
    );
    let cwd = env::current_dir().map_err(|e| e.to_string())?;
    let pattern = Regex::new(r"^v?([0-9]+)\.([0-9]+)\.([0-9]+)").unwrap();
    for (id, tool, label, minimum) in [
        ("node-version", node, "Node.js 22+", (22, 0)),
        ("bun-version", bun, "Bun 1.2+", (1, 2)),
    ] {
        if let Some(tool) = tool {
            let result = probe(&tool, &["--version"], &cwd, &env, 5).await;
            let version = pattern.captures(result["stdout"].as_str().unwrap_or("").trim());
            let ok = result["exitCode"] == 0
                && version.as_ref().is_some_and(|c| {
                    (
                        c[1].parse::<u64>().unwrap_or(u64::MAX),
                        c[2].parse::<u64>().unwrap_or(u64::MAX),
                    ) >= minimum
                });
            let message = format!(
                "{label}: {}.",
                version
                    .as_ref()
                    .map_or("version unavailable", |c| c.get(0).unwrap().as_str())
            );
            let fix = format!("Install {label} to use the compatibility tools.");
            checks.add(
                id,
                if ok { "pass" } else { "warn" },
                message,
                (!ok).then_some(fix.as_str()),
            );
        }
    }
    if let Some(git) = git {
        checks.outcome(
            "git-executable",
            probe(&git, &["--version"], &cwd, &env, 5).await["exitCode"] == 0,
            "Git can run.",
            "Git could not run.",
            "Check your Git installation.",
        );
    }
    let profile = env::var("CODEX_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{home}/.config/deepscientist/math-sol-codex"));
    if let Some(codex) = codex {
        provider::auth(&mut checks, &codex, &profile, &cwd, &env).await;
    }
    if let Some(bwrap) = bwrap {
        let result = probe(
            &bwrap,
            &[
                "--unshare-all",
                "--die-with-parent",
                "--ro-bind",
                "/",
                "/",
                "--proc",
                "/proc",
                "--dev",
                "/dev",
                "--",
                "/bin/true",
            ],
            &cwd,
            &env,
            5,
        )
        .await;
        checks.outcome("sandbox",result["exitCode"]==0,"Bubblewrap can create an isolated process.","Bubblewrap is installed, but an isolated process could not start.","Check user namespace permissions on this host, or use a Linux host that permits Bubblewrap.");
    }
    checks.tool(
        &env,
        "squashfs",
        &["mksquashfs"],
        "Install squashfs-tools for immutable Mathlib dependencies.",
        false,
    );
    checks.tool(
        &env,
        "fuse-mount",
        &["squashfuse", "snapfuse"],
        "Install squashfuse or snapfuse for immutable Mathlib dependencies.",
        false,
    );
    checks.tool(
        &env,
        "fuse-unmount",
        &["fusermount3", "fusermount"],
        "Install fuse3 or fuse for immutable Mathlib dependencies.",
        false,
    );
    if fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/fuse")
        .is_ok()
    {
        checks.add(
            "fuse-permission",
            "pass",
            "/dev/fuse can be opened. A real mount is checked during problem preparation.",
            None,
        );
    } else {
        checks.add("fuse-permission","warn","/dev/fuse is unavailable or cannot be opened.",Some("Mathlib runs need FUSE access. Check device permissions and container/host mount settings."));
    }
    project::checks(&mut checks, o, lean.as_deref(), &cwd, &env).await;
    if o.network {
        provider::network(&mut checks, &profile, &cwd, &env).await;
    }
    Ok(checks)
}
pub fn run(args: &[String]) -> Result<u8> {
    let options = options(args)?;
    if options.help {
        println!("{HELP}");
        return Ok(0);
    }
    if options.lean_only && options.network {
        return Err("--lean-only cannot be combined with --network.".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(runtime.block_on(diagnose(&options))?.finish(options.json))
}
