//! Let the asynchronous authoring host cancel a sandboxed Lean check while it is running.
use napi::{Env, Error, Result, Task, bindgen_prelude::AsyncTask};
use napi_derive::napi;
use serde_json::Value;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use theoremos_lean::{
    environment,
    worker::{self, Cancellation},
};
use tokio::sync::watch;

#[napi]
pub struct FormalizationCompiler {
    cancel: watch::Sender<bool>,
}
pub struct Compile {
    project: PathBuf,
    host: environment::Env,
    deadline: Option<Instant>,
    cancel: watch::Sender<bool>,
}

impl Task for Compile {
    type Output = Value;
    type JsValue = napi::JsUnknown;
    fn compute(&mut self) -> Result<Self::Output> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        runtime
            .block_on(worker::files_with_output_limit(
                &self.project,
                &["FormalizationContext.lean".into()],
                std::mem::take(&mut self.host),
                self.deadline
                    .map(|at| at.saturating_duration_since(Instant::now())),
                Cancellation::new(self.cancel.subscribe()),
                |_| {},
                1_000_000,
            ))
            .map_err(Error::from_reason)
    }
    fn resolve(&mut self, env: Env, result: Value) -> Result<Self::JsValue> {
        env.to_js_value(&result)
    }
}

#[napi]
impl FormalizationCompiler {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            cancel: watch::channel(false).0,
        }
    }
    #[napi]
    pub fn run(
        &self,
        project: String,
        env: Value,
        timeout_ms: Option<f64>,
    ) -> Result<AsyncTask<Compile>> {
        let host = match env {
            Value::Object(map) => map,
            _ => return Err(Error::from_reason("math_environment_invalid")),
        };
        let deadline = timeout_ms
            .map(|ms| {
                if !(0.0..=9_007_199_254_740_991.).contains(&ms) {
                    return Err(Error::from_reason(
                        "formalization_elaboration_timeout_invalid",
                    ));
                }
                Instant::now()
                    .checked_add(Duration::from_millis(ms as u64))
                    .ok_or_else(|| Error::from_reason("formalization_elaboration_timeout_invalid"))
            })
            .transpose()?;
        Ok(AsyncTask::new(Compile {
            project: project.into(),
            host,
            deadline,
            cancel: self.cancel.clone(),
        }))
    }
    #[napi]
    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }
}

impl Default for FormalizationCompiler {
    fn default() -> Self {
        Self::new()
    }
}
