//! Full duplex requests for an app-server with native AgentControl enabled.
use super::{INVALID, RPC, Result, Session, Wire, rpc_result, unsupported};
use crate::{codex_child::Launch, codex_dispatch, team_control};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, OnceLock},
};
use tokio::{
    sync::{Mutex, OwnedMutexGuard, broadcast, mpsc, oneshot, watch},
    task::{JoinHandle, JoinSet},
    time::{Instant, timeout_at},
};

const CONTROL: &str = "theoremos/agentControl/request";
const CLOSING: &str = "math_codex_transport_closed:closing";

#[derive(Debug)]
pub enum CallbackError {
    /// Feedback the host intends to expose to the calling agent.
    Input(String),
    Internal,
}

pub trait TeamHost: Send + Sync + 'static {
    /// The returned future may await other requests on this connection.
    fn request(
        &self,
        params: Value,
        connection: Connection,
    ) -> impl Future<Output = std::result::Result<Value, CallbackError>> + Send;
    fn tool(&self, _params: Value) -> impl Future<Output = Option<Value>> + Send {
        std::future::ready(None)
    }
    /// Delivered in wire order, including events preceding the turn/start response.
    fn notification(&self, method: &str, params: Value);
}

type Reply = oneshot::Sender<Result<Value>>;
struct Command {
    method: String,
    params: Value,
    reply: Option<Reply>,
}

#[derive(Clone)]
pub struct Connection {
    commands: mpsc::UnboundedSender<Command>,
    terminal: watch::Sender<Option<String>>,
    identity: Arc<OnceLock<(String, String)>>,
    writer: Arc<Mutex<()>>,
    turns: broadcast::Sender<TurnEvent>,
}

impl Connection {
    fn close(&self, reason: String) {
        self.terminal.send_if_modified(|state| {
            if state.is_some() {
                return false;
            }
            *state = Some(reason);
            true
        });
    }
    pub async fn closed(&self) -> String {
        self.terminal
            .subscribe()
            .wait_for(Option::is_some)
            .await
            .expect("connection owns the sender")
            .as_ref()
            .unwrap()
            .clone()
    }
    fn send(&self, command: Command) -> Result<()> {
        if let Some(reason) = self.terminal.borrow().as_ref() {
            return Err(reason.clone());
        }
        self.commands.send(command).map_err(|_| CLOSING.into())
    }
    /// Use null for a notification with no params field, such as initialized.
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(Command {
            method: method.into(),
            params,
            reply: None,
        })
    }
    pub async fn request(&self, method: &str, params: Value, deadline: Instant) -> Result<Value> {
        let until = deadline.min(Instant::now() + RPC);
        let (reply, response) = oneshot::channel();
        if until > Instant::now() {
            self.send(Command {
                method: method.into(),
                params,
                reply: Some(reply),
            })?;
            match timeout_at(until, response).await {
                Ok(Ok(result)) => return result,
                Ok(Err(_)) => return Err(self.closed().await),
                Err(_) => {}
            }
        }
        let reason = format!("math_codex_rpc_timeout:{method}");
        self.close(reason.clone());
        Err(reason)
    }
    pub async fn initialize(&self, deadline: Instant) -> Result<()> {
        self.request("initialize", codex_dispatch::initialize(true), deadline)
            .await?;
        self.notify("initialized", Value::Null)?;
        let caps = self
            .request("theoremos/agentControl/capabilities", json!({}), deadline)
            .await
            .map_err(|_| "math_native_agent_control_backend_required")?;
        if caps["version"] != 1
            || caps["backend"] != "theoremos-host"
            || caps["nativeTools"] != true
            || caps["isolatedChildBootstrap"] != true
        {
            return Err("math_native_agent_control_backend_required".into());
        }
        Ok(())
    }
}

#[derive(Clone)]
struct TurnEvent {
    thread: String,
    turn: String,
    event: Progress,
}

#[derive(Clone)]
enum Progress {
    Terminal(Value),
    CallbackStarted,
    CallbackSettled {
        operation: String,
        reply: Result<Value>,
    },
}

