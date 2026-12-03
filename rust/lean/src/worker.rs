//! Execute advisory file checks inside a worker that already has a sealed project mapping.
use crate::{
    advisory::{CAPTURE_LIMIT, Options, Session},
    environment::{self, Env},
    health::Binding,
    lease, sealed, tools,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{process::Command, sync::watch};

type Result<T> = std::result::Result<T, String>;
#[derive(Clone)]
pub struct Cancellation(watch::Receiver<bool>);
impl Cancellation {
    pub fn new(rx: watch::Receiver<bool>) -> Self {
        Self(rx)
    }
    pub fn stopped(&self) -> bool {
        *self.0.borrow()
    }
    async fn wait(&self) {
        let mut rx = self.0.clone();
        let _ = rx.wait_for(|value| *value).await;
    }
}

struct Worker<'a> {
    project: &'a Path,
    env: Env,
    binding: Option<Binding>,
    cancel: Cancellation,
    started: Instant,
    timeout: Option<Duration>,
    library: &'static str,
}
impl Worker<'_> {
    fn remaining(&self) -> Option<Duration> {
        self.timeout
            .map(|d| d.saturating_sub(self.started.elapsed()))
    }
    async fn stopped(&self) {
        let timeout = async {
            match self.remaining() {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {_=self.cancel.wait()=>(),_=timeout=>()}
    }
    fn stopped_report(&self, start: Instant) -> Value {
        json!({"started":false,"exitCode":null,"timedOut":!self.cancel.stopped(),
        "aborted":self.cancel.stopped(),"durationMs":start.elapsed().as_millis() as u64,"stdout":"","stderr":""})
    }
    async fn compile(&self, file: &str, source_root: &str, output: &str) -> Result<Value> {
        let start = Instant::now();
        let binding = self.binding.as_ref();
        let _lease = if let Some(binding) = binding {
            let verify = || {
                sealed::verify(
                    self.project,
                    &binding.descriptor,
                    &binding.root,
                    binding.mapped,
                )
            };
            verify()?;
            let token = binding.descriptor["leaseToken"].as_str().unwrap();
            let handshake = tokio::time::timeout(
                Duration::from_secs(5),
                lease::acquire(&binding.socket, token),
            );
            let held = tokio::select! {biased;
                _=self.stopped()=>return Ok(self.stopped_report(start)),
                r=handshake=>r.map_err(|_|"Proof environment lease handshake timed out.")??,
            };
            verify()?;
            Some(held)
        } else {
            None
        };
        let env = Value::Object(self.env.clone());
        if let Some(binding) = binding.filter(|b| b.mapped) {
            let Some(cmd) = self
                .worker_command(binding, file, source_root, output, &env)
                .await?
            else {
                return Ok(self.stopped_report(start));
            };
            return self.launch(cmd, None, start).await;
        }

        let sandbox = match crate::host_compile::prepare(
            self.project,
            binding,
            &env,
            source_root,
            output,
            file,
        )
        .await
        {
            Ok(sandbox) => sandbox,
            Err(message) => return Ok(crate::host_compile::unavailable(&message)),
        };
        for (backend, path) in &sandbox.backends {
            let (cmd, namespace) = sandbox.command(backend, path, &env)?;
            let mut report = self.launch(cmd, namespace, start).await?;
            if crate::sandbox::namespace_denied(&report)
                || (matches!(*backend, "docker" | "podman") && report["exitCode"] == 125)
            {
                continue;
            }
            report["sandboxBackend"] = (*backend).into();
            if let Some(counter) = env["DEEPSCIENTIST_TEST_LEAN_COUNTER"]
                .as_str()
                .filter(|p| Path::new(p).is_absolute())
            {
                let produced = self.project.join(".deepscientist-test-counter");
                if produced.exists() {
                    fs::copy(&produced, counter)
                        .and_then(|_| fs::remove_file(produced))
                        .map_err(|e| e.to_string())?;
                }
            }
            return Ok(report);
        }
        Ok(crate::host_compile::unavailable(
            crate::host_compile::UNAVAILABLE,
        ))
    }
    async fn launch(
        &self,
        cmd: Command,
        namespace: Option<tokio::net::UnixStream>,
        start: Instant,
    ) -> Result<Value> {
        let lock = self
            .env
            .get("DEEPSCIENTIST_MATH_LEAN_LOCK")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let lock = if let Some(lock) = lock {
            if !Path::new(lock).is_absolute() {
                return Err("math_lean_lock_requires_absolute_linux_path".into());
            }
            let log = |event: &str| {
                eprintln!(
                    "{}",
                    json!({"event":event,"at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64})
                )
            };
            log("lean_lock_waiting");
            let fd = OpenOptions::new()
                .read(true)
                .create(true)
                .append(true)
                .mode(0o666)
                .open(lock)
                .map_err(|e| e.to_string())?;
            loop {
                if unsafe { libc::flock(fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                    break;
                }
                let e = io::Error::last_os_error();
                if e.kind() != io::ErrorKind::WouldBlock {
                    return Err(e.to_string());
                }
                tokio::select! {_=self.stopped()=>return Ok(self.stopped_report(start)),_=tokio::time::sleep(Duration::from_millis(20))=>()}
            }
            log("lean_lock_acquired");
            Some(fd)
        } else {
            None
        };
        let mut report = theoremos_supervision::capture::capture(
            cmd,
            CAPTURE_LIMIT,
            self.remaining(),
            self.cancel.wait(),
            namespace,
        )
        .await
        .map_err(|e| e.to_string())?;
        drop(lock);
        report["durationMs"] = json!(start.elapsed().as_millis() as u64);
        Ok(report)
    }
    async fn worker_command(
        &self,
        binding: &Binding,
        file: &str,
        source_root: &str,
        output: &str,
        env: &Value,
    ) -> Result<Option<Command>> {
        let ms = self
            .remaining()
            .map_or(10000, |d| d.as_millis().min(10000) as u32);
        let probe = tokio::select! {
            _=self.stopped()=>return Ok(None),
            r=crate::readiness_async(self.project.to_str().ok_or("math_path_invalid")?,env,Some(ms))=>r.map_err(|e|e.to_string())?,
        };
        let lean = probe["leanPath"]
            .as_str()
            .filter(|_| probe["status"] == "ready")
            .ok_or("math_diagnostics_lean_unavailable")?;
        let mut paths = vec![self.project.join(self.library)];
        for package in fs::read_dir(&binding.root).map_err(|e| e.to_string())? {
            paths.push(
                package
                    .map_err(|e| e.to_string())?
                    .path()
                    .join(self.library),
            );
        }
        let paths =
            std::env::join_paths(paths.iter().filter(|p| p.exists())).map_err(|e| e.to_string())?;
        let parent = self.project.join(output);
        fs::create_dir_all(parent.parent().ok_or("math_path_invalid")?)
            .map_err(|e| e.to_string())?;
        let mut cmd = Command::new(lean);
        cmd.current_dir(self.project)
            .args(["--json", "-j1", "-R", source_root, "-o", output, file])
            .env_clear()
            .envs(
                self.env
                    .iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k, s))),
            )
            .env("LEAN_PATH", paths)
            .env("LEAN_NUM_THREADS", "1");
        Ok(Some(cmd))
    }
}

pub(crate) struct Environment {
    pub(crate) env: Env,
    pub(crate) binding: Option<Binding>,
    pub(crate) digest: String,
    pub(crate) tool: Option<String>,
}
pub(crate) async fn resolve(project: &Path, host: &Env) -> Result<Environment> {
    let home = std::env::home_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let default = Path::new(&home).join(".config/deepscientist-math/math.env");
    let file = host
        .get("DEEPSCIENTIST_MATH_ENV_FILE")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default.to_str().unwrap_or(""))
        .to_owned();
    let env = environment::resolve(host.clone(), &file, std::slice::from_ref(&home))?;
    let binding = Binding::resolve(&env, project)?;
    if env
        .get("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SANDBOX")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
        && !binding.as_ref().is_some_and(|b| b.mapped)
    {
        return Err("math_diagnostics_worker_environment_missing".into());
    }
    let runtime = Value::Object(env.clone());
    let tool = tools::identity(
        project,
        &runtime,
        &Value::Object(host.clone()),
        Path::new(&home),
    )
    .await;
    let environment = format!(
        "{:x}",
        Sha256::digest(
            json!([
                "lean-json-diagnostics.v1",
                binding.as_ref().map(|b| &b.descriptor["identity"]),
                runtime["PATH"],
                runtime["ELAN_HOME"],
                runtime["LEAN_PATH"],
                runtime["LEAN_SYSROOT"],
                tool
            ])
            .to_string()
        )
    );
    Ok(Environment {
        env,
        binding,
        digest: environment,
        tool,
    })
}

