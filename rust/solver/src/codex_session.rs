//! Direct app-server transports for independent researchers and teams. The caller
//! owns the frozen context, validates completed output and persists callbacks.
use crate::{
    codex_child::{CodexChild, Launch},
    codex_dispatch::{self, Binding, Turn},
    codex_frames::Decoder,
    codex_stdio::{CodexStdin, CodexStdout},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    os::fd::BorrowedFd,
    time::Duration,
};
use tokio::{
    sync::mpsc,
    time::{Instant, timeout_at},
};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "math_codex_transport_closed:invalid_frame";
const RPC: Duration = Duration::from_secs(120);
enum Input {
    Frame(Vec<u8>),
    Closed(String),
}

mod team;
pub use team::{CallbackError, Connection, TeamHost, TeamSession};

pub enum TurnAction {
    Continue,
    Submit,
    Steer(&'static str),
}

/// The two clients share the child, sockets, framing and writer-stop confirmation.
struct Wire {
    child: CodexChild,
    input: CodexStdin,
    output: CodexStdout,
    incoming: mpsc::Receiver<Input>,
    stopped: bool,
}
impl Wire {
    fn launch(
        executable: &str,
        environment: &HashMap<String, String>,
        launch: Option<Launch<'_>>,
    ) -> Result<Self> {
        let (events, incoming) = mpsc::channel(8);
        let write_error = events.clone();
        let mut input = CodexStdin::open(move |code| {
            let _ = write_error.blocking_send(Input::Closed(format!(
                "math_codex_transport_closed:stdin_error:{code}"
            )));
        })
        .map_err(|e| e.to_string())?;
        let mut decoder = Decoder::default();
        let mut output = CodexStdout::open(move |chunk| {
            let terminal = match chunk {
                Ok(bytes) if !bytes.is_empty() => {
                    let (frames, oversized) = decoder.push(&bytes);
                    for frame in frames {
                        if events.blocking_send(Input::Frame(frame)).is_err() {
                            return false;
                        }
                    }
                    if !oversized {
                        return true;
                    }
                    "math_codex_transport_closed:frame_too_large".to_owned()
                }
                Ok(_) => "math_codex_transport_closed:stdout_eof".to_owned(),
                Err(e) => format!("math_codex_transport_closed:stdout_error:{e}"),
            };
            let _ = events.blocking_send(Input::Closed(terminal));
            false
        })
        .map_err(|e| e.to_string())?;
        // Borrow only for spawn; it duplicates each socket into the owned child.
        let child = CodexChild::launch(
            executable,
            environment,
            unsafe { BorrowedFd::borrow_raw(input.child_fd().unwrap()) },
            unsafe { BorrowedFd::borrow_raw(output.child_fd().unwrap()) },
            launch,
            |_, _| {},
        )
        .map_err(|e| format!("math_codex_transport_closed:spawn_error:{e}"))?;
        input.spawned();
        output.spawned();
        Ok(Self {
            child,
            input,
            output,
            incoming,
            stopped: false,
        })
    }
    fn write(&self, frame: Value) -> Result<()> {
        self.input
            .write(frame.to_string())
            .map_err(|_| "math_codex_transport_closed:stdin_error:EPIPE".into())
    }
    async fn next_frame(&mut self) -> Result<Value> {
        let bytes = match self.incoming.recv().await {
            Some(Input::Frame(bytes)) => bytes,
            Some(Input::Closed(error)) => return Err(error),
            None => return Err("math_codex_transport_closed:stdout_eof".into()),
        };
        let frame: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if !frame.is_object() || frame.get("method").is_some_and(|v| !v.is_string()) {
            return Err(INVALID.into());
        }
        Ok(frame)
    }

