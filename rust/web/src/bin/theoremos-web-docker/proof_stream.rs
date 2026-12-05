//! Validate live frames and journal receipts before passing them to the run store.
use super::{Result, proof_action, proof_message, proof_observation, send};
use serde_json::{Value, json};
use std::collections::HashMap;
use theoremos_library::knowledge::archive::Archive;

pub(super) struct Stream<'a> {
    pub id: &'a str,
    sources: HashMap<String, String>,
    sequence: u64,
    round: u64,
    latest_artifact: String,
    pub result: bool,
    pub worker_error: bool,
}

impl<'a> Stream<'a> {
    pub fn new(id: &'a str) -> Self {
        Self {
            id,
            sources: HashMap::new(),
            sequence: 0,
            round: 0,
            latest_artifact: String::new(),
            result: false,
            worker_error: false,
        }
    }

    fn decode(&mut self, mut value: Value, standalone: bool) -> Option<Value> {
        let fields = value.as_object()?.len();
        match value["type"].as_str()? {
            "observation"
                if fields
                    == if value.get("sourceBlobs").is_some() {
                        3
                    } else {
                        2
                    } =>
            {
                let frame = value["observation"].take();
                let supplied = value.get("sourceBlobs");
                let mut fresh = HashMap::new();
                let sources = if standalone {
                    &mut fresh
                } else {
                    &mut self.sources
                };
                let observation = proof_observation::read(frame, supplied, self.id, sources)?;
                Some(json!({"type":"observation","observation":observation}))
            }
            "catalog" if fields == 2 => {
                let catalog = Archive::validate_inline(value["catalog"].take()).ok()?;
                Some(json!({"type":"catalog","catalog":catalog}))
            }
            "action" if fields == 2 && proof_action::valid(&value["action"]) => Some(value),
            _ if proof_message::valid(&value) => Some(value),
            _ => None,
        }
    }

    pub fn read(&mut self, value: Value, standalone: bool) -> Result<Option<bool>> {
        let Some(message) = self.decode(value, standalone) else {
            return Ok(None);
        };
        self.forward(&message)?;
        Ok(match message["event"].as_str() {
            Some("plan_approval_wait_started") if message["type"] == "progress" => Some(true),
            Some("plan_approval_wait_ended") if message["type"] == "progress" => Some(false),
            _ => None,
        })
    }

    fn forward(&mut self, message: &Value) -> Result<()> {
        match message["type"].as_str().unwrap() {
            "result" => self.result = true,
            "error" => self.worker_error = true,
            "library_restart" => {
                let round = message["round"].as_f64().unwrap() as u64;
                if round <= self.round {
                    return Ok(());
                }
                self.round = round;
            }
            "observation" => {
                let sequence = message["observation"]["sequence"].as_f64().unwrap() as u64;
                if sequence <= self.sequence {
                    return Ok(());
                }
                self.sequence = sequence;
            }
            "artifact" => {
                let at = message["artifact"]["capturedAt"].as_str().unwrap();
                if at <= self.latest_artifact.as_str() {
                    return Ok(());
                }
                self.latest_artifact = at.into();
            }
            _ => {}
        }
        send(&json!({"kind":"message","value":message}))
    }

    pub fn decode_capture(&mut self, mut receipt: Value) -> Option<Value> {
        if receipt["id"] != "capture" || receipt["status"] != "captured" {
            return None;
        }
        let mut captured = json!({"id":"capture","status":"captured"});
        let fields = receipt.as_object_mut()?;
        if let Some(frame) = fields.shift_remove("observation") {
            let mut message = json!({"type":"observation","observation":frame});
            if let Some(blobs) = fields.shift_remove("sourceBlobs") {
                message["sourceBlobs"] = blobs;
            }
            captured["observation"] = self.decode(message, true)?["observation"].take();
        }
        if let Some(mut transition) = fields.shift_remove("libraryRestart") {
            let fields = transition.as_object_mut()?;
            if fields.contains_key("type") {
                return None;
            }
            fields.insert("type".into(), "library_restart".into());
            if !proof_message::valid(&transition)
                || transition["solverRunId"] != captured["observation"]["solverRunId"]
            {
                return None;
            }
            transition.as_object_mut()?.shift_remove("type");
            captured["libraryRestart"] = transition;
        }
        if let Some(catalog) = fields.shift_remove("catalog") {
            captured["catalog"] = Archive::validate_inline(catalog).ok()?;
        }
        Some(captured)
    }

    pub fn capture(&mut self, receipt: Value) -> Result<()> {
        if let Some(mut receipt) = self.decode_capture(receipt) {
            let fields = receipt.as_object_mut().unwrap();
            if let Some(mut transition) = fields.shift_remove("libraryRestart") {
                transition["type"] = "library_restart".into();
                self.forward(&transition)?;
            }
            if let Some(observation) = fields.shift_remove("observation") {
                self.forward(&json!({"type":"observation","observation":observation}))?;
            }
            if let Some(catalog) = fields.shift_remove("catalog") {
                self.forward(&json!({"type":"catalog","catalog":catalog}))?;
            }
        }
        Ok(())
    }
}
