//! Proof-container lifecycle. The workbench supplies a frozen request on stdin.
//! The supervisor validates live messages and recovered receipts before forwarding them.
mod language;
mod paper;
mod precheck;
#[path = "../../proof_action.rs"]
mod proof_action;
mod proof_launch;
#[path = "../../proof_message.rs"]
mod proof_message;
#[path = "../../proof_observation.rs"]
mod proof_observation;
mod proof_stream;
#[path = "../../worker_image.rs"]
mod worker_image;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::mpsc,
    time::{Instant, MissedTickBehavior},
};

const JOURNAL: &str = "/var/theoremos-proof";
const MAX_FRAME: usize = 16 * 1024 * 1024;
const MISSING: &str = "运行环境已退出，未返回验收结果。";
const TIMEOUT: &str = "运行环境超过允许的执行时间。";
const HEARTBEAT: Duration = Duration::from_secs(5);
type Result<T> = std::result::Result<T, &'static str>;

use proof_launch::{Deadline, Launch, Request};
fn docker() -> Command {
    let mut cmd = Command::new("docker");
    cmd.kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
fn send(v: &Value) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, v).map_err(|_| "作业服务已断开。")?;
    stdout
        .write_all(b"\n")
        .and_then(|()| stdout.flush())
        .map_err(|_| "作业服务已断开。")
}
async fn ok(mut cmd: Command, seconds: u64) -> bool {
    tokio::time::timeout(Duration::from_secs(seconds), cmd.status())
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some_and(|s| s.success())
}
async fn remove(name: &str) -> bool {
    let mut cmd = docker();
    cmd.args(["rm", "--force", "--volumes", name]);
    ok(cmd, 15).await
}
fn create(spec: &Launch, name: &str, environment: &str) -> Command {
    let memory = if environment == "mathlib" { "8g" } else { "4g" };
    let mut cmd = docker();
    cmd.args([
        "create",
        "--interactive",
        "--pull=never",
        "--name",
        name,
        "--add-host=host.docker.internal:host-gateway",
        "--log-driver=none",
        "--read-only",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "--security-opt=seccomp=unconfined",
        "--security-opt=apparmor=unconfined",
        "--security-opt=systempaths=unconfined",
        "--cpus=2",
    ])
    .args([
        format!("--memory={memory}"),
        format!("--memory-swap={memory}"),
    ])
    .args([
        "--pids-limit=256",
        "--tmpfs",
        "/work:rw,nosuid,nodev,size=536870912,uid=10001,gid=10001,mode=0700",
        "--tmpfs",
        "/tmp:rw,exec,nosuid,nodev,size=134217728,mode=1777",
        "--ulimit",
        "nofile=1024:1024",
        "--mount",
    ])
    .arg(format!("type=volume,destination={JOURNAL}"))
    .arg("--env")
    .arg(format!("THEOREMOS_WORKER_JOURNAL={JOURNAL}"));
    if spec.worker_control {
        cmd.args(["--env", "THEOREMOS_WORKER_CONTROL=1"]);
    }
    if spec.native_proof {
        cmd.args(["--label", "org.theoremos.proof-runtime=rust"]);
    }
    if environment == "mathlib" {
        cmd.args([
            "--device=/dev/fuse:/dev/fuse:rw",
            "--mount",
            "type=volume,destination=/var/tmp",
        ]);
    } else {
        cmd.args([
            "--tmpfs",
            "/var/tmp:rw,nosuid,nodev,size=536870912,uid=10001,gid=10001,mode=0700",
        ]);
    }
    cmd.args([&spec.image, environment]);
    if spec.native_proof {
        cmd.arg("run-native");
    }
    cmd
}

