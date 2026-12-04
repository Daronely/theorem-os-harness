//! Durable AgentControl mailbox ownership and session bindings. The host saves the
//! updated archive before transport handoff, then reports the acknowledgment.
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;
const INVALID_MESSAGE: &str = "math_native_agent_control_invalid_message";

pub fn turn_callback(params: &Value) -> Result<Option<&str>> {
    let required = ["sessionId", "threadId", "operation", "operationId"];
    if params["version"].as_f64() != Some(1.0)
        || !params["payload"].is_object()
        || required
            .iter()
            .any(|key| params[key].as_str().is_none_or(str::is_empty))
    {
        return Err(INVALID_MESSAGE.into());
    }
    let payload = &params["payload"];
    let turn = match params["operation"].as_str() {
        Some("admitTurn" | "releaseTurn") => &payload["turnId"],
        Some("turnFinished") => {
            let outcome = &payload["outcome"];
            if !outcome.is_object() {
                return Err(INVALID_MESSAGE.into());
            }
            if outcome["turnId"].is_null() {
                &payload["turnId"]
            } else {
                &outcome["turnId"]
            }
        }
        _ => return Ok(None),
    };
    Ok(turn.as_str())
}

/// A terminal notification alone cannot authorize freezing a writer's proof.
#[derive(Default)]
pub struct TurnHandoff {
    admitted: bool,
    reported: bool,
    released: bool,
}

impl TurnHandoff {
    pub fn acknowledge(&mut self, operation: &str, reply: &Value) -> Result<()> {
        match operation {
            "admitTurn" => {
                if !reply["result"].is_object() {
                    return Err(INVALID_MESSAGE.into());
                }
                self.admitted = reply["result"]["admitted"] == true;
            }
            "turnFinished" => self.reported = true,
            "releaseTurn" => self.released = true,
            _ => return Err(INVALID_MESSAGE.into()),
        }
        Ok(())
    }

