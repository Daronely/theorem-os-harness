//! Schedule prepared launches. Each solver gets a separate session and log.
use chrono::{SecondsFormat, Utc};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        process::{CommandExt, ExitStatusExt},
    },
    path::{Component, Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

const HELP: &str = "Usage: theorem-os batch --launch FILE [--launch FILE ...] --output FILE [--concurrency 2] [--idle-timeout-seconds N]
Launch JSON: {\"args\":[\"executable\",\"--workspace\",\"...\",\"--output\",\"...\"],\"cwd\":\"...\",\"envFile\":\"...\",\"codexHome\":\"...\"}
cwd defaults to the launch file directory; envFile and codexHome are optional. Workspaces must already be prepared.
--idle-timeout-seconds N terminates an attempt whose log stops growing for N seconds (0 disables, the default). A stalled attempt is recorded and does not fail the batch.";
const FORCE_AFTER: Duration = Duration::from_secs(30);
const REPEATED: i32 = 0x100;
static INTERRUPT: AtomicI32 = AtomicI32::new(0);

extern "C" fn interrupted(signal: i32) {
    if INTERRUPT
        .compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        INTERRUPT.fetch_or(REPEATED, Ordering::SeqCst);
    }
}

fn error(e: io::Error) -> String {
    e.to_string()
}
fn resolve(base: &Path, input: &str) -> PathBuf {
    // path.resolve normalizes ".." before resolving a symlink.
    let joined = base.join(input);
    let mut result = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => (),
            other => result.push(other.as_os_str()),
        }
    }
    result
}
fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

struct Launch {
    file: PathBuf,
    workspace: PathBuf,
    output: PathBuf,
    cwd: PathBuf,
    args: Vec<String>,
    env_file: Option<PathBuf>,
    profile: Option<PathBuf>,
}

fn read_launch(path: &Path) -> Result<Value, String> {
    const MAX: u64 = 65536;
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(error)?;
    let stat = fd.metadata().map_err(error)?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if stat.len() > MAX {
        return Err("math_runtime_file_too_large".into());
    }
    let mut data = Vec::new();
    (&fd).take(MAX + 1).read_to_end(&mut data).map_err(error)?;
    if data.len() as u64 > MAX {
        return Err("math_runtime_file_too_large".into());
    }
    let identity = |s: &fs::Metadata| {
        (
            s.ino(),
            s.dev(),
            s.mode(),
            s.len(),
            s.nlink(),
            s.mtime(),
            s.mtime_nsec(),
            s.ctime(),
            s.ctime_nsec(),
        )
    };
    if identity(&stat) != identity(&fd.metadata().map_err(error)?)
        || identity(&stat) != identity(&fs::symlink_metadata(path).map_err(error)?)
    {
        return Err("math_runtime_integrity".into());
    }
    serde_json::from_slice(data.strip_prefix(&[239, 187, 191]).unwrap_or(&data))
        .map_err(|e| e.to_string())
}

