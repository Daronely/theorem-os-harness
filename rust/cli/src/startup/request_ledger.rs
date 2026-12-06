//! Synchronous admission and settlement against the existing run checkpoint.
use super::{Lease, Path, Result, Value, direct, json, uuid, write};
use std::cell::RefCell;

const ACCOUNT: &str = "requestUsageAccounting";
const MAX_TOKENS: u64 = 9_007_199_254_740_991;

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

pub(super) fn initialize(state: &mut Value) {
    if state[ACCOUNT].is_null() {
        let turns = &state["usageAccounting"];
        let incomplete = turns["incomplete"] == true
            || turns["pending"] == true
            || count(&turns["startedTurns"]) > count(&turns["reportedTurns"]);
        if let Some(total) = direct::total(&state["usage"]) {
            state["usage"]["totalTokens"] = total.into();
        }
        state[ACCOUNT] = json!({
            "startedRequests": 0, "reportedRequests": 0, "pendingRequests": 0,
            "incomplete": incomplete,
        });
    } else if count(&state[ACCOUNT]["pendingRequests"]) != 0 {
        if let Some(receipts) = state[ACCOUNT]["receipts"].as_array_mut() {
            for receipt in receipts.iter_mut().filter(|r| r["status"] == "pending") {
                receipt["status"] = "missing".into();
                receipt["outcome"] = "interrupted".into();
                receipt["missingReason"] = "resumed-without-receipt".into();
                receipt["settledAt"] = direct::millis().into();
            }
        }
        state[ACCOUNT]["pendingRequests"] = 0.into();
        state[ACCOUNT]["incomplete"] = true.into();
    }
}

pub(crate) struct Ledger<'a> {
    pub state: RefCell<&'a mut Value>,
    file: &'a Path,
    lease: &'a Lease,
    session_id: String,
    failure: RefCell<Option<String>>,
    missing: RefCell<bool>,
}

impl<'a> Ledger<'a> {
    pub fn new(state: &'a mut Value, file: &'a Path, lease: &'a Lease) -> Result<Self> {
        Ok(Self {
            state: RefCell::new(state),
            file,
            lease,
            session_id: uuid()?,
            failure: RefCell::new(None),
            missing: RefCell::new(false),
        })
    }

    pub fn save(&self, state: &Value) -> Result<()> {
        write(self.file, state, 0o600, self.lease)
    }

    pub fn check(&self) -> Result<bool> {
        match self.failure.borrow().as_ref() {
            Some(error) => Err(error.clone().into()),
            None => Ok(*self.missing.borrow()),
        }
    }

    pub(super) fn begin<'b>(
        &'b self,
        thread: Option<&str>,
    ) -> std::result::Result<Attempt<'b, 'a>, &'static str> {
        if self.failure.borrow().is_some() {
            return Err("math_request_checkpoint_failed");
        }
        let mut state = self.state.borrow_mut();
        if state["usageAccounting"]["pending"] != true {
            return Err("math_model_request_stopped");
        }
        match state["tokenBudget"]["reason"].as_str() {
            Some("math_total_token_limit") => return Err("math_total_token_limit"),
            Some("math_model_usage_unavailable") => return Err("math_model_usage_unavailable"),
            _ => {}
        }
        let request_id = uuid().map_err(|_| "math_request_checkpoint_failed")?;
        let mut receipt = json!({
            "requestId": request_id, "runId":state["runId"], "sessionId":self.session_id,
            "source":"responses-relay", "startedAt":direct::millis(), "status":"pending",
        });
        if let Some(thread) = thread {
            receipt["threadId"] = thread.into();
        }
        let accounting = &mut state[ACCOUNT];
        if accounting["receipts"].is_null() {
            accounting["receipts"] = json!([]);
        }
        let receipts = accounting["receipts"].as_array_mut().unwrap();
        let index = receipts.len();
        receipts.push(receipt);
        accounting["startedRequests"] = (count(&accounting["startedRequests"]) + 1).into();
        accounting["pendingRequests"] = (count(&accounting["pendingRequests"]) + 1).into();
        direct::refresh_budget(&mut state);
        if let Err(error) = self.save(&state) {
            self.failure.replace(Some(error.to_string()));
            return Err("math_request_checkpoint_failed");
        }
        Ok(Attempt {
            ledger: self,
            index,
            settled: false,
        })
    }

    fn settle(&self, index: usize, outcome: Value) {
        let mut state = self.state.borrow_mut();
        let mut valid = false;
        if let Some(fields) = outcome["usage"].as_object() {
            let mut merged = state["usage"].as_object().cloned().unwrap_or_default();
            valid = fields.iter().all(|(key, value)| {
                let previous = merged.get(key).map_or(Some(0), Value::as_u64);
                match previous.zip(value.as_u64()) {
                    Some((previous, value)) if previous <= MAX_TOKENS.saturating_sub(value) => {
                        merged.insert(key.clone(), (previous + value).into());
                        true
                    }
                    _ => false,
                }
            });
            if valid {
                state["usage"] = Value::Object(merged);
            }
        }
        let accounting = &mut state[ACCOUNT];
        let complete = outcome["complete"] == true && valid;
        if complete {
            accounting["reportedRequests"] = (count(&accounting["reportedRequests"]) + 1).into();
        } else {
            accounting["incomplete"] = true.into();
            self.missing.replace(true);
        }
        accounting["pendingRequests"] = (count(&accounting["pendingRequests"]) - 1).into();
        let receipt = &mut accounting["receipts"][index];
        receipt["settledAt"] = direct::millis().into();
        receipt["outcome"] = outcome["outcome"].clone();
        receipt["status"] = if complete { "reported" } else { "missing" }.into();
        for key in ["usage", "providerRequestId"] {
            if let Some(value) = outcome.get(key) {
                receipt[key] = value.clone();
            }
        }
        if !complete {
            receipt["missingReason"] = outcome["missingReason"]
                .as_str()
                .unwrap_or("provider-usage-invalid")
                .into();
        }
        direct::refresh_budget(&mut state);
        if let Err(error) = self.save(&state) {
            self.failure.replace(Some(error.to_string()));
        }
    }
}

pub(super) struct Attempt<'a, 'state> {
    ledger: &'a Ledger<'state>,
    index: usize,
    settled: bool,
}

impl Attempt<'_, '_> {
    pub fn finish(mut self, receipt: Value) {
        self.settled = true;
        self.ledger.settle(self.index, receipt);
    }
}

impl Drop for Attempt<'_, '_> {
    fn drop(&mut self) {
        if !self.settled {
            self.ledger.settle(self.index, failure("request-cancelled"));
        }
    }
}

pub(super) fn failure(reason: &'static str) -> Value {
    json!({
        "complete":false, "outcome":if reason == "request-cancelled" {"cancelled"} else {"failed"},
        "missingReason":reason,
    })
}