async fn worker_command(name: &str, command: &Value) -> Result<Value> {
    let status_error = "无法读取运行环境的命令入口。";
    let mut inspect = docker();
    inspect
        .args([
            "inspect",
            "--type",
            "container",
            "--format",
            r#"{{index .Config.Labels "org.theoremos.proof-runtime"}}"#,
            name,
        ])
        .stdout(Stdio::piped());
    let metadata = tokio::time::timeout(Duration::from_secs(3), inspect.output())
        .await
        .map_err(|_| status_error)?
        .map_err(|_| status_error)?;
    if !metadata.status.success() {
        return Err(status_error);
    }
    let mut cmd = docker();
    cmd.args(["exec", "--interactive", name]);
    if metadata.stdout.strip_suffix(b"\n") == Some(b"rust") {
        cmd.args(["/usr/local/bin/theorem-os", "__web-proof-command"]);
    } else {
        cmd.args([
            "bun",
            "apps/web/worker-command.ts",
            "--observation-source-refs",
        ]);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| "无法向运行环境投递命令。")?;
    let collect = async {
        let mut input = child.stdin.take().unwrap();
        let mut request = serde_json::to_vec(command).map_err(|_| "无法向运行环境投递命令。")?;
        request.push(b'\n');
        let _ = input.write_all(&request).await;
        drop(input);
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(32 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "运行环境拒绝了命令。")?;
        if bytes.len() > 32 * 1024 * 1024 {
            return Err("命令回执超出传输限制。");
        }
        if !child.wait().await.is_ok_and(|s| s.success()) {
            return Err("运行环境拒绝了命令。");
        }
        serde_json::from_slice(&bytes).map_err(|_| "运行环境未返回有效命令回执。")
    };
    tokio::time::timeout(Duration::from_secs(15), collect)
        .await
        .map_err(|_| "命令回执超时，请先查询当前回执再重试。")?
}

fn run_id(id: &str) -> Result<&str> {
    if !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        Ok(id)
    } else {
        Err("运行标识无效。")
    }
}

async fn inspect() -> Result<()> {
    let (image, mut controls) = launch::<String>()?;
    tokio::select! {
        caps = worker_image::probe(&image) => send(&json!({"kind":"value","value":caps})),
        _ = control(&mut controls) => Ok(()),
    }
}

async fn command() -> Result<()> {
    let (packet, mut controls) = launch::<Value>()?;
    let id = run_id(packet["id"].as_str().unwrap_or(""))?;
    let command = &packet["command"];
    if !matches!(command["type"].as_str(), Some("plan-approval" | "capture")) {
        return Err("运行请求无效。");
    }
    let name = format!("theoremos-web-{id}");
    tokio::select! {
        result=worker_command(&name,command)=>{
            let value = result?;
            let value = if command["type"] == "capture" {
                proof_stream::Stream::new(id).decode_capture(value)
                    .ok_or("运行环境未返回有效的归档检查点。")?
            } else {
                value
            };
            send(&json!({"kind":"value","value":value}))
        },
        _=control(&mut controls)=>Ok(()),
    }
}
fn replay(path: &Path, stream: &mut proof_stream::Stream<'_>) -> Result<()> {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        return Ok(());
    }
    for file in [
        "transitions.json",
        "observation.json",
        "artifact.json",
        "catalog.json",
        "terminal.json",
    ] {
        let entry = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path.join(file));
        let Ok(entry) = entry else { continue };
        if !entry
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_FRAME as u64 + 4096)
        {
            continue;
        }
        let Ok(record) =
            serde_json::from_reader::<_, Value>(io::Read::take(entry, MAX_FRAME as u64 + 4097))
        else {
            continue;
        };
        if record["webRunId"] != stream.id {
            continue;
        }
        if let Some(messages) = record["messages"].as_array() {
            for message in messages {
                stream.read(message.clone(), true)?;
            }
        }
    }
    Ok(())
}
async fn recover(name: &str, stream: &mut proof_stream::Stream<'_>) -> Result<()> {
    let mut wait = docker();
    wait.args(["wait", name]);
    if !ok(wait, 60).await {
        return Err(MISSING);
    }
    let root = tempfile::Builder::new()
        .prefix("theoremos-proof-journal-")
        .tempdir()
        .map_err(|_| MISSING)?;
    let path = root.path().join("journal");
    let mut cp = docker();
    cp.arg("cp").arg(format!("{name}:{JOURNAL}")).arg(&path);
    if !ok(cp, 15).await {
        return Err(MISSING);
    }
    replay(&path, stream)
}
async fn line(
    reader: &mut (impl AsyncBufRead + Unpin),
    max: usize,
    too_large: &'static str,
) -> Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    loop {
        let chunk = reader.fill_buf().await.map_err(|_| MISSING)?;
        if chunk.is_empty() {
            return Ok(None);
        }
        let end = chunk.iter().position(|b| *b == b'\n');
        let n = end.unwrap_or(chunk.len());
        if line.len() + n > max {
            return Err(too_large);
        }
        line.extend_from_slice(&chunk[..n]);
        reader.consume(n + usize::from(end.is_some()));
        if end.is_some() {
            return Ok(Some(line));
        }
    }
}
async fn stop(
    name: &str,
    child: &mut Child,
    stream: &mut proof_stream::Stream<'_>,
    connected: bool,
) {
    if connected && let Ok(value) = worker_command(name, &json!({"type":"capture"})).await {
        let _ = stream.capture(value);
    }
    let _ = child.kill().await;
}
async fn control(controls: &mut mpsc::Receiver<String>) -> Option<String> {
    loop {
        let op = controls.recv().await?;
        if !matches!(op.as_str(), "pause" | "resume" | "heartbeat") {
            return Some(op);
        }
    }
}