fn load(file: &str) -> Result<Launch, String> {
    let file = fs::canonicalize(file).map_err(error)?;
    let config = read_launch(&file)?;
    let invalid = |field: &str| format!("Invalid {field}: {}", file.display());
    let args: Vec<String> =
        serde_json::from_value(config["args"].clone()).map_err(|_| invalid("launch args"))?;
    if args.first().is_none_or(|s| s.trim().is_empty()) || args.iter().any(|s| s.contains('\0')) {
        return Err(invalid("launch args"));
    }
    let base = file.parent().unwrap();
    let setting = |name: &str| -> Result<Option<PathBuf>, String> {
        config
            .get(name)
            .map(|v| {
                v.as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| resolve(base, s))
                    .ok_or_else(|| invalid(name))
            })
            .transpose()
    };
    let cwd = setting("cwd")?
        .unwrap_or_else(|| base.to_path_buf())
        .canonicalize()
        .map_err(error)?;
    let argument = |name: &str| -> Result<PathBuf, String> {
        let mut values = args.iter().enumerate().filter_map(|(i, arg)| {
            if arg == name {
                Some(args.get(i + 1).map(String::as_str).unwrap_or(""))
            } else {
                arg.strip_prefix(name)
                    .and_then(|suffix| suffix.strip_prefix('='))
            }
        });
        let found = values
            .next()
            .filter(|s| !s.trim().is_empty() && !s.starts_with("--"));
        found
            .filter(|_| values.next().is_none())
            .map(|s| resolve(&cwd, s))
            .ok_or_else(|| format!("Launch needs exactly one {name}: {}", file.display()))
    };
    let workspace = argument("--workspace")?.canonicalize().map_err(error)?;
    if !workspace.is_dir() {
        return Err(invalid("workspace"));
    }
    let output = argument("--output")?;
    let output = if output.exists() {
        output.canonicalize().map_err(error)?
    } else {
        output
            .parent()
            .ok_or_else(|| invalid("output"))?
            .canonicalize()
            .map_err(error)?
            .join(output.file_name().ok_or_else(|| invalid("output"))?)
    };
    let env_file = setting("envFile")?;
    if let Some(ref path) = env_file {
        File::open(path).map_err(error)?;
    }
    let profile = setting("codexHome")?
        .map(fs::canonicalize)
        .transpose()
        .map_err(error)?;
    if profile.as_ref().is_some_and(|p| !p.is_dir()) {
        return Err(invalid("codexHome"));
    }
    Ok(Launch {
        file,
        workspace,
        output,
        cwd,
        args,
        env_file,
        profile,
    })
}

struct Batch {
    launches: Vec<Launch>,
    output: PathBuf,
    logs: PathBuf,
    concurrency: usize,
    idle: Duration,
}
impl Batch {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut iter = args.iter();
        let mut launches = Vec::new();
        let mut seen = HashSet::new();
        let (mut output, mut concurrency, mut seconds) = (None, 2, 0);
        let integer = |s: &str| -> Option<u64> {
            let n = s.trim().parse::<f64>().ok()?;
            (n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n)).then_some(n as u64)
        };
        while let Some(arg) = iter.next() {
            let (key, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            if !matches!(
                key,
                "--launch" | "--concurrency" | "--idle-timeout-seconds" | "--output"
            ) {
                return Err(format!("Unknown argument: {key}"));
            }
            if key != "--launch" && !seen.insert(key) {
                return Err(format!("Duplicate argument: {key}"));
            }
            let value = inline
                .or_else(|| {
                    iter.next()
                        .map(String::as_str)
                        .filter(|s| !s.starts_with("--"))
                })
                .ok_or_else(|| format!("Missing value for {key}"))?;
            match key {
                "--launch" => launches.push(value),
                "--output" => output = Some(value),
                "--concurrency" => {
                    concurrency = integer(value)
                        .filter(|n| *n > 0)
                        .ok_or("--concurrency must be a positive integer")?
                        as usize
                }
                _ => {
                    seconds = integer(value)
                        .ok_or("--idle-timeout-seconds must be a non-negative integer")?
                }
            }
        }
        if launches.is_empty() {
            return Err("At least one --launch is required".into());
        }
        let output = resolve(
            &std::env::current_dir().map_err(error)?,
            output
                .filter(|s| !s.trim().is_empty())
                .ok_or("--output is required")?,
        );
        let launches = launches
            .into_iter()
            .map(load)
            .collect::<Result<Vec<_>, _>>()?;
        for (i, job) in launches.iter().enumerate() {
            for other in &launches[..i] {
                if job.workspace.starts_with(&other.workspace)
                    || other.workspace.starts_with(&job.workspace)
                    || other.output == job.output
                    || job.output.starts_with(&other.workspace)
                    || other.output.starts_with(&job.workspace)
                {
                    return Err(format!(
                        "Batch jobs must use separate workspaces and outputs: {}, {}",
                        job.file.display(),
                        other.file.display()
                    ));
                }
            }
            if output.starts_with(&job.workspace) || output == job.output {
                return Err(
                    "Batch --output must be separate from problem workspaces and outputs".into(),
                );
            }
        }
        let mut logs = output.as_os_str().to_owned();
        logs.push(".logs");
        Ok(Self {
            launches,
            output,
            logs: logs.into(),
            concurrency,
            idle: Duration::from_secs(seconds),
        })
    }
    fn save(&self, state: &Value) -> Result<(), String> {
        let parent = self.output.parent().unwrap();
        let temporary = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
        // Retain failed evidence; rename is visible only once the new state is durable.
        let (mut file, tmp) = temporary.keep().map_err(|e| error(e.error))?;
        let mut sorted = state.clone();
        sorted.sort_all_objects();
        file.write_all(sorted.to_string().as_bytes())
            .and_then(|_| file.sync_all())
            .map_err(error)?;
        fs::rename(tmp, &self.output).map_err(error)?;
        File::open(parent).and_then(|f| f.sync_all()).map_err(error)
    }
}