impl Connection {
    /// Initialize AgentControl first. Settings carry the frozen tools and resume-history policy.
    pub async fn open_thread(
        &self,
        mut settings: Value,
        mut binding: Value,
        resume: Option<&str>,
        bootstrap: Option<Value>,
        deadline: Instant,
    ) -> Result<(String, Value)> {
        let _opening = self
            .writer
            .try_lock()
            .map_err(|_| "math_codex_thread_already_open")?;
        if self.identity.get().is_some() {
            return Err("math_codex_thread_already_open".into());
        }
        let settings_object = settings
            .as_object_mut()
            .ok_or("math_codex_invalid_message")?;
        let tools = settings_object
            .remove("dynamicTools")
            .map(serde_json::from_value)
            .transpose()
            .map_err(|_| "math_codex_invalid_message")?;
        let metadata_only = settings_object
            .remove("excludeTurns")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        let binding_object = binding
            .as_object_mut()
            .ok_or("math_codex_invalid_message")?;
        if let Some(id) = resume {
            if binding_object
                .get("threadId")
                .is_some_and(|saved| !saved.is_null() && saved != id)
            {
                return Err("math_codex_session_binding_mismatch".into());
            }
            binding_object.insert("threadId".into(), id.into());
        }
        let expected_path = bootstrap
            .as_ref()
            .and_then(|capture| capture.pointer("/source/subagent/thread_spawn/agent_path"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let expected_session = bootstrap
            .as_ref()
            .map(|capture| {
                let session = capture["sessionId"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or("math_native_agent_control_child_binding_mismatch")?;
                binding_object.insert(
                    "member".into(),
                    json!({"sessionId":session, "threadId":capture["threadId"]}),
                );
                Ok::<String, &str>(session.into())
            })
            .transpose()?;
        let binding = serde_json::from_value(binding).map_err(|_| "math_codex_invalid_message")?;
        let request = codex_dispatch::thread(
            resume.unwrap_or(""),
            metadata_only,
            settings,
            tools,
            bootstrap,
        )?;
        let mut result = self
            .request(request.method, request.params, deadline)
            .await?;
        let thread = codex_dispatch::bind(binding, &result)?;
        let session = expected_session.unwrap_or_else(|| thread.clone());
        let snapshot = if result["agentControl"].is_null() {
            self.request(
                "theoremos/agentControl/snapshot",
                json!({"threadId":thread}),
                deadline,
            )
            .await?
        } else {
            result["agentControl"].take()
        };
        if snapshot["sessionId"] != session
            || snapshot["agent"]["threadId"] != thread
            || !snapshot["configSnapshot"].is_object()
        {
            return Err("math_team_native_start_identity_changed".into());
        }
        if expected_path
            .is_some_and(|expected| snapshot["agent"]["metadata"]["agentPath"] != expected)
        {
            return Err("math_team_native_start_path_changed".into());
        }
        self.identity
            .set((thread.clone(), session))
            .map_err(|_| "math_codex_thread_already_open")?;
        Ok((thread, snapshot))
    }

    pub async fn start_turn(
        &self,
        spec: codex_dispatch::Turn,
        deadline: Instant,
    ) -> Result<TeamTurn> {
        self.dispatch_turn("turn/start", codex_dispatch::turn(spec), deadline)
            .await
    }

    pub async fn member_input(
        &self,
        envelope: Value,
        message: &str,
        first: bool,
        skills: Vec<codex_dispatch::Skill>,
        deadline: Instant,
    ) -> Result<TeamTurn> {
        let (thread, _) = self
            .identity
            .get()
            .ok_or("math_codex_session_binding_mismatch")?;
        let params = codex_dispatch::member_input(envelope, thread, message, first, skills)?;
        self.dispatch_turn("theoremos/agentControl/input", params, deadline)
            .await
    }

    async fn dispatch_turn(
        &self,
        method: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<TeamTurn> {
        let (thread, _) = self
            .identity
            .get()
            .ok_or("math_codex_session_binding_mismatch")?;
        if params["threadId"] != *thread {
            return Err("math_codex_session_binding_mismatch".into());
        }
        // Subscribe before writing. The peer may complete the turn before acknowledging its ID.
        let mut turn = TeamTurn {
            connection: self.clone(),
            _writer: self
                .writer
                .clone()
                .try_lock_owned()
                .map_err(|_| "math_codex_turn_already_running")?,
            events: self.turns.subscribe(),
            id: String::new(),
            settled: false,
        };
        let reply = self.request(method, params, deadline).await?;
        if reply.get("threadId").is_some_and(|id| id != thread) {
            return Err("math_codex_session_binding_mismatch".into());
        }
        turn.id = reply["turn"]["id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or("math_codex_turn_missing")?
            .into();
        Ok(turn)
    }
}

/// A turn belongs to one writer until its terminal message and AgentControl handoff agree.
pub struct TeamTurn {
    connection: Connection,
    _writer: OwnedMutexGuard<()>,
    events: broadcast::Receiver<TurnEvent>,
    id: String,
    settled: bool,
}
impl TeamTurn {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub async fn wait(mut self, deadline: Instant) -> Result<Value> {
        let mut terminal: Option<Value> = None;
        let mut pending = 0usize;
        let mut handoff = team_control::TurnHandoff::default();
        let mut until = deadline;
        let (thread, _) = self
            .connection
            .identity
            .get()
            .expect("turn belongs to an open thread");
        loop {
            let event = tokio::select! {
                event = timeout_at(until,self.events.recv()) => event.map_err(|_| if terminal.is_some() {
                    "math_native_agent_control_handoff_timeout"
                } else { "math_codex_turn_timeout" })?.map_err(|_| "math_codex_transport_closed:preack_overflow")?,
                reason = self.connection.closed() => return Err(reason),
            };
            if event.thread != *thread || event.turn != self.id {
                continue;
            }
            match event.event {
                Progress::Terminal(turn) => {
                    until = until.min(Instant::now() + RPC);
                    terminal = Some(turn);
                }
                Progress::CallbackStarted => pending += 1,
                Progress::CallbackSettled { operation, reply } => {
                    pending = pending.saturating_sub(1);
                    if operation != "tool" {
                        handoff.acknowledge(&operation, &reply?)?;
                    }
                }
            }
            if pending == 0
                && terminal
                    .as_ref()
                    .is_some_and(|turn| handoff.ready(turn["status"] == "interrupted"))
            {
                self.settled = true;
                return Ok(terminal.unwrap());
            }
        }
    }
}
impl Drop for TeamTurn {
    fn drop(&mut self) {
        if !self.settled {
            self.connection
                .close("math_codex_transport_closed:unsettled_turn".into());
        }
    }
}

struct DriverExit<'a>(&'a Connection);
impl Drop for DriverExit<'_> {
    fn drop(&mut self) {
        self.0
            .close("math_codex_transport_closed:driver_stopped".into());
    }
}

pub struct TeamSession {
    connection: Connection,
    stopped: Option<JoinHandle<Result<()>>>,
}
impl Session {
    pub fn launch_team(
        executable: &str,
        environment: &HashMap<String, String>,
        launch: Option<Launch<'_>>,
        host: impl TeamHost,
    ) -> Result<TeamSession> {
        let runtime =
            tokio::runtime::Handle::try_current().map_err(|_| "math_codex_runtime_required")?;
        let mut wire = Wire::launch(executable, environment, launch)?;
        let (commands, incoming) = mpsc::unbounded_channel();
        let (terminal, _) = watch::channel(None);
        let connection = Connection {
            commands,
            terminal,
            identity: Arc::new(OnceLock::new()),
            writer: Arc::new(Mutex::new(())),
            // Only terminal messages and handoff callbacks enter this queue.
            turns: broadcast::channel(128).0,
        };
        let peer = connection.clone();
        let stopped = runtime.spawn(async move {
            // Also wake outstanding requests if the runtime cancels this task.
            let _on_exit = DriverExit(&peer);
            let mut callbacks = JoinSet::new();
            if let Err(reason) =
                dispatch(&mut wire, &peer, incoming, Arc::new(host), &mut callbacks).await
            {
                peer.close(reason);
            }
            // A frozen writer requires both stopped processes and settled host callbacks.
            callbacks.shutdown().await;
            tokio::task::spawn_blocking(move || wire.stop())
                .await
                .map_err(|_| "math_codex_transport_closed:writer_stop_failed")?
        });
        Ok(TeamSession {
            connection,
            stopped: Some(stopped),
        })
    }
}

impl TeamSession {
    pub fn connection(&self) -> Connection {
        self.connection.clone()
    }
    /// Wait for all outstanding host callbacks to cancel and the writer group to stop.
    pub async fn stop(mut self) -> Result<()> {
        self.connection.close(CLOSING.into());
        self.stopped
            .take()
            .unwrap()
            .await
            .map_err(|_| "math_codex_transport_closed:driver_failed")?
    }
}
impl Drop for TeamSession {
    fn drop(&mut self) {
        self.connection.close(CLOSING.into());
    }
}

async fn dispatch(
    wire: &mut Wire,
    peer: &Connection,
    mut commands: mpsc::UnboundedReceiver<Command>,
    host: Arc<impl TeamHost>,
    callbacks: &mut JoinSet<(Value, Option<TurnEvent>)>,
) -> Result<()> {
    let mut next_id = 0_u64;
    let mut waiting: HashMap<u64, (String, Reply)> = HashMap::new();
    let mut terminal = peer.terminal.subscribe();
    loop {
        if terminal.borrow().is_some() {
            return Ok(());
        }
        tokio::select! {
            _ = terminal.changed() => return Ok(()),
            Some(cmd) = commands.recv() => {
                let mut frame = json!({"method":cmd.method});
                if cmd.reply.is_some() || !cmd.params.is_null() {
                    frame["params"] = cmd.params;
                }
                if let Some(reply) = cmd.reply {
                    if reply.is_closed() { continue; }
                    next_id += 1;
                    frame["id"] = next_id.into();
                    waiting.insert(next_id, (cmd.method, reply));
                }
                wire.write(frame)?;
            },
            Some(result) = callbacks.join_next(), if !callbacks.is_empty() => {
                let (frame,event) = result.map_err(|_| "math_codex_transport_closed:callback_failed")?;
                wire.write(frame)?;
                if let Some(event) = event { let _ = peer.turns.send(event); }
            },
            result = wire.next_frame() => {
                let mut frame = result?;
                let Some(method) = frame["method"].as_str() else {
                    if let Some(id) = frame["id"].as_u64()
                        && let Some((method,reply)) = waiting.remove(&id) {
                        let result = rpc_result(&method, frame);
                        if result.as_ref().is_err_and(|reason| reason == INVALID) {
                            return Err(INVALID.into());
                        }
                        let _ = reply.send(result);
                    }
                    continue;
                };
                let Some(id) = frame.get("id").cloned() else {
                    let method = method.to_owned();
                    let params = frame["params"].take();
                    if !params.is_null() && !params.is_object() { return Err(INVALID.into()); }
                    if method == "turn/completed"
                        && let Some(thread) = params["threadId"].as_str()
                        && let Some(turn) = params["turn"]["id"].as_str()
                        && matches!(params["turn"]["status"].as_str(),Some("completed" | "failed" | "interrupted"))
                        && peer.turns.receiver_count() != 0 {
                        let _ = peer.turns.send(TurnEvent { thread:thread.into(), turn:turn.into(),
                            event:Progress::Terminal(params["turn"].clone()) });
                    }
                    host.notification(&method, if params.is_null() { json!({}) } else { params });
                    continue;
                };
                let method = method.to_owned();
                if method == "item/tool/call" {
                    let params = frame["params"].take();
                    let event = peer.identity.get().and_then(|(thread, _)| {
                        if params["threadId"] != *thread { return None; }
                        let turn = params["turnId"].as_str()?;
                        let event = TurnEvent {thread:thread.clone(),turn:turn.into(),event:Progress::CallbackStarted};
                        let _ = peer.turns.send(event.clone());
                        Some(event)
                    });
                    let host = host.clone();
                    callbacks.spawn(async move {
                        let frame = match host.tool(params).await {
                            Some(reply) => json!({"id":id,"result":reply}),
                            None => unsupported(&id),
                        };
                        let event = event.map(|mut event| {
                            event.event = Progress::CallbackSettled {operation:"tool".into(),reply:Ok(json!({}))};
                            event
                        });
                        (frame, event)
                    });
                    continue;
                }
                if method != CONTROL {
                    wire.write(unsupported(&id))?;
                    continue;
                }
                let params = frame["params"].take();
                let Ok(turn) = team_control::turn_callback(&params) else {
                    wire.write(callback_reply(id, Err(CallbackError::Internal)))?;
                    continue;
                };
                let handoff = turn.and_then(|turn| {
                    let (thread,session) = peer.identity.get()?;
                    if params["threadId"] != *thread || params["sessionId"] != *session { return None; }
                    let event = TurnEvent { thread:thread.clone(), turn:turn.into(), event:Progress::CallbackStarted };
                    let _ = peer.turns.send(event.clone());
                    Some((params["operation"].as_str().unwrap().to_owned(),event))
                });
                let (host, connection) = (host.clone(), peer.clone());
                callbacks.spawn(async move {
                    let reply = host.request(params, connection).await;
                    let handoff = handoff.map(|(operation,mut event)| {
                        // Only admitTurn's decision is needed by TurnHandoff.
                        let result = match &reply {
                            Ok(value) if value.is_object() => Ok(json!({"result":value["result"]})),
                            _ => Err("math_native_agent_control_handoff_failed".into()),
                        };
                        event.event = Progress::CallbackSettled {operation,reply:result};
                        event
                    });
                    (callback_reply(id,reply), handoff)
                });
            }
        }
    }
}

fn callback_reply(id: Value, result: std::result::Result<Value, CallbackError>) -> Value {
    match result {
        Ok(reply) if reply.is_object() => json!({"id":id,"result":reply}),
        Err(CallbackError::Input(message)) => {
            json!({"id":id,"error":{"code":-32602,"message":message}})
        }
        _ => json!({"id":id,"error":{"code":-32603,"message":"Headless tool request failed"}}),
    }
}