/// Identity exported by the same verifier that runs each advisory compilation.
pub async fn diagnostic_identity(project: &Path, source: &Env) -> Result<(String, Option<String>)> {
    let state = resolve(project, source).await?;
    Ok((state.digest, state.tool))
}
pub async fn files(
    project: &Path,
    files: &[String],
    host: Env,
    timeout: Option<Duration>,
    cancel: Cancellation,
    progress: impl Fn(&str),
) -> Result<Value> {
    files_with_output_limit(project, files, host, timeout, cancel, progress, 8000).await
}

pub async fn files_with_output_limit(
    project: &Path,
    files: &[String],
    host: Env,
    timeout: Option<Duration>,
    cancel: Cancellation,
    progress: impl Fn(&str),
    output_limit: usize,
) -> Result<Value> {
    let Environment {
        env,
        binding,
        digest: environment,
        tool,
    } = resolve(project, &host).await?;
    let library = library_dir(project);
    let mut session = Session::new(Options {
        root: PathBuf::from(project),
        files: files.to_vec(),
        skip: Vec::new(),
        library: library.into(),
        environment,
        tool,
        limit: output_limit,
    })?;
    let worker = Worker {
        project,
        env,
        binding,
        cancel,
        timeout,
        started: Instant::now(),
        library,
    };
    let check = async {
        loop {
            if worker.cancel.stopped() {
                return Err("This operation was aborted".into());
            }
            let mut step = session.next(worker.remaining().is_some_and(|d| d.is_zero()))?;
            if step["kind"] == "compile" {
                let file = step["file"].as_str().unwrap();
                progress(file);
                let result = worker
                    .compile(
                        file,
                        step["sourceRoot"].as_str().unwrap(),
                        step["output"].as_str().unwrap(),
                    )
                    .await?;
                step = session.record(result)?;
            }
            if step["kind"] == "done" {
                return Ok(step["result"].take());
            }
        }
    }
    .await;
    if check.is_err() {
        let _ = session.checkpoint(
            &json!({"exitCode":null,"timedOut":false,"aborted":worker.cancel.stopped()}),
        );
    }
    check
}