struct Active {
    child: Child,
    index: usize,
    log: PathBuf,
    size: u64,
    changed: Instant,
    next_sample: Instant,
    force: Option<Instant>,
    reaped: bool,
}
impl Active {
    fn start(index: usize, launch: &Launch, log: PathBuf, interval: Duration) -> io::Result<Self> {
        let fd = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&log)?;
        let mut cmd = Command::new(&launch.args[0]);
        cmd.args(&launch.args[1..])
            .current_dir(&launch.cwd)
            .stdin(Stdio::null())
            .stdout(fd.try_clone()?)
            .stderr(fd);
        if let Some(ref env) = launch.env_file {
            cmd.env("DEEPSCIENTIST_MATH_ENV_FILE", env);
        }
        if let Some(ref profile) = launch.profile {
            cmd.env("CODEX_HOME", profile);
        }
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        Ok(Self {
            child: cmd.spawn()?,
            index,
            log,
            size: 0,
            changed: Instant::now(),
            next_sample: Instant::now() + interval,
            force: None,
            reaped: false,
        })
    }
    fn signal(&self, sig: i32, group: bool) {
        // The child is a new session leader. Its PID cannot be recycled before we wait for it.
        let pid = self.child.id() as i32;
        if !self.reaped {
            unsafe {
                libc::kill(if group { -pid } else { pid }, sig);
            }
        }
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        if !self.reaped {
            self.signal(libc::SIGKILL, true);
            let _ = self.child.wait();
        }
    }
}

fn signal_name(signal: i32) -> String {
    // Linux exposes the conventional signal abbreviation, the name used in saved Node runs.
    unsafe extern "C" {
        fn sigabbrev_np(sig: libc::c_int) -> *const libc::c_char;
    }
    let name = unsafe { sigabbrev_np(signal) };
    if name.is_null() {
        return format!("SIG{signal}");
    }
    format!(
        "SIG{}",
        unsafe { std::ffi::CStr::from_ptr(name) }.to_string_lossy()
    )
}

fn finish(job: &mut Value, status: Option<ExitStatus>, cancelled: bool) {
    job["exitCode"] = json!(status.and_then(|s| s.code()));
    job["signal"] = json!(status.and_then(|s| s.signal()).map(signal_name));
    job["finishedAt"] = json!(now());
    job["status"] = json!(if cancelled {
        "cancelled"
    } else if job["stalled"] == true {
        "stalled"
    } else if status.is_some_and(|s| s.success()) && job.get("error").is_none() {
        "completed"
    } else {
        "failed"
    });
}

