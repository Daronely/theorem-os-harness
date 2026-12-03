//! Own the run lock and drive the research loop. The frozen bundle performs
//! each effect with its original permission, verification and recovery policy.
use crate::{build, edit::Lease};
use serde_json::{Value, json};
use std::{
    fs::{self, DirBuilder},
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{DirBuilderExt, MetadataExt},
            net::UnixStream,
        },
    },
    path::{Path, PathBuf},
    process::Stdio,
};
use theoremos_solver::research;
use tokio::{
    process::Command,
    signal::unix::{SignalKind, signal},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PROTOCOL: &str = "math_native_research_protocol";

fn serve(socket: UnixStream) -> Result<bool> {
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut writer = socket;
    let mut connected = false;
    let mut expected = None;
    loop {
        // Messages contain only a step name and its observed flags.
        let mut line = String::new();
        let read = (&mut reader).take(2048).read_line(&mut line)?;
        if read == 0 {
            return if connected {
                Ok(expected.is_none())
            } else {
                Err(PROTOCOL.into())
            };
        }
        if !line.ends_with('\n') {
            return Err(PROTOCOL.into());
        }
        let event: Value = serde_json::from_str(&line)?;
        if !connected {
            if event != json!({"event":"connected","version":1}) {
                return Err(PROTOCOL.into());
            }
            connected = true;
            continue;
        }
        if expected.is_none() && event["event"] == "settled" {
            let verdict = research::conclusion(serde_json::from_value(event["report"].clone())?);
            writeln!(writer, "{verdict}")?;
            continue;
        }
        let step = match expected {
            None if event == json!({"event":"ready"}) => "poll",
            Some(after) if event["after"].as_str() == Some(after) => {
                research::next(serde_json::from_value(event)?)
            }
            _ => return Err(PROTOCOL.into()),
        };
        writeln!(writer, "{}", json!(step))?;
        expected = (step != "done").then_some(step);
    }
}

async fn supervise(args: &[String]) -> Result<u8> {
    let values = theoremos_solver::options(args, "cli")?;
    let required = |k: &str| {
        values[k]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("--{k} is required"))
    };
    let workspace = fs::canonicalize(required("workspace")?)?;
    let output = build::resolve(Path::new(required("output")?))?;
    build::canonical(&output)?;
    if output.starts_with(&workspace) {
        return Err("math_output_must_be_outside_solver_workspace".into());
    }
    let directory = PathBuf::from(format!("{}.runtime", output.display()));
    build::canonical(&directory)?;
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)?;
    let stat = directory.metadata()?;
    if stat.mode() & 0o077 != 0 || stat.uid() != unsafe { libc::getuid() } {
        return Err("math_state_directory_not_private".into());
    }
    let lock = Lease::acquire(&directory, "run.lock")?;
    let saved = if values["resume"] == true {
        let bytes = crate::edit::read(&directory.join("state.json"), u64::MAX)?;
        let state: Value = serde_json::from_slice(&bytes)?;
        crate::edit::schema::validate(&state)?;
        state
    } else {
        Value::Null
    };
    if !crate::run::supports_owner(args, &values, &saved) {
        return Err("native run requires an independent researcher or a current Codex team".into());
    }
    let root = build::root(None)?;
    let manifest = fs::canonicalize(required("build-manifest")?)?;
    let verified: Value = serde_json::from_slice(&build::verify_manifest(&manifest, &root)?)?;
    let bundle = root.join("out/main/math-solver.js");
    let sha256 = verified["bundles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["path"] == json!(bundle))
        .and_then(|entry| entry["sha256"].as_str())
        .ok_or("math_build_manifest_identity")?;
    // No fallback to an unfrozen solver or source entry if old bundles lack
    // the private effect protocol. The host rechecks the manifest under lock.
    let (socket, child_socket) = UnixStream::pair()?;
    let socket_fd = child_socket.as_raw_fd();
    let lock_fd = lock.descriptor();
    let mut cmd = Command::new("bun");
    // Re-read and hash the exact bytes compiled in Bun. A concurrent build may
    // atomically exchange out/main between the Rust verification and launch.
    const LOAD: &str = r#"
      const fs = require('node:fs'), path = require('node:path'), Module = require('node:module').Module;
      const [digest, name] = process.argv.splice(1, 2);
      const bytes = fs.readFileSync(name);
      if (require('node:crypto').createHash('sha256').update(bytes).digest('hex') !== digest)
        throw new Error('math_build_artifact_changed');
      process.argv.splice(1, 0, name);
      const entry = new Module(name);
      entry.filename = name;
      entry.paths = Module._nodeModulePaths(path.dirname(name));
      entry._compile(bytes.toString('utf8').replace(/^#!/, '//'), name);
    "#;
    cmd.arg("-e")
        .arg(LOAD)
        .arg(sha256)
        .arg(bundle)
        .arg(format!("--theoremos-research-owner={socket_fd},{lock_fd}"))
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let parent = std::process::id() as i32;
    unsafe {
        cmd.pre_exec(move || {
            for fd in [socket_fd, lock_fd] {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            // The host owns active writers until its cancellation cleanup ends.
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Cannot launch the frozen solver bundle with bun: {e}"))?;
    drop(child_socket);
    let channel = std::thread::spawn(move || serve(socket).map_err(|e| e.to_string()));
    let pid = child.id().ok_or(PROTOCOL)? as i32;
    let status = loop {
        tokio::select! {
            status = child.wait() => break status?,
            _ = term.recv() => { unsafe { libc::kill(pid,libc::SIGTERM); } }
            _ = int.recv() => { unsafe { libc::kill(pid,libc::SIGINT); } }
        }
    };
    let protocol = channel.join().map_err(|_| PROTOCOL)?;
    let code = status.code().unwrap_or(1) as u8;
    if matches!(code, 0 | 2 | 4) {
        let complete = protocol?;
        // Cancellation may end an effect. An acceptance or evaluated rejection
        // must follow a completed loop, or a previously accepted checkpoint.
        if code != 4 && !complete {
            return Err(PROTOCOL.into());
        }
    }
    lock.held()?;
    Ok(code)
}
pub fn run(args: &[String]) -> std::result::Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(supervise(args))
        .map_err(|e| e.to_string())
}