pub fn library_dir(project: &Path) -> &'static str {
    if fs::read_to_string(project.join("lean-toolchain"))
        .is_ok_and(|s| s.trim() == "leanprover/lean4:v4.8.0")
    {
        ".lake/build/lib"
    } else {
        ".lake/build/lib/lean"
    }
}

/// Compile a host-generated query after its exact local imports have been built.
/// Return this compiler's output only, since dependency output is not query evidence.
pub async fn generated_query(
    project: &Path,
    file: &str,
    host: Env,
    timeout: Option<Duration>,
    cancel: Cancellation,
) -> Result<Value> {
    let Environment { env, binding, .. } = resolve(project, &host).await?;
    let library = library_dir(project);
    let plan = crate::sources::graph(
        project.to_str().ok_or("math_path_invalid")?,
        &[file.to_owned()],
    )?;
    let query = plan
        .last()
        .filter(|module| module.file == file)
        .ok_or("math_local_module_graph_incomplete")?;
    let relative = Path::new(file)
        .strip_prefix(if query.source_root == "." {
            ""
        } else {
            &query.source_root
        })
        .map_err(|e| e.to_string())?;
    let output = Path::new(library).join(relative).with_extension("olean");
    Worker {
        project,
        env,
        binding,
        cancel,
        timeout,
        started: Instant::now(),
        library,
    }
    .compile(
        file,
        &query.source_root,
        output.to_str().ok_or("math_path_invalid")?,
    )
    .await
}