fn execute(batch: &Batch) -> Result<u8, String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(batch.output.parent().unwrap())
        .map_err(error)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&batch.logs)
        .map_err(error)?;
    let jobs:Vec<_>=batch.launches.iter().enumerate().map(|(i,launch)|{
        let mut job=json!({"launch":launch.file,"workspace":launch.workspace,"output":launch.output,"log":batch.logs.join(format!("{}.log",i+1)),"status":"pending"});
        if let Some(profile)=&launch.profile{job["codexHome"]=json!(profile)}
        job
    }).collect();
    let mut state = json!({"concurrency":batch.concurrency,"startedAt":now(),"jobs":jobs});
    let mut next = 0;
    let mut active: Vec<Active> = Vec::new();
    let mut cancelled = false;
    let interval = (batch.idle / 4).clamp(Duration::from_millis(250), Duration::from_secs(30));
    batch.save(&state)?;
    while next < batch.launches.len() || !active.is_empty() {
        let signal = INTERRUPT.load(Ordering::SeqCst);
        if signal != 0 {
            if !cancelled {
                let sig = signal & !REPEATED;
                state["interruptedBy"] = json!(signal_name(sig));
                for job in &mut active {
                    job.signal(sig, false);
                    job.force = Some(Instant::now() + FORCE_AFTER);
                }
                cancelled = true;
                batch.save(&state)?;
            }
            if signal & REPEATED != 0 {
                for job in &active {
                    job.signal(libc::SIGKILL, true);
                }
            }
        }
        while INTERRUPT.load(Ordering::SeqCst) == 0
            && next < batch.launches.len()
            && active.len() < batch.concurrency
        {
            let i = next;
            next += 1;
            let launch = &batch.launches[i];
            let job = &mut state["jobs"][i];
            job["startedAt"] = json!(now());
            job["status"] = json!("running");
            let log = batch.logs.join(format!("{}.log", i + 1));
            let started = Active::start(i, launch, log.clone(), interval);
            println!(
                "{}",
                json!({"event":"batch_started","launch":launch.file,"log":log})
            );
            match started {
                Ok(child) => {
                    job["pid"] = json!(child.child.id());
                    active.push(child);
                }
                Err(e) => {
                    job["error"] = json!(if e.kind() == io::ErrorKind::NotFound {
                        format!("spawn {} ENOENT", launch.args[0])
                    } else {
                        e.to_string()
                    });
                    finish(job, None, cancelled);
                    let mut event = job.clone();
                    event["event"] = json!("batch_finished");
                    println!("{event}");
                }
            }
            batch.save(&state)?;
        }
        let mut i = 0;
        while i < active.len() {
            let child = &mut active[i];
            let job = &mut state["jobs"][child.index];
            if let Some(status) = child.child.try_wait().map_err(error)? {
                child.reaped = true;
                finish(job, Some(status), cancelled);
                let mut event = job.clone();
                event["event"] = json!("batch_finished");
                batch.save(&state)?;
                println!("{event}");
                active.swap_remove(i);
                continue;
            }
            let now = Instant::now();
            if child.force.is_some_and(|deadline| now >= deadline) {
                child.signal(libc::SIGKILL, true);
            } else if !batch.idle.is_zero()
                && !cancelled
                && child.force.is_none()
                && now >= child.next_sample
            {
                child.next_sample = now + interval;
                if let Ok(stat) = fs::metadata(&child.log) {
                    if stat.len() != child.size {
                        child.size = stat.len();
                        child.changed = now;
                    } else if now - child.changed >= batch.idle {
                        job["stalled"] = json!(true);
                        job["error"] = json!("idle-timeout");
                        child.signal(libc::SIGTERM, true);
                        child.force = Some(now + FORCE_AFTER);
                        batch.save(&state)?;
                    }
                }
            }
            i += 1;
        }
        if cancelled && active.is_empty() {
            break;
        }
        if !active.is_empty()
            && (next == batch.launches.len() || active.len() == batch.concurrency || cancelled)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    for job in &mut state["jobs"].as_array_mut().unwrap()[next..] {
        job["status"] = json!("skipped");
    }
    state["finishedAt"] = json!(now());
    batch.save(&state)?;
    Ok(if cancelled {
        if state["interruptedBy"] == "SIGINT" {
            130
        } else {
            143
        }
    } else if state["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|j| j["status"] == "failed")
    {
        1
    } else {
        0
    })
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|s| s == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let batch = Batch::parse(args)?;
    unsafe {
        libc::signal(libc::SIGINT, interrupted as *const () as usize);
        libc::signal(libc::SIGTERM, interrupted as *const () as usize);
    }
    execute(&batch)
}