    fn stop(&mut self) -> Result<()> {
        self.input.close();
        self.child.stop();
        self.incoming.close();
        self.output.close();
        let result = self.child.confirm().map_err(str::to_owned);
        self.stopped = result.is_ok();
        result
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        if !self.stopped {
            let _ = self.stop();
        }
    }
}

fn unsupported(id: &Value) -> Value {
    json!({"id":id,"error":{"code":-32601,"message":"Interactive requests are unavailable in headless mathematics"}})
}

pub struct Session {
    wire: Wire,
    pending: VecDeque<Value>,
    pending_bytes: usize,
    next_id: u64,
    thread: String,
}
impl Session {
    pub fn launch(executable: &str, environment: &HashMap<String, String>) -> Result<Self> {
        Self::launch_inner(executable, environment, None)
    }
    pub fn launch_isolated(
        executable: &str,
        environment: &HashMap<String, String>,
        launch: Launch<'_>,
    ) -> Result<Self> {
        Self::launch_inner(executable, environment, Some(launch))
    }
    fn launch_inner(
        executable: &str,
        environment: &HashMap<String, String>,
        launch: Option<Launch<'_>>,
    ) -> Result<Self> {
        Ok(Self {
            wire: Wire::launch(executable, environment, launch)?,
            pending: VecDeque::new(),
            pending_bytes: 0,
            next_id: 0,
            thread: String::new(),
        })
    }
    async fn read(&mut self, deadline: Instant) -> Result<Value> {
        loop {
            let frame = timeout_at(deadline, self.wire.next_frame())
                .await
                .map_err(|_| "math_codex_rpc_timeout")??;
            if frame.get("method").is_some() && frame.get("id").is_some() {
                self.wire.write(unsupported(&frame["id"]))?;
            } else {
                return Ok(frame);
            }
        }
    }
    async fn request(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        self.wire
            .write(json!({"id":id,"method":method,"params":params}))?;
        let until = deadline.min(Instant::now() + RPC);
        loop {
            let frame = self.read(until).await.map_err(|e| {
                if e == "math_codex_rpc_timeout" {
                    format!("{e}:{method}")
                } else {
                    e
                }
            })?;
            if frame.get("method").is_some() {
                if matches!(method, "turn/start" | "turn/interrupt" | "turn/steer")
                    && matches!(
                        frame["method"].as_str(),
                        Some(
                            "turn/completed"
                                | "thread/tokenUsage/updated"
                                | "fs/changed"
                                | "item/started"
                                | "item/completed"
                                | "item/agentMessage/delta"
                                | "item/commandExecution/outputDelta"
                        )
                    )
                {
                    let bytes = frame.to_string().len();
                    // Refuse a broken peer rather than evict a buffered terminal or usage receipt.
                    if self.pending.len() >= 4096 || self.pending_bytes + bytes > 8 * 1024 * 1024 {
                        return Err("math_codex_transport_closed:preack_overflow".into());
                    }
                    self.pending_bytes += bytes;
                    self.pending.push_back(frame);
                }
            } else if frame["id"].as_u64() == Some(id) {
                return rpc_result(method, frame);
            }
        }
    }
    pub async fn open(
        &mut self,
        settings: Value,
        binding: Binding,
        resume: Option<&str>,
        deadline: Instant,
    ) -> Result<&str> {
        self.request("initialize", codex_dispatch::initialize(false), deadline)
            .await?;
        self.wire.write(json!({"method":"initialized"}))?;
        let request = codex_dispatch::thread(resume.unwrap_or(""), false, settings, None, None)?;
        let result = self
            .request(request.method, request.params, deadline)
            .await?;
        self.thread = codex_dispatch::bind(binding, &result)?.to_string();
        Ok(&self.thread)
    }

