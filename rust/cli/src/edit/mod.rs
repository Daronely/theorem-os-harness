//! A human approval names one exact archived route. The running host consumes
//! the JSONL entry and independently rechecks that version before releasing it.
pub(crate) mod schema;

use serde_json::{Value, json};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Path, PathBuf},
};

const RETIRED: &str = "math_legacy_collaboration_retired: resume with the historical TheoremOS revision that created this run.";
const LIMIT: u64 = 1024 * 1024;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn resolve(file: &str) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for c in std::env::current_dir()?.join(file).components() {
        if c == Component::ParentDir {
            path.pop();
        } else {
            path.push(c);
        }
    }
    Ok(path)
}

fn identity(stat: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        stat.dev(),
        stat.ino(),
        stat.len(),
        stat.mode(),
        stat.mtime(),
        stat.mtime_nsec(),
        stat.ctime(),
        stat.ctime_nsec(),
    )
}
pub(crate) fn read(file: &Path, limit: u64) -> Result<Vec<u8>> {
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(file)?;
    let stat = fd.metadata()?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if stat.len() > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let mut bytes = Vec::new();
    (&fd)
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("math_runtime_file_too_large".into());
    }
    let named = file.symlink_metadata()?;
    if identity(&stat) != identity(&fd.metadata()?)
        || identity(&stat) != identity(&named)
        || named.nlink() != 1
    {
        return Err("math_runtime_integrity".into());
    }
    Ok(bytes)
}
fn json(bytes: &[u8]) -> serde_json::Result<Value> {
    serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))
}
pub(crate) struct Run {
    pub(crate) state: PathBuf,
    pub(crate) result: Option<PathBuf>,
}
impl Run {
    pub(crate) fn open(input: &str) -> Result<Self> {
        let path = resolve(input)?;
        Ok(if path.file_name().is_some_and(|s| s == "state.json") {
            Self {
                state: path,
                result: None,
            }
        } else {
            let mut directory = path.clone().into_os_string();
            directory.push(".runtime");
            Self {
                state: Path::new(&directory).join("state.json"),
                result: Some(path),
            }
        })
    }
    pub(crate) fn read_state(&self) -> Result<Value> {
        self.read_observation().map(|(state, _)| state)
    }
    pub(crate) fn read_observation(&self) -> Result<(Value, Value)> {
        let state = json(&read(&self.state, u64::MAX)?)?;
        let state = theoremos_solver::archive::parse(&state)?;
        if let Some(path) = &self.result
            && path.try_exists()?
        {
            let receipt = json(&read(path, u64::MAX)?)?;
            if receipt["schema"] != "deepscientist.math.run.v2"
                || receipt["runId"] != state["runId"]
                || receipt["stateFile"]
                    .as_str()
                    .map(resolve)
                    .transpose()?
                    .as_ref()
                    != Some(&self.state)
            {
                return Err("math_inspect_result_identity_mismatch".into());
            }
            return Ok((state, receipt));
        }
        Ok((state, Value::Null))
    }
    fn current(&self) -> Result<Value> {
        let state = self.read_state()?;
        let native = state["agentTeam"]["transport"] == "native-agent-control";
        if state.get("portfolioExploration").is_some()
            || state["workerCount"].as_f64().unwrap_or(1.) > 1.
            || state["workers"].as_array().is_some_and(|w| !w.is_empty())
            || state["researchDelegation"]["mode"] == "read-only"
            || (!native
                && (state["researchDelegation"]["mode"] == "team"
                    || state.get("agentTeam").is_some()
                    || state.get("cooperation").is_some()
                    || state["planApproval"] == true))
        {
            return Err(RETIRED.into());
        }
        Ok(state)
    }
}

pub(crate) struct Lease {
    file: File,
    path: PathBuf,
}
impl Lease {
    pub(crate) fn acquire(directory: &Path, name: &str) -> Result<Self> {
        if fs::canonicalize(directory)? != directory {
            return Err("math_runtime_integrity".into());
        }
        let path = directory.join(name);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)?;
        let stat = file.metadata()?;
        if !stat.is_file() || stat.nlink() != 1 || stat.mode() & 0o777 != 0o600 {
            return Err("math_runtime_integrity".into());
        }
        // flock(2) locks the same open file description as the TypeScript host.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let e = io::Error::last_os_error();
            return Err(if e.kind() == io::ErrorKind::WouldBlock {
                "math_runtime_lease_busy"
            } else {
                "math_runtime_os_lease_unavailable"
            }
            .into());
        }
        let lease = Self { file, path };
        lease.held()?;
        Ok(lease)
    }
    pub(crate) fn descriptor(&self) -> i32 {
        self.file.as_raw_fd()
    }
    pub(crate) fn duplicate(&self) -> Result<Self> {
        self.held()?;
        Ok(Self {
            file: self.file.try_clone()?,
            path: self.path.clone(),
        })
    }
    pub(crate) fn held(&self) -> Result<()> {
        let same = |s: &Metadata| (s.dev(), s.ino(), s.nlink());
        match (self.path.symlink_metadata(), self.file.metadata()) {
            (Ok(named), Ok(retained))
                if named.is_file() && named.nlink() == 1 && same(&named) == same(&retained) =>
            {
                Ok(())
            }
            _ => Err("math_runtime_lease_lost".into()),
        }
    }
}