    pub fn ready(&self, interrupted: bool) -> bool {
        (interrupted || self.reported) && (!self.admitted || self.released)
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum MailStatus {
    Queued,
    Uncertain,
    Accepted,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mail {
    thread_id: String,
    status: MailStatus,
    sequence: Option<u64>,
}

pub struct Mailbox {
    sequence: u64,
    entries: Vec<Mail>,
    by_thread: HashMap<String, Vec<u32>>,
}
impl Mailbox {
    pub fn new(sequence: u64, entries: Vec<Mail>) -> Self {
        let mut by_thread = HashMap::<_, Vec<_>>::new();
        for (index, mail) in entries.iter().enumerate() {
            by_thread
                .entry(mail.thread_id.clone())
                .or_default()
                .push(index as u32);
        }
        Self {
            sequence,
            entries,
            by_thread,
        }
    }
    pub fn queue(&mut self, thread: String) {
        let index = self.entries.len() as u32;
        self.by_thread
            .entry(thread.clone())
            .or_default()
            .push(index);
        self.entries.push(Mail {
            thread_id: thread,
            status: MailStatus::Queued,
            sequence: None,
        });
    }
    pub fn recover(&mut self, thread: Option<&str>) -> Vec<u32> {
        self.entries
            .iter_mut()
            .enumerate()
            .filter_map(|(index, mail)| {
                if mail.status == MailStatus::Accepted && thread.is_none_or(|t| t == mail.thread_id)
                {
                    mail.status = MailStatus::Uncertain;
                    Some(index as u32)
                } else {
                    None
                }
            })
            .collect()
    }
    pub fn queued(&self, thread: &str) -> Vec<u32> {
        self.by_thread
            .get(thread)
            .into_iter()
            .flatten()
            .copied()
            .filter(|i| self.entries[*i as usize].status == MailStatus::Queued)
            .collect()
    }
    pub fn handoff(&mut self, thread: &str, indices: &[u32]) -> Result<u64> {
        if !indices.iter().all(|i| {
            self.entries
                .get(*i as usize)
                .is_some_and(|m| m.thread_id == thread && m.status == MailStatus::Queued)
        }) {
            return Err("math_team_native_mailbox_handoff_changed".into());
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .filter(|s| *s < 1 << 53)
            .ok_or("math_team_native_mailbox_sequence_invalid")?;
        for i in indices {
            let mail = &mut self.entries[*i as usize];
            mail.status = MailStatus::Uncertain;
            mail.sequence = Some(self.sequence);
        }
        Ok(self.sequence)
    }
    pub fn confirm(
        &mut self,
        thread: &str,
        sequence: u64,
        ack: Option<u64>,
        connected: bool,
        indices: &[u32],
    ) -> Result<()> {
        if Some(sequence) != ack {
            return Err("math_team_native_mailbox_ack_changed".into());
        }
        if !connected {
            return Err("math_team_native_runtime_unloaded".into());
        }
        if !indices.iter().all(|i| {
            self.entries.get(*i as usize).is_some_and(|m| {
                m.thread_id == thread
                    && m.sequence == Some(sequence)
                    && m.status == MailStatus::Uncertain
            })
        }) {
            return Err("math_team_native_mailbox_ack_changed".into());
        }
        for i in indices {
            self.entries[*i as usize].status = MailStatus::Accepted;
        }
        Ok(())
    }
}

fn text<'a>(obj: &'a Value, key: &str) -> Result<&'a str> {
    obj[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "math_team_native_identity_required".into())
}

/// Resolve an addressed native operation before dispatching any effect.
fn route(event: &Value) -> Result<Value> {
    let request = &event["request"];
    let operation = text(request, "operation")?;
    let lead = event["lead"] == true;
    if operation == "interrupt" && !lead {
        return Err("math_team_lead_operation_required".into());
    }
    let payload = &request["payload"];
    let address = &payload["target"];
    if !address.is_object() {
        return Err("math_team_native_object_required".into());
    }
    let reference = text(
        address,
        if address["kind"] == "id" {
            "threadId"
        } else {
            "reference"
        },
    )?;
    let root = text(&event["root"], "rootThreadId")?;
    let target = if reference == root || reference == "/root" {
        root
    } else {
        event["workers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|entry| entry["threadId"] == reference || entry["agentPath"] == reference)
            .and_then(|entry| entry["threadId"].as_str())
            .ok_or("math_team_native_reference_unknown")?
    };
    let caller = text(request, "threadId")?;
    match operation {
        "resolve" => Ok(json!({"threadId":target})),
        "interrupt" if target == caller || target == root => {
            Err("math_team_native_interrupt_root_or_self".into())
        }
        "interrupt" => Ok(json!({"threadId":target})),
        "send" => {
            let input = &payload["input"];
            if !input.is_object() {
                return Err("math_team_native_object_required".into());
            }
            if input["kind"] != "message" {
                return Err("math_team_native_message_required".into());
            }
            if target == caller {
                return Err("math_team_message_self_addressed".into());
            }
            let mode = match input["mode"].as_str() {
                Some("queueOnly") => "queueOnly",
                Some("triggerTurn") if !lead => {
                    return Err("math_team_lead_operation_required".into());
                }
                Some("triggerTurn") if target == root => {
                    return Err("math_team_native_followup_root".into());
                }
                Some("triggerTurn") => "triggerTurn",
                _ => return Err("math_team_native_message_mode_invalid".into()),
            };
            Ok(json!({"threadId":target,"mode":mode}))
        }
        _ => Err("math_team_native_operation_invalid".into()),
    }
}

/// Replaying an already-started child must return its original native thread and
/// submission. A partially recorded start cannot authorize a second writer.
fn open_child(event: &Value) -> Result<Value> {
    let request = &event["request"];
    let payload = &request["payload"];
    let source = &payload["source"]["subagent"]["thread_spawn"];
    let o = |v: &Value| {
        if v.is_object() {
            Ok(())
        } else {
            Err("math_team_native_object_required".to_owned())
        }
    };
    o(source)?;
    let path = text(source, "agent_path")?;
    let leaf = path.strip_prefix("/root/").unwrap_or_default();
    if leaf.is_empty() || leaf.contains('/') || source["parent_thread_id"] != request["threadId"] {
        return Err("math_team_native_flat_team_required".into());
    }
    if let Some(saved) = event["workers"]
        .as_array()
        .and_then(|rows| rows.iter().find(|r| r["agentPath"] == path))
    {
        if saved["spawnOperationId"] != request["operationId"] {
            return Err("math_team_agent_exists".into());
        }
        if saved["spawnRequestDigest"] != event["digest"] {
            return Err("math_team_call_changed".into());
        }
        if !saved["agent"].is_object()
            || !saved["configSnapshot"].is_object()
            || saved["submissionId"].as_str().is_none_or(str::is_empty)
        {
            return Err("math_team_native_spawn_unconfirmed".into());
        }
        return Ok(
            json!({"action":"reuse","response":{"agent":saved["agent"],"configSnapshot":saved["configSnapshot"],"submissionId":saved["submissionId"]}}),
        );
    }
    let input = &payload["input"];
    let mut bootstrap = payload["bootstrap"].clone();
    o(input)?;
    o(&bootstrap)?;
    if input["kind"] != "message" {
        return Err("math_team_native_assignment_message_required".into());
    }
    o(&input["message"])?;
    if !matches!(
        input["message"]["kind"].as_str(),
        Some("plaintext" | "encrypted")
    ) {
        return Err("math_team_native_assignment_message_required".into());
    }
    let message = text(&input["message"], "text")?;
    let options = if payload["startOptions"].is_null() {
        json!({})
    } else {
        payload["startOptions"].clone()
    };
    o(&options)?;
    bootstrap["threadId"] = event["thread"].clone();
    Ok(
        json!({"action":"start","input":{"sessionId":request["sessionId"],"threadId":event["thread"],"agentPath":path,
        "parentThreadId":request["threadId"],"operationId":request["operationId"],"requestDigest":event["digest"],
        "bootstrap":bootstrap,"initialInput":{"author":"/root","input":input,"startOptions":options},"message":message}}),
    )
}

/// Verify immutable identities before saving any new root/child binding.
pub fn session(event: &Value) -> Result<Value> {
    let root = &event["root"];
    let child = &event["child"];
    match event["action"].as_str() {
        Some("spawn") => open_child(event),
        Some("route") => route(event),
        Some("attach") => {
            let request = &event["request"];
            let payload = &request["payload"];
            let thread = text(payload, "threadId")?;
            let session = text(payload, "sessionId")?;
            if request["threadId"] != thread || request["sessionId"] != session {
                return Err("math_team_native_attach_identity_changed".into());
            }
            if event["lead"] == true {
                if thread != session
                    || (!root.is_null()
                        && (root["sessionId"] != session || root["rootThreadId"] != thread))
                {
                    return Err("math_team_native_tree_changed".into());
                }
                Ok(json!(session))
            } else if child["threadId"] == thread
                && (child["sessionId"] == session || session == thread)
            {
                Ok(json!(text(child, "sessionId")?))
            } else {
                Err("math_team_native_attach_identity_changed".into())
            }
        }
        Some("bind") => {
            let info = &event["info"];
            let agent = &info["agent"];
            if !agent.is_object() {
                return Err("math_team_native_object_required".into());
            }
            let thread = text(agent, "threadId")?;
            if root.is_null() || event["thread"] != thread || info["sessionId"] != root["sessionId"]
            {
                return Err("math_team_native_start_identity_changed".into());
            }
            if !info["configSnapshot"].is_object() {
                return Err("math_team_native_object_required".into());
            }
            let mut chosen = agent.clone();
            if root["rootThreadId"] != thread {
                if !agent["metadata"].is_object() {
                    return Err("math_team_native_object_required".into());
                }
                if agent["metadata"]["agentPath"] != child["agentPath"] {
                    return Err("math_team_native_start_path_changed".into());
                }
            }
            if !event["status"].is_null() {
                chosen["status"] = event["status"].clone();
            }
            Ok(chosen)
        }
        Some("request") => {
            let req = &event["request"];
            if event["expected"].is_null()
                || req["threadId"] != event["expected"]
                || req["sessionId"] != root["sessionId"]
                || event["connected"] != true
                || req["payload"]
                    .get("caller")
                    .is_some_and(|v| v != &event["expected"])
            {
                return Err("math_team_native_caller_changed".into());
            }
            Ok(json!(if matches!(
                req["operation"].as_str(),
                Some("resolve" | "list" | "childPaths" | "recordUsage" | "releaseTurn")
            ) {
                "read"
            } else {
                "mutation"
            }))
        }
        Some("replay") => {
            for key in ["pending", "recorded"] {
                if let Some(prior) = event[key].as_str() {
                    if prior != event["digest"] {
                        return Err("math_team_call_changed".into());
                    }
                    return Ok(json!(key));
                }
            }
            Ok(json!("execute"))
        }
        _ => Err("math_team_native_operation_invalid".into()),
    }
}
