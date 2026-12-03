use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_solver::team_control::{self, Mailbox, TurnHandoff};

#[napi]
pub fn team_turn_callback(params: Value) -> Result<Option<String>> {
    team_control::turn_callback(&params)
        .map(|turn| turn.map(str::to_owned))
        .map_err(Error::from_reason)
}

#[napi]
pub struct TeamTurnHandoff(TurnHandoff);

#[napi]
impl TeamTurnHandoff {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self(TurnHandoff::default())
    }

    #[napi]
    pub fn acknowledge(&mut self, operation: String, reply: Value) -> Result<()> {
        self.0
            .acknowledge(&operation, &reply)
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn ready(&self, interrupted: bool) -> bool {
        self.0.ready(interrupted)
    }
}

#[napi]
pub struct TeamMailbox(Mailbox);
#[napi]
impl TeamMailbox {
    #[napi(constructor)]
    pub fn new(sequence: f64, entries: Value) -> Result<Self> {
        Ok(Self(Mailbox::new(
            sequence as u64,
            serde_json::from_value(entries).map_err(|e| Error::from_reason(e.to_string()))?,
        )))
    }
    #[napi]
    pub fn queue(&mut self, thread: String) {
        self.0.queue(thread)
    }
    #[napi]
    pub fn recover(&mut self, thread: Option<String>) -> Vec<u32> {
        self.0.recover(thread.as_deref())
    }
    #[napi]
    pub fn queued(&self, thread: String) -> Vec<u32> {
        self.0.queued(&thread)
    }
    #[napi]
    pub fn handoff(&mut self, thread: String, indices: Vec<u32>) -> Result<f64> {
        self.0
            .handoff(&thread, &indices)
            .map(|s| s as f64)
            .map_err(Error::from_reason)
    }
    #[napi]
    pub fn confirm(
        &mut self,
        thread: String,
        sequence: f64,
        ack: Value,
        connected: bool,
        indices: Vec<u32>,
    ) -> Result<()> {
        self.0
            .confirm(
                &thread,
                sequence as u64,
                ack.as_f64().filter(|n| *n == sequence).map(|n| n as u64),
                connected,
                &indices,
            )
            .map_err(Error::from_reason)
    }
}

#[napi]
pub fn team_session_binding(event: Value) -> Result<Value> {
    theoremos_solver::team_control::session(&event).map_err(Error::from_reason)
}