fn valid_entry(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.len() == 2)
        && v["id"].as_str().is_some_and(|v| {
            (1..=64).contains(&v.len())
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
        && v["planVersion"]
            .as_str()
            .is_some_and(|v| (1..=128).contains(&v.encode_utf16().count()))
}

pub(crate) fn queue(run: Run, entry: &Value) -> Result<Value> {
    if !valid_entry(entry) {
        return Err("math_plan_approval_invalid".into());
    }
    run.current()?;
    let id = entry["id"].as_str().unwrap();
    let version = entry["planVersion"].as_str().unwrap();
    let directory = run.state.parent().unwrap();
    let lease = Lease::acquire(directory, "plan-approvals.lock")?;
    let state = run.current()?;
    let log = directory.join("plan-approvals.jsonl");
    let mut count = 0;
    if log.try_exists()? {
        let data = read(&log, LIMIT)?;
        if !data.is_empty() && data.last() != Some(&b'\n') {
            return Err("math_plan_approval_incomplete_log".into());
        }
        for line in data.split(|c| *c == b'\n') {
            if let Ok(previous) = json(line)
                && valid_entry(&previous)
            {
                count += 1;
                if previous["id"] == id {
                    if previous["planVersion"] != version {
                        return Err("math_plan_approval_id_conflict".into());
                    }
                    lease.held()?;
                    return Ok(json!({"id":id,"status":"already_queued","planVersion":version}));
                }
            }
        }
    }
    let plan = &state["cooperation"];
    if state["planApproval"] != true {
        return Err("math_plan_approval_not_required".into());
    }
    if state["phase"] == "finished" {
        return Err("math_plan_approval_run_inactive".into());
    }
    if plan["planApproval"].get("approvedAt").is_some() {
        return Err("math_plan_approval_already_approved".into());
    }
    if plan["tasks"]
        .as_array()
        .is_none_or(|tasks| tasks.is_empty())
    {
        return Err("math_plan_approval_plan_unavailable".into());
    }
    if plan["planVersion"] != version {
        return Err("math_plan_approval_version_conflict".into());
    }
    if count >= 64 {
        return Err("math_plan_approval_limit".into());
    }
    lease.held()?;
    let mut fd = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&log)?;
    let stat = fd.metadata()?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err("math_plan_approval_log_invalid".into());
    }
    let mut bytes = serde_json::to_vec(entry)?;
    bytes.push(b'\n');
    fd.write_all(&bytes)?;
    fd.sync_all()?;
    lease.held()?;
    Ok(json!({"id":id,"status":"queued","planVersion":version}))
}

pub fn run(args: &[String]) -> std::result::Result<(), String> {
    let mut arguments = args.iter().map(String::as_str);
    let (mut input, mut version, mut old, mut help) = ("", "", false, false);
    while let Some(arg) = arguments.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match key {
            "--run" | "--approve-plan" | "--plan" => {
                let value = inline
                    .or_else(|| {
                        arguments
                            .next()
                            .filter(|v| !v.starts_with('-') || *v == "-")
                    })
                    .ok_or_else(|| format!("Expected a value for {key}"))?;
                match key {
                    "--run" => input = value,
                    "--approve-plan" => version = value,
                    _ => old = true,
                }
            }
            "--dry-run" if inline.is_none() => old = true,
            "--help" if inline.is_none() => help = true,
            _ => return Err(format!("Unexpected argument: {arg}")),
        }
    }
    if help {
        println!(
            "Usage: theorem-os edit --run RESULT_OR_STATE --approve-plan VERSION\nInspect the exact route version before approving it. Use the historical release for legacy plan edits."
        );
        return Ok(());
    }
    if old {
        return Err(RETIRED.into());
    }
    if input.is_empty() || version.is_empty() {
        return Err("--run and --approve-plan are required".into());
    }
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e| e.to_string())?;
    let entry = json!({"id":id.trim(),"planVersion":version});
    let receipt = Run::open(input)
        .and_then(|run| queue(run, &entry))
        .map_err(|e| e.to_string())?;
    println!("{receipt}");
    Ok(())
}