async fn expires(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn supervise(
    name: &str,
    id: &str,
    spec: Launch,
    controls: &mut mpsc::Receiver<String>,
) -> Result<()> {
    let mut cmd = docker();
    let mut child = cmd
        .args(["start", "--attach", "--interactive", name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "无法启动隔离运行环境。")?;
    let pipe = child.stdout.take().unwrap();
    let (tx, mut frames) = mpsc::channel(2);
    tokio::spawn(async move {
        let mut reader = BufReader::new(pipe);
        loop {
            let frame = line(&mut reader, MAX_FRAME, "运行输出超出限制。").await;
            let end = !matches!(frame, Ok(Some(_)));
            if tx.send(frame).await.is_err() || end {
                break;
            }
        }
    });
    send(&json!({"kind":"attached"}))?;
    let mut stream = proof_stream::Stream::new(id);
    let start = Instant::now();
    let mut deadline = Deadline::for_request(&spec.request, start);
    let plan_approval = spec.request["input"]["planApproval"] == true;
    let mut heartbeat = tokio::time::interval_at(start + HEARTBEAT, HEARTBEAT);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut input = child.stdin.take().unwrap();
    let mut request = serde_json::to_vec(&spec.request).map_err(|_| "运行请求无效。")?;
    request.push(b'\n');
    let input_task = tokio::spawn(async move {
        let wrote = input.write_all(&request).await.is_ok();
        if spec.worker_control && wrote {
            Some(input)
        } else {
            None
        }
    });
    tokio::pin!(input_task);
    let mut wrote = false;
    let mut input: Option<tokio::process::ChildStdin> = None;
    loop {
        tokio::select! {
            _ = expires(deadline.at()) => {
                stop(name, &mut child, &mut stream, true).await;
                return Err(TIMEOUT);
            }
            _ = heartbeat.tick(), if input.is_some() => {
                if let Some(pipe) = input.as_mut() {
                    let _ = tokio::time::timeout(Duration::from_millis(100), pipe.write_all(b"\n")).await;
                }
            }
            op = controls.recv() => match op.as_deref() {
                Some("cancel") | None => {
                    stop(name, &mut child, &mut stream, op.is_some()).await;
                    return Ok(());
                }
                _ => {}
            },
            result = &mut input_task, if !wrote => {
                wrote = true;
                input = result.ok().flatten();
            },
            frame = frames.recv() => match frame {
                Some(Ok(Some(raw))) => {
                    if let Ok(value) = serde_json::from_str(&String::from_utf8_lossy(&raw))
                        && let Some(waiting) = stream.read(value, false)?
                        && plan_approval
                        && let Err(message) = deadline.set_waiting(waiting, Instant::now())
                    {
                        stop(name, &mut child, &mut stream, true).await;
                        return Err(message);
                    }
                }
                Some(Err(err)) => {
                    stop(name, &mut child, &mut stream, true).await;
                    return Err(err);
                }
                _ => break,
            }
        }
    }
    drop(input);
    tokio::select! {
        _ = child.wait() => {},
        _ = expires(deadline.at()) => {
            stop(name, &mut child, &mut stream, true).await;
            return Err(TIMEOUT);
        }
        op = control(controls) => {
            stop(name, &mut child, &mut stream, op.is_some()).await;
            return Ok(());
        }
    }
    if stream.result {
        return Ok(());
    }
    if !stream.worker_error {
        let recovery = tokio::select! {
            result = recover(name, &mut stream) => result,
            op = control(controls) => {
                stop(name, &mut child, &mut stream, op.is_some()).await;
                return Ok(());
            }
        };
        if stream.result {
            return recovery;
        }
        if let Err(error) = recovery {
            stop(name, &mut child, &mut stream, true).await;
            return Err(error);
        }
    }
    stop(name, &mut child, &mut stream, true).await;
    if stream.worker_error {
        Ok(())
    } else {
        Err(MISSING)
    }
}

fn launch<T: DeserializeOwned>() -> Result<(T, mpsc::Receiver<String>)> {
    let mut input = io::stdin().lock();
    let mut first = String::new();
    input.read_line(&mut first).map_err(|_| "运行请求无效。")?;
    let spec = serde_json::from_str(&first).map_err(|_| "运行请求无效。")?;
    drop(input);
    let (sender, receiver) = mpsc::channel(16);
    std::thread::spawn(move || {
        for line in io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            if sender.blocking_send(line).is_err() {
                break;
            }
        }
    });
    Ok((spec, receiver))
}
async fn proof() -> Result<()> {
    let (request, mut controls) = launch::<Request>()?;
    let id = run_id(request.request["id"].as_str().unwrap_or(""))?.to_owned();
    let environment = request.request["input"]["environment"]
        .as_str()
        .unwrap_or("standard")
        .to_owned();
    if !matches!(environment.as_str(), "mathlib" | "standard")
        || request.image.is_empty()
        || request.image.starts_with('-')
    {
        return Err("运行请求无效。");
    }
    let spec = tokio::select! {
        selected = request.select() => selected?,
        _ = control(&mut controls) => return Ok(()),
    };
    let name = format!("theoremos-web-{id}");
    let created = ok(create(&spec, &name, &environment), 30).await;
    let result = if !created {
        Err("无法创建隔离运行环境，请检查 Docker 与 worker 镜像。")
    } else {
        let cancelled = loop {
            match controls.try_recv() {
                Ok(op) if op == "cancel" => break true,
                Ok(_) => continue,
                Err(mpsc::error::TryRecvError::Disconnected) => break true,
                Err(mpsc::error::TryRecvError::Empty) => break false,
            }
        };
        if cancelled {
            Ok(())
        } else {
            supervise(&name, &id, spec, &mut controls).await
        }
    };
    if !remove(&name).await {
        remove(&name).await;
    }
    result
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        None => proof().await,
        Some("explain") => language::run(language::Role::Explain).await,
        Some("formalize") => language::run(language::Role::Formalize).await,
        Some("paper") => paper::run().await,
        Some("precheck") => precheck::run().await,
        Some("inspect") => inspect().await,
        Some("command") => command().await,
        _ => Err("运行请求无效。"),
    };
    if let Err(e) = result {
        let _ = send(&json!({"kind":"failure","message":e}));
        std::process::exit(1);
    }
}