    /// Notifications from other threads or unacknowledged turns cannot count
    /// as this turn's output. The observer handles activity, usage and watches.
    pub async fn run(
        &mut self,
        spec: Turn,
        watch: Option<(&str, &str)>,
        deadline: Instant,
        mut observe: impl FnMut(&str, &Value) -> Result<TurnAction>,
    ) -> Result<String> {
        let params = codex_dispatch::turn(spec);
        if params["threadId"] != self.thread || self.thread.is_empty() {
            return Err("math_codex_session_binding_mismatch".into());
        }
        if let Some((id, path)) = watch {
            let response = self
                .request("fs/watch", json!({"watchId":id,"path":path}), deadline)
                .await?;
            if response["path"]
                .as_str()
                .is_none_or(|p| !std::path::Path::new(p).is_absolute())
            {
                return Err("math_codex_output_watch_path_missing".into());
            }
        }
        let started = self.request("turn/start", params, deadline).await?;
        let turn = started["turn"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("math_codex_turn_missing")?
            .to_owned();
        let action = observe(
            "turn/acknowledged",
            &json!({"threadId":self.thread,"turnId":turn}),
        )?;
        let mut wrote = false;
        let mut interrupted = self.apply_turn_action(action, &turn, deadline).await?;
        let outcome = loop {
            let frame = match self.pending.pop_front() {
                Some(frame) => {
                    self.pending_bytes -= frame.to_string().len();
                    frame
                }
                None => self.read(deadline).await?,
            };
            let method = frame["method"].as_str().unwrap_or("");
            let p = &frame["params"];
            if p.get("threadId")
                .and_then(Value::as_str)
                .is_some_and(|id| id != self.thread)
            {
                continue;
            }
            if method == "fs/changed" {
                if !interrupted && watch.is_some_and(|(id, _)| p["watchId"] == id) {
                    let action = observe(method, p)?;
                    interrupted = self.apply_turn_action(action, &turn, deadline).await?;
                }
            } else if method == "turn/completed" {
                if p["turn"]["id"] != turn {
                    continue;
                }
                let Some(status) = p["turn"]["status"]
                    .as_str()
                    .filter(|s| matches!(*s, "completed" | "interrupted" | "failed"))
                else {
                    continue;
                };
                let final_outputs = p["turn"]["items"]
                    .as_array()
                    .is_some_and(|items| items.iter().any(meaningful));
                observe(method, p)?;
                break match status {
                    "interrupted" if interrupted => "submitted",
                    "completed" if !wrote && !final_outputs => "failed",
                    other => other,
                }
                .to_owned();
            } else if p["turnId"] == turn {
                wrote |= match method {
                    "item/completed" | "item/started" => meaningful(&p["item"]),
                    "item/agentMessage/delta" => {
                        p["delta"].as_str().is_some_and(|s| !s.trim().is_empty())
                    }
                    "item/commandExecution/outputDelta" => {
                        p["delta"].as_str().is_some_and(|s| !s.is_empty())
                    }
                    _ => false,
                };
                observe(method, p)?;
            }
        };
        if let Some((id, _)) = watch {
            self.request("fs/unwatch", json!({"watchId":id}), deadline)
                .await?;
        }
        Ok(outcome)
    }
    async fn apply_turn_action(
        &mut self,
        action: TurnAction,
        turn: &str,
        deadline: Instant,
    ) -> Result<bool> {
        match action {
            TurnAction::Submit => {
                self.request(
                    "turn/interrupt",
                    json!({"threadId":self.thread,"turnId":turn}),
                    deadline,
                )
                .await?;
                Ok(true)
            }
            TurnAction::Steer(text) => {
                // The turn may already have completed while the watch notification was queued.
                let _ = self
                    .request(
                        "turn/steer",
                        json!({"threadId":self.thread,"expectedTurnId":turn,
                        "input":[{"type":"text","text":text,"text_elements":[]}]}),
                        deadline,
                    )
                    .await;
                Ok(false)
            }
            TurnAction::Continue => Ok(false),
        }
    }
    pub fn stop(&mut self) -> Result<()> {
        self.wire.stop()
    }
}

fn rpc_result(method: &str, frame: Value) -> Result<Value> {
    if !frame["error"].is_null() {
        let code = frame["error"]["code"].as_i64();
        if (matches!(method, "initialize" | "thread/start")
            || method.starts_with("theoremos/agentControl/"))
            && matches!(code, Some(401 | 403))
        {
            return Err("math_codex_authentication_failed".into());
        }
        return Err(format!(
            "math_codex_rpc_failed:{}:{method}",
            code.map(|c| c.to_string())
                .unwrap_or_else(|| "invalid_code".into())
        ));
    }
    let result = frame
        .get("result")
        .filter(|v| !v.is_null())
        .cloned()
        .unwrap_or(json!({}));
    if !result.is_object() {
        return Err(INVALID.into());
    }
    Ok(result)
}
fn meaningful(item: &Value) -> bool {
    matches!(
        item["type"].as_str(),
        Some(
            "commandExecution"
                | "fileChange"
                | "mcpToolCall"
                | "dynamicToolCall"
                | "collabAgentToolCall"
                | "webSearch"
                | "imageView"
        )
    ) || (item["type"] == "agentMessage"
        && item["text"].as_str().is_some_and(|s| !s.trim().is_empty()))
}
