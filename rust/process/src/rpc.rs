use std::collections::BTreeMap;

const MAX_ID: u64 = (1 << 53) - 1;

fn id(value: f64) -> Option<u64> {
    (value.fract() == 0.0 && (1.0..=MAX_ID as f64).contains(&value)).then_some(value as u64)
}

/// One ledger per app-server. Closing prevents new writes while allowing the
/// transport to deliver replies already in its stdout pipe.
#[derive(Default)]
struct Ledger {
    next: u64,
    closed: bool,
    pending: BTreeMap<u64, String>,
}

impl Ledger {
    fn open(&mut self, method: String) -> Option<f64> {
        if self.closed || self.next == MAX_ID {
            return None;
        }
        self.next += 1;
        self.pending.insert(self.next, method);
        Some(self.next as f64)
    }

    fn has(&self, value: f64) -> bool {
        id(value).is_some_and(|key| self.pending.contains_key(&key))
    }

    fn take(&mut self, value: f64) -> Option<String> {
        self.pending.remove(&id(value)?)
    }

    fn close(&mut self) {
        self.closed = true;
    }

    fn fail(&mut self) -> Vec<f64> {
        self.close();
        std::mem::take(&mut self.pending)
            .into_keys()
            .map(|key| key as f64)
            .collect()
    }
}

#[cfg(not(test))]
mod addon {
    use super::Ledger;
    use napi::{Error, Result};
    use serde_json::Value;
    use theoremos_solver::codex_dispatch;
    #[napi]
    pub fn codex_initialize(experimental: bool) -> Value {
        codex_dispatch::initialize(experimental)
    }
    #[napi]
    pub fn codex_thread_dispatch(
        id: String,
        metadata_only: bool,
        settings: Value,
        tools: Option<Vec<Value>>,
        bootstrap: Option<Value>,
    ) -> Result<Value> {
        let request = codex_dispatch::thread(&id, metadata_only, settings, tools, bootstrap)
            .map_err(Error::from_reason)?;
        Ok(serde_json::json!({"method":request.method,"params":request.params}))
    }
    #[napi]
    pub fn codex_member_input(
        envelope: Value,
        thread_id: String,
        message: String,
        first: bool,
        skills: Value,
    ) -> Result<Value> {
        codex_dispatch::member_input(
            envelope,
            &thread_id,
            &message,
            first,
            serde_json::from_value(skills).map_err(|e| Error::from_reason(e.to_string()))?,
        )
        .map_err(Error::from_reason)
    }
    #[napi]
    pub fn codex_turn_dispatch(spec: Value) -> Result<Value> {
        Ok(codex_dispatch::turn(
            serde_json::from_value(spec).map_err(|e| Error::from_reason(e.to_string()))?,
        ))
    }
    #[napi]
    pub fn codex_bind_thread(spec: Value, result: Value) -> Result<String> {
        codex_dispatch::bind(
            serde_json::from_value(spec).map_err(|e| Error::from_reason(e.to_string()))?,
            &result,
        )
        .map_err(Error::from_reason)
    }
    use napi_derive::napi;

    #[napi]
    #[derive(Default)]
    pub struct CodexRequests {
        ledger: Ledger,
    }

    #[napi]
    impl CodexRequests {
        #[napi(constructor)]
        pub fn new() -> Self {
            Self::default()
        }

        #[napi]
        pub fn open(&mut self, method: String) -> Option<f64> {
            self.ledger.open(method)
        }

        #[napi]
        pub fn has(&self, id: f64) -> bool {
            self.ledger.has(id)
        }

        #[napi]
        pub fn take(&mut self, id: f64) -> Option<String> {
            self.ledger.take(id)
        }

        #[napi]
        pub fn close(&mut self) {
            self.ledger.close();
        }

        #[napi]
        pub fn fail(&mut self) -> Vec<f64> {
            self.ledger.fail()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_calls_settle_by_id_even_after_close() {
        let mut calls = Ledger::default();
        assert_eq!(calls.open("turn/start".into()), Some(1.0));
        assert_eq!(calls.open("thread/read".into()), Some(2.0));
        calls.close();
        assert_eq!(calls.open("turn/steer".into()), None);
        assert!(calls.has(2.0));
        for unknown in [1.5, 0.0, f64::NAN, (1u64 << 53) as f64] {
            assert_eq!(calls.take(unknown), None);
        }
        assert_eq!(calls.take(2.0).as_deref(), Some("thread/read"));
        assert_eq!(calls.take(2.0), None);
        assert_eq!(calls.take(1.0).as_deref(), Some("turn/start"));
        assert!(calls.fail().is_empty());
    }

    #[test]
    fn terminal_failure_drains_every_outstanding_call_once() {
        let mut calls = Ledger::default();
        for _ in 0..3 {
            calls.open("thread/read".into());
        }
        calls.take(2.0);
        assert_eq!(calls.fail(), vec![1.0, 3.0]);
        assert!(!calls.has(3.0));
        assert_eq!(calls.open("initialize".into()), None);
        assert!(calls.fail().is_empty());
    }
}
