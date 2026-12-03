//! AgentControl archive transitions. The caller saves the archive before executing an effect.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use theoremos_lean::configuration::canonical_json;
use theoremos_solver::team_control::{Mailbox, session, turn_callback};

type Result<T> = std::result::Result<T, String>;
const UNKNOWN: &str = "math_team_native_member_unknown";
const CALLER: &str = "math_team_native_caller_changed";
const ID: &str = "math_team_native_identity_required";
const INVALID: &str = "math_team_native_archive_invalid";
#[derive(Debug)]
pub enum Effect {
    Ready(Value),
    Deliver {
        response: Value,
        delivery: Delivery,
    },
    Lifecycle {
        key: String,
        action: &'static str,
        input: Value,
    },
    Pending,
}
#[derive(Debug)]
pub struct Delivery {
    pub thread: String,
    pub params: Value,
    sequence: u64,
    generation: u64,
    indices: Vec<u32>,
}
pub struct TeamState {
    pub archive: Value,
    mailbox: Mailbox,
    attached: HashMap<String, (u64, bool)>,
    generation: u64,
    sending: HashMap<String, u64>,
    pending: HashMap<String, String>,
    admitted: HashMap<String, (String, String)>,
    spawning: HashMap<String, String>,
}
fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ID.into())
}
fn object(v: &Value) -> Result<&Value> {
    v.is_object()
        .then_some(v)
        .ok_or_else(|| "math_team_native_object_required".into())
}
fn uuid() -> Result<String> {
    super::super::uuid().map_err(|e| e.to_string())
}
fn ready(result: Value) -> Effect {
    Effect::Ready(json!({"result":result}))
}
impl TeamState {
    pub fn new(mut archive: Value) -> Result<Self> {
        if !archive["operations"].is_array() || !archive["workers"].is_array() {
            return Err(INVALID.into());
        }
        let control = &archive["nativeControl"];
        let (sequence, entries) = if control.is_null() {
            (0, vec![])
        } else {
            (
                control["sequence"].as_u64().ok_or(INVALID)?,
                serde_json::from_value(control["mailbox"].clone()).map_err(|_| INVALID)?,
            )
        };
        let mut mailbox = Mailbox::new(sequence, entries);
        for i in mailbox.recover(None) {
            archive["nativeControl"]["mailbox"][i as usize]["status"] = json!("uncertain");
        }
        Ok(Self {
            archive,
            mailbox,
            attached: HashMap::new(),
            generation: 0,
            sending: HashMap::new(),
            pending: HashMap::new(),
            admitted: HashMap::new(),
            spawning: HashMap::new(),
        })
    }
    fn workers(&self) -> &[Value] {
        self.archive["workers"].as_array().unwrap()
    }
    fn worker(&self, actor: &str) -> Result<usize> {
        self.workers()
            .iter()
            .position(|w| w["id"] == actor && w["native"].is_object())
            .ok_or_else(|| UNKNOWN.into())
    }
    fn by_thread(&self, thread: &str) -> Result<usize> {
        self.workers()
            .iter()
            .position(|w| w["native"]["threadId"] == thread)
            .ok_or_else(|| UNKNOWN.into())
    }
    fn thread(&self, actor: &str) -> Result<&str> {
        if actor == "lead" {
            text(&self.archive["nativeControl"], "rootThreadId")
        } else {
            text(&self.workers()[self.worker(actor)?]["native"], "threadId")
        }
    }
    pub fn owns_turn(&self, actor: &str, call: &Value) -> bool {
        let Ok(thread) = self.thread(actor) else {
            return false;
        };
        call["threadId"] == thread
            && self
                .admitted
                .get(thread)
                .is_some_and(|(_, turn)| call["turnId"] == turn.as_str())
    }
    pub fn checked_notice(&mut self, member: &str, message: &str) -> Result<Option<Delivery>> {
        let from = self.thread(member)?.to_owned();
        let to = self.thread("lead")?.to_owned();
        self.queue(
            &from,
            &to,
            "message",
            &json!({"kind":"plaintext","text":message}),
            &uuid()?,
        )?;
        self.next_delivery(&to)
    }
    fn path(&self, thread: &str) -> Result<&str> {
        if self.archive["nativeControl"]["rootThreadId"] == thread {
            Ok("/root")
        } else {
            text(
                &self.workers()[self.by_thread(thread)?]["native"],
                "agentPath",
            )
        }
    }
    fn root(&self) -> Value {
        let ctrl = &self.archive["nativeControl"];
        if ctrl.is_null() {
            Value::Null
        } else {
            json!({"sessionId":ctrl["sessionId"],"rootThreadId":ctrl["rootThreadId"]})
        }
    }
    fn snapshot(&self, thread: &str) -> Result<Value> {
        let ctrl = &self.archive["nativeControl"];
        let (agent, config) = if ctrl["rootThreadId"] == thread {
            (&ctrl["rootAgent"], &ctrl["rootConfigSnapshot"])
        } else {
            let n = &self.workers()[self.by_thread(thread)?]["native"];
            (&n["agent"], &n["configSnapshot"])
        };
        if agent.is_object() && self.attached.get(thread).is_some_and(|s| s.1) {
            Ok(json!({"kind":"loaded","agent":agent,"configSnapshot":config}))
        } else {
            let metadata = if agent.is_object() {
                object(&agent["metadata"])?.clone()
            } else {
                json!({"agentId":thread,"agentPath":self.path(thread)?,"agentNickname":null,"agentRole":null})
            };
            Ok(json!({"kind":"unloaded","metadata":metadata}))
        }
    }
    pub fn detach(&mut self, actor: &str) {
        let Ok(thread) = self.thread(actor).map(str::to_owned) else {
            return;
        };
        self.attached.remove(&thread);
        self.sending.remove(&thread);
        self.admitted.remove(&thread);
        for i in self.mailbox.recover(Some(&thread)) {
            self.archive["nativeControl"]["mailbox"][i as usize]["status"] = json!("uncertain");
        }
    }
    fn attach(&mut self, actor: &str, req: &Value) -> Result<Effect> {
        let lead = actor == "lead";
        let child = if lead {
            Value::Null
        } else {
            let n = &self.workers()[self.worker(actor)?]["native"];
            json!({"threadId":n["threadId"],"sessionId":n["sessionId"]})
        };
        let session_id = session(
            &json!({"action":"attach","lead":lead,"request":req,"root":self.root(),"child":child}),
        )?;
        let thread = text(&req["payload"], "threadId")?;
        if lead && self.archive["nativeControl"].is_null() {
            self.archive["nativeControl"] =
                json!({"sessionId":session_id,"rootThreadId":thread,"sequence":0,"mailbox":[]});
        }
        // A replacement connection must be detached by the host before reattaching.
        if !self.attached.contains_key(thread) {
            self.generation = self.generation.checked_add(1).ok_or(INVALID)?;
            self.attached
                .insert(thread.into(), (self.generation, false));
        }
        Ok(ready(json!({"sessionId":session_id})))
    }
    pub fn bind(&mut self, actor: &str, info: &Value) -> Result<Option<Delivery>> {
        let thread = self.thread(actor)?.to_owned();
        if !self.attached.contains_key(&thread) {
            return Err(CALLER.into());
        }
        let idx = if actor == "lead" {
            None
        } else {
            Some(self.worker(actor)?)
        };
        let (child, status) = if let Some(idx) = idx {
            let n = &self.workers()[idx]["native"];
            (json!({"agentPath":n["agentPath"]}), &n["status"])
        } else {
            (
                Value::Null,
                &self.archive["nativeControl"]["rootAgent"]["status"],
            )
        };
        let agent = session(
            &json!({"action":"bind","root":self.root(),"thread":thread,"info":info,"child":child,"status":status}),
        )?;
        if let Some(idx) = idx {
            let n = &mut self.archive["workers"][idx]["native"];
            n["agent"] = agent;
            n["configSnapshot"] = info["configSnapshot"].clone();
        } else {
            let ctrl = &mut self.archive["nativeControl"];
            ctrl["rootAgent"] = agent;
            ctrl["rootConfigSnapshot"] = info["configSnapshot"].clone();
        }
        self.attached.get_mut(&thread).unwrap().1 = true;
        self.next_delivery(&thread)
    }
    pub fn next_delivery(&mut self, thread: &str) -> Result<Option<Delivery>> {
        if self.sending.contains_key(thread) {
            return Ok(None);
        }
        let Some(&(generation, true)) = self.attached.get(thread) else {
            return Ok(None);
        };
        let indices = self.mailbox.queued(thread);
        if indices.is_empty() {
            return Ok(None);
        }
        let sequence = self.mailbox.handoff(thread, &indices)?;
        self.sending.insert(thread.to_owned(), sequence);
        let ctrl = &mut self.archive["nativeControl"];
        ctrl["sequence"] = json!(sequence);
        let mail: Vec<_> = indices
            .iter()
            .map(|&i| {
                let row = &mut ctrl["mailbox"][i as usize];
                row["sequence"] = json!(sequence);
                row["status"] = json!("uncertain");
                let mut wire =
                    json!({"id":row["id"],"author":row["author"],"recipient":row["recipient"]});
                let field = if row.get("communication").is_some() {
                    "communication"
                } else {
                    "message"
                };
                wire[field] = row[field].clone();
                wire
            })
            .collect();
        let params = json!({"version":1,"sessionId":ctrl["sessionId"],"threadId":thread,"sequence":sequence,"mailbox":mail});
        Ok(Some(Delivery {
            thread: thread.into(),
            params,
            sequence,
            generation,
            indices,
        }))
    }
    pub fn abandon(&mut self, delivery: &Delivery) {
        if self.sending.get(&delivery.thread) == Some(&delivery.sequence) {
            self.sending.remove(&delivery.thread);
        }
    }
    pub fn confirm(&mut self, delivery: &Delivery, ack: &Value) -> Result<()> {
        let connected = self.attached.get(&delivery.thread) == Some(&(delivery.generation, true))
            && self.sending.get(&delivery.thread) == Some(&delivery.sequence);
        self.mailbox.confirm(
            &delivery.thread,
            delivery.sequence,
            ack["acceptedSequence"].as_u64(),
            connected,
            &delivery.indices,
        )?;
        self.abandon(delivery);
        for &i in &delivery.indices {
            self.archive["nativeControl"]["mailbox"][i as usize]["status"] = json!("accepted");
        }
        Ok(())
    }
    fn record(&mut self, key: &str, digest: &str, result: Value) -> Value {
        let response = json!({"result":result});
        self.archive["operations"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key":key,"digest":digest,"result":response}));
        response
    }
    pub fn finish(&mut self, key: &str, result: Value) -> Result<Value> {
        let digest = self
            .pending
            .remove(key)
            .ok_or("math_team_native_operation_unknown")?;
        self.spawning.retain(|_, owner| owner != key);
        Ok(self.record(key, &digest, result))
    }
    pub fn fail(&mut self, key: &str) {
        self.pending.remove(key);
        self.spawning.retain(|_, owner| owner != key);
    }
    pub fn request(&mut self, actor: &str, req: &Value) -> Result<Effect> {
        turn_callback(req)?;
        let op = text(req, "operation")?;
        if op == "attach" {
            return self.attach(actor, req);
        }
        let thread = self.thread(actor)?.to_owned();
        let payload = &req["payload"];
        let lead = actor == "lead";
        let root = self.root();
        let read = session(
            &json!({"action":"request","expected":thread,"connected":self.attached.get(&thread).is_some_and(|s|s.1),"request":req,"root":root}),
        )? == "read";
        let key = format!("native:{}", text(req, "operationId")?);
        let digest = if read {
            String::new()
        } else {
            let digest = format!(
                "{:x}",
                Sha256::digest(canonical_json(&json!([
                    req["sessionId"],
                    thread,
                    op,
                    payload
                ])))
            );
            let receipt = self.archive["operations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["key"] == key);
            let replay = session(
                &json!({"action":"replay","digest":digest,"pending":self.pending.get(&key),"recorded":receipt.map(|r|&r["digest"])}),
            )?;
            if replay == "recorded" {
                return Ok(Effect::Ready(receipt.unwrap()["result"].clone()));
            }
            if replay == "pending" {
                return Ok(Effect::Pending);
            }
            digest
        };
        let mut lifecycle = None;
        let mut target_mail = None;
        let result = match op {
            "resolve" | "interrupt" | "send" => {
                let workers: Vec<_> = self
                    .workers()
                    .iter()
                    .filter_map(|w| w.get("native"))
                    .map(|n| json!({"threadId":n["threadId"],"agentPath":n["agentPath"]}))
                    .collect();
                let route = session(
                    &json!({"action":"route","request":req,"lead":lead,"root":root,"workers":workers}),
                )?;
                let target = text(&route, "threadId")?;
                if op == "resolve" {
                    route
                } else if op == "interrupt" {
                    lifecycle = Some((
                        "interrupt",
                        json!({"threadId":target,"snapshot":self.snapshot(target)?}),
                    ));
                    Value::Null
                } else if route["mode"] == "triggerTurn" {
                    let mut options = payload["startOptions"].clone();
                    if options.is_null() {
                        options = json!({});
                    }
                    object(&options)?;
                    lifecycle = Some((
                        "followup",
                        json!({"threadId":target,"author":self.path(&thread)?,"input":payload["input"],"startOptions":options}),
                    ));
                    Value::Null
                } else {
                    let snapshot = self.snapshot(target)?;
                    let metadata = if snapshot["kind"] == "loaded" {
                        object(&snapshot["agent"]["metadata"])?
                    } else {
                        &snapshot["metadata"]
                    };
                    let message = object(&payload["input"]["message"])?;
                    let id = uuid()?;
                    self.queue(&thread, target, "message", message, &id)?;
                    target_mail = Some(target.to_owned());
                    json!({"threadId":target,"metadata":metadata,"submissionId":id})
                }
            }
            "list" => {
                let prefix = if payload["pathPrefix"].is_null() {
                    None
                } else {
                    Some(text(payload, "pathPrefix")?)
                };
                let mut agents = Vec::new();
                let mut loaded = self
                    .attached
                    .iter()
                    .filter(|(_, (_, bound))| *bound)
                    .collect::<Vec<_>>();
                loaded.sort_by_key(|(_, s)| s.0);
                for (id, _) in loaded {
                    let path = self.path(id)?;
                    if prefix.is_none_or(|p| {
                        path == p
                            || path
                                .strip_prefix(p)
                                .is_some_and(|tail| tail.starts_with('/'))
                    }) {
                        agents.push(self.snapshot(id)?["agent"].clone());
                    }
                }
                json!({"agents":agents})
            }
            "childPaths" => {
                if payload["parent"] != thread {
                    return Err("math_team_native_parent_changed".into());
                }
                let mut paths = self
                    .workers()
                    .iter()
                    .filter(|w| w["native"]["parentThreadId"] == thread)
                    .map(|w| text(&w["native"], "agentPath"))
                    .collect::<Result<Vec<_>>>()?;
                paths.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
                json!({"paths":paths})
            }
            "recordUsage" | "releaseTurn" => json!({}),
            "spawn" => {
                if !lead {
                    return Err("math_team_lead_operation_required".into());
                }
                let workers: Vec<_> = self
                    .workers()
                    .iter()
                    .filter_map(|w| w.get("native"))
                    .collect();
                let decision = session(
                    &json!({"action":"spawn","request":req,"workers":workers,"digest":digest,"thread":uuid()?}),
                )?;
                if decision["action"] == "reuse" {
                    decision["response"].clone()
                } else {
                    let path = text(&decision["input"], "agentPath")?;
                    if self.spawning.contains_key(path) {
                        return Err("math_team_agent_exists".into());
                    }
                    self.spawning.insert(path.to_owned(), key.clone());
                    lifecycle = Some(("spawn", decision["input"].clone()));
                    Value::Null
                }
            }
            "ensureChildLoaded" => {
                if !lead || payload["parent"] != thread {
                    return Err("math_team_lead_operation_required".into());
                }
                let target = text(payload, "child")?;
                if self.workers()[self.by_thread(target)?]["native"]["parentThreadId"] != thread {
                    return Err("math_team_native_parent_changed".into());
                }
                lifecycle = Some(("load", json!({"threadId":target})));
                Value::Null
            }
            "admitTurn" => {
                if payload["threadId"] != thread {
                    return Err("math_team_native_turn_identity_changed".into());
                }
                let turn = text(payload, "turnId")?;
                if lead {
                    self.admitted
                        .insert(thread.clone(), (String::new(), turn.into()));
                    self.archive["nativeControl"]["rootAgent"]["status"] = json!("running");
                } else {
                    let idx = self.worker(actor)?;
                    let w = &self.workers()[idx];
                    let task = w["tasks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|t| t["status"] == "running" && t["cancelRequested"].is_null())
                        .and_then(|t| t["id"].as_str());
                    let admitted = task.map(|task| (task.to_owned(), turn.to_owned()));
                    if w["writerStopUnconfirmed"].is_object()
                        || task.is_none()
                        || self
                            .admitted
                            .get(&thread)
                            .is_some_and(|(old, prev)| Some(old.as_str()) == task && prev != turn)
                    {
                        return Err(format!("math_team_native_turn_not_dispatched:{turn}"));
                    }
                    self.admitted.insert(thread.clone(), admitted.unwrap());
                    let native = &mut self.archive["workers"][idx]["native"];
                    native["turnId"] = json!(turn);
                    native["status"] = json!("running");
                }
                json!({"admitted":true})
            }
            "turnFinished" => {
                let outcome = object(&payload["outcome"])?;
                if outcome.get("threadId").or_else(|| outcome.get("thread_id"))
                    != Some(&req["threadId"])
                {
                    return Err("math_team_native_turn_identity_changed".into());
                }
                if self.admitted.get(&thread).is_some_and(|(_, turn)| {
                    outcome.get("turnId").or_else(|| outcome.get("turn_id")) == Some(&json!(turn))
                }) {
                    self.admitted.remove(&thread);
                }
                if lead {
                    self.archive["nativeControl"]["rootAgent"]["status"] =
                        outcome["status"].clone();
                } else {
                    let idx = self.worker(actor)?;
                    let n = &self.workers()[idx]["native"];
                    let turn = outcome
                        .get("turnId")
                        .or_else(|| outcome.get("turn_id"))
                        .and_then(Value::as_str)
                        .filter(|t| !t.is_empty())
                        .ok_or(ID)?;
                    if !payload["completionMessage"].is_null() {
                        let m = object(&payload["completionMessage"])?;
                        let parent = text(payload, "parentThreadId")?;
                        if n["parentThreadId"] != parent {
                            return Err("math_team_native_parent_changed".into());
                        }
                        self.queue(&thread, parent, "communication", m, &uuid()?)?;
                        target_mail = Some(parent.to_owned());
                    }
                    let n = &mut self.archive["workers"][idx]["native"];
                    if n["turnId"].is_null() || n["turnId"] == turn {
                        n["lastOutcome"] = json!({"turnId":turn,"status":outcome["status"]});
                        n["status"] = outcome["status"].clone();
                        if n["agent"].is_object() {
                            n["agent"]["status"] = outcome["status"].clone();
                        }
                    }
                }
                json!({})
            }
            "configUpdate" => {
                if !lead {
                    return Err("math_team_lead_operation_required".into());
                }
                lifecycle = Some((
                    "configUpdate",
                    json!({"serviceTier":payload["serviceTier"]}),
                ));
                Value::Null
            }
            _ => return Err(format!("math_team_native_operation_unknown:{op}")),
        };
        if let Some((action, input)) = lifecycle {
            self.pending.insert(key.clone(), digest);
            return Ok(Effect::Lifecycle { key, action, input });
        }
        let response = if read {
            json!({"result":result})
        } else {
            self.record(&key, &digest, result)
        };
        if let Some(target) = target_mail
            && let Some(delivery) = self.next_delivery(&target)?
        {
            return Ok(Effect::Deliver { response, delivery });
        }
        Ok(Effect::Ready(response))
    }
    fn queue(
        &mut self,
        caller: &str,
        target: &str,
        field: &str,
        msg: &Value,
        id: &str,
    ) -> Result<()> {
        let mut item = json!({"id":id,"threadId":target,"author":self.path(caller)?,"recipient":self.path(target)?,"status":"queued"});
        item[field] = msg.clone();
        if field == "message" {
            item["sentAt"] = json!(chrono::Utc::now().timestamp_millis());
            if self.archive["nativeControl"]["rootThreadId"] != caller
                && let Some(task) = self.workers()[self.by_thread(caller)?]["tasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|t| t["status"] == "running")
            {
                item["originTaskId"] = task["id"].clone();
            }
        }
        self.archive["nativeControl"]["mailbox"]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(item);
        self.mailbox.queue(target.into());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn archive() -> Value {
        json!({"schema":"theorem-os.agent-team.v1","operations":[],"workers":[{"id":"worker",
            "tasks":[{"id":"task-1","status":"running"}],
            "native":{"agentPath":"/root/worker","threadId":"child-thread","sessionId":"root-thread","parentThreadId":"root-thread"}}]})
    }
    fn request(op: &str, id: &str, thread: &str, payload: Value) -> Value {
        json!({"version":1,"threadId":thread,"sessionId":"root-thread","operationId":id,"operation":op,"payload":payload})
    }
    fn bind(state: &mut TeamState, actor: &str, thread: &str, path: &str) -> Option<Delivery> {
        let req = request(
            "attach",
            "attach",
            thread,
            json!({"sessionId":"root-thread","threadId":thread}),
        );
        state.request(actor, &req).unwrap();
        state.bind(actor,&json!({"sessionId":"root-thread","agent":{"threadId":thread,"metadata":{"agentPath":path}},
            "configSnapshot":{"cwd":"/example"}})).unwrap()
    }
    fn queued_msg(id: &str) -> Value {
        request(
            "send",
            id,
            "root-thread",
            json!({"caller":"root-thread","target":{"reference":"/root/worker"},
            "input":{"kind":"message","mode":"queueOnly","message":{"kind":"encrypted","text":id}}}),
        )
    }
    #[test]
    fn ordered_handoff_and_crash_replay() {
        let mut state = TeamState::new(archive()).unwrap();
        bind(&mut state, "lead", "root-thread", "/root");
        bind(&mut state, "worker", "child-thread", "/root/worker");
        let first = queued_msg("one");
        let Effect::Deliver { response, delivery } = state.request("lead", &first).unwrap() else {
            panic!()
        };
        assert_eq!(
            delivery.params["mailbox"][0]["message"]["kind"],
            "encrypted"
        );
        assert_eq!(delivery.params["mailbox"][0]["author"], "/root");
        assert_eq!(
            state.archive["nativeControl"]["mailbox"][0]["status"],
            "uncertain"
        );
        let Effect::Ready(second) = state.request("lead", &queued_msg("two")).unwrap() else {
            panic!()
        };
        assert!(state.next_delivery("child-thread").unwrap().is_none());
        assert!(
            state
                .confirm(&delivery, &json!({"acceptedSequence":999}))
                .is_err()
        );
        state
            .confirm(&delivery, &json!({"acceptedSequence":1}))
            .unwrap();
        assert_eq!(
            state.archive["nativeControl"]["mailbox"][0]["status"],
            "accepted"
        );
        let mut recovered = TeamState::new(state.archive.clone()).unwrap();
        bind(&mut recovered, "lead", "root-thread", "/root");
        let replay = bind(&mut recovered, "worker", "child-thread", "/root/worker").unwrap();
        assert_eq!(replay.params["mailbox"].as_array().unwrap().len(), 1);
        assert_eq!(
            replay.params["mailbox"][0]["id"],
            second["result"]["submissionId"]
        );
        assert_eq!(replay.params["sequence"], 2);
        let Effect::Ready(ack) = recovered.request("lead", &first).unwrap() else {
            panic!()
        };
        assert_eq!(ack, response);
        assert_eq!(
            recovered.archive["nativeControl"]["mailbox"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let mut changed = first;
        changed["payload"]["input"]["message"]["text"] = json!("changed");
        assert_eq!(
            recovered.request("lead", &changed).unwrap_err(),
            "math_team_call_changed"
        );
        recovered.detach("worker");
        assert!(bind(&mut recovered, "worker", "child-thread", "/root/worker").is_none());
        assert!(
            recovered
                .confirm(&replay, &json!({"acceptedSequence":2}))
                .is_err()
        );
        assert_eq!(
            recovered.archive["nativeControl"]["mailbox"][1]["status"],
            "uncertain"
        );
    }
    #[test]
    fn caller_and_turn_binding() {
        let mut state = TeamState::new(archive()).unwrap();
        bind(&mut state, "lead", "root-thread", "/root");
        let attach = request(
            "attach",
            "member",
            "child-thread",
            json!({"sessionId":"root-thread","threadId":"child-thread"}),
        );
        state.request("worker", &attach).unwrap();
        let admit = request(
            "admitTurn",
            "admit",
            "child-thread",
            json!({"threadId":"child-thread","turnId":"turn"}),
        );
        assert_eq!(state.request("worker", &admit).unwrap_err(), CALLER);
        bind(&mut state, "worker", "child-thread", "/root/worker");
        assert_eq!(state.request("lead", &admit).unwrap_err(), CALLER);
        let Effect::Ready(admitted) = state.request("worker", &admit).unwrap() else {
            panic!()
        };
        assert_eq!(admitted["result"]["admitted"], true);
        let mut other = admit;
        other["operationId"] = json!("another");
        other["payload"]["turnId"] = json!("unexpected");
        assert!(
            state
                .request("worker", &other)
                .unwrap_err()
                .contains("turn_not_dispatched")
        );
        let finish = request(
            "turnFinished",
            "done",
            "child-thread",
            json!({"parentThreadId":"root-thread","outcome":{"threadId":"child-thread","turnId":"turn","status":{"completed":"notes"}},"completionMessage":{"completed":"notes"}}),
        );
        let Effect::Deliver { delivery, .. } = state.request("worker", &finish).unwrap() else {
            panic!()
        };
        assert_eq!(delivery.thread, "root-thread");
        assert_eq!(
            delivery.params["mailbox"][0]["communication"],
            json!({"completed":"notes"})
        );
        let Effect::Ready(ack) = state
            .request(
                "worker",
                &request(
                    "releaseTurn",
                    "released",
                    "child-thread",
                    json!({"turnId":"turn"}),
                ),
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(ack, json!({"result":{}}));
    }
    #[test]
    fn lists_loaded_members_and_reserves_a_spawn_path_before_launch() {
        let mut state = TeamState::new(archive()).unwrap();
        bind(&mut state, "lead", "root-thread", "/root");
        let Effect::Ready(list) = state
            .request("lead", &request("list", "list", "root-thread", json!({})))
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(list["result"]["agents"].as_array().unwrap().len(), 1);
        let Effect::Ready(children) = state
            .request(
                "lead",
                &request(
                    "childPaths",
                    "children",
                    "root-thread",
                    json!({"parent":"root-thread"}),
                ),
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(children["result"]["paths"], json!(["/root/worker"]));
        let Effect::Ready(resolved) = state
            .request(
                "lead",
                &request(
                    "resolve",
                    "resolve",
                    "root-thread",
                    json!({"target":{"kind":"reference","reference":"/root/worker"}}),
                ),
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(resolved["result"]["threadId"], "child-thread");
        let payload = json!({"source":{"subagent":{"thread_spawn":{"agent_path":"/root/reviewer","parent_thread_id":"root-thread"}}},"bootstrap":{},"input":{"kind":"message","mode":"triggerTurn","message":{"kind":"plaintext","text":"review"}}});
        let spawn = request("spawn", "new-child", "root-thread", payload.clone());
        let Effect::Lifecycle { key, action, input } = state.request("lead", &spawn).unwrap()
        else {
            panic!()
        };
        assert_eq!(action, "spawn");
        assert_eq!(input["agentPath"], "/root/reviewer");
        assert_eq!(input["bootstrap"]["threadId"], input["threadId"]);
        let collision = request("spawn", "another-child", "root-thread", payload);
        assert_eq!(
            state.request("lead", &collision).unwrap_err(),
            "math_team_agent_exists"
        );
        assert!(matches!(state.request("lead", &spawn), Ok(Effect::Pending)));
        state.fail(&key);
        assert!(matches!(
            state.request("lead", &collision),
            Ok(Effect::Lifecycle {
                action: "spawn",
                ..
            })
        ));
    }
    #[test]
    fn lifecycle_pending_and_recorded_response() {
        let mut state = TeamState::new(archive()).unwrap();
        bind(&mut state, "lead", "root-thread", "/root");
        let req = request(
            "ensureChildLoaded",
            "load",
            "root-thread",
            json!({"parent":"root-thread","child":"child-thread"}),
        );
        let Effect::Lifecycle { key, action, input } = state.request("lead", &req).unwrap() else {
            panic!()
        };
        assert_eq!(action, "load");
        assert_eq!(input["threadId"], "child-thread");
        assert!(matches!(state.request("lead", &req), Ok(Effect::Pending)));
        state.finish(&key, json!({})).unwrap();
        let Effect::Ready(reply) = state.request("lead", &req).unwrap() else {
            panic!()
        };
        assert_eq!(reply, json!({"result":{}}));
    }
}
