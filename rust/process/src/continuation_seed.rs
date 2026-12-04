use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use std::{collections::HashMap, path::Path};
use theoremos_library::continuation::{freeze, seed, seed_checkout, seed_documents};

#[napi]
pub fn freeze_continuation(
    directory: String,
    manifest: String,
    digest: String,
    contents: HashMap<String, String>,
) -> Result<String> {
    freeze::publish(Path::new(&directory), &manifest, &digest, &contents)
        .map_err(Error::from_reason)
}
#[napi]
pub fn seed_source_policy(problem: Value) -> String {
    seed::source_policy(&problem)
}
#[napi]
pub fn seed_configuration(state: Value) -> String {
    seed::configuration(&state)
}
#[napi]
pub fn seed_prepared(state: Value, file: String, seeded: bool) -> Result<()> {
    seed::prepared(&state, Path::new(&file), seeded).map_err(Error::from_reason)
}
#[napi]
pub fn seed_capture_identity(
    source: Value,
    state: Value,
    file: String,
    source_file: String,
) -> Result<()> {
    seed::capture_identity(&source, &state, Path::new(&file), Path::new(&source_file))
        .map_err(Error::from_reason)
}
#[napi]
pub fn freeze_seed_source(source: Value, digest: String, directory: String) -> Result<Value> {
    seed_documents::publish(&source, &digest, Path::new(&directory)).map_err(Error::from_reason)
}

#[napi]
pub fn capture_seed_source(source: String, destination: String, state: Value) -> Result<Value> {
    theoremos_library::continuation::capture::read(
        Path::new(&source),
        Path::new(&destination),
        &state,
    )
    .map_err(Error::from_reason)
}

#[napi]
pub fn check_seed_checkout(state: Value, previous: Option<String>, seeded: bool) -> Result<()> {
    seed_checkout::check(&state, previous.as_deref(), seeded).map_err(Error::from_reason)
}

#[napi]
pub fn prepare_seed_checkout(
    state: Value,
    source: Value,
    previous: Option<String>,
) -> Result<String> {
    seed_checkout::prepare(&state, &source, previous.as_deref()).map_err(Error::from_reason)
}

#[napi]
pub fn install_seed_checkout(state: Value, commit: String) -> Result<()> {
    seed_checkout::install(&state, &commit).map_err(Error::from_reason)
}

use napi::{Env, Task, bindgen_prelude::AsyncTask};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use theoremos_library::recovery::recheck::{DeclarationQuery, verify_declarations};
use tokio::sync::watch;

#[napi]
pub struct SeedDeclarationVerifier {
    cancel: watch::Sender<bool>,
}

pub struct Verify {
    frozen: PathBuf,
    stage: PathBuf,
    request: DeclarationQuery,
    env: theoremos_lean::environment::Env,
    deadline: Option<Instant>,
    cancel: watch::Sender<bool>,
}
impl Task for Verify {
    type Output = Value;
    type JsValue = napi::JsUnknown;
    fn compute(&mut self) -> Result<Value> {
        verify_declarations(
            &self.frozen,
            &self.stage,
            &self.request,
            std::mem::take(&mut self.env),
            self.deadline
                .map(|d| d.saturating_duration_since(Instant::now())),
            theoremos_lean::worker::Cancellation::new(self.cancel.subscribe()),
        )
        .map_err(|e| Error::from_reason(e.to_string()))
    }
    fn resolve(&mut self, env: Env, result: Value) -> Result<Self::JsValue> {
        env.to_js_value(&result)
    }
}

#[napi]
impl SeedDeclarationVerifier {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            cancel: watch::channel(false).0,
        }
    }
    #[napi]
    pub fn run(
        &self,
        frozen: String,
        stage: String,
        request: Value,
        env: Value,
        timeout_ms: Option<f64>,
    ) -> Result<AsyncTask<Verify>> {
        let Value::Object(env) = env else {
            return Err(Error::from_reason("math_environment_invalid"));
        };
        let deadline = timeout_ms
            .map(|ms| {
                if !(0.0..=9_007_199_254_740_991.).contains(&ms) {
                    return Err(Error::from_reason("invalid verification timeout"));
                }
                Instant::now()
                    .checked_add(Duration::from_millis(ms as u64))
                    .ok_or_else(|| Error::from_reason("invalid verification timeout"))
            })
            .transpose()?;
        Ok(AsyncTask::new(Verify {
            frozen: frozen.into(),
            stage: stage.into(),
            request: serde_json::from_value(request)
                .map_err(|e| Error::from_reason(e.to_string()))?,
            env,
            deadline,
            cancel: self.cancel.clone(),
        }))
    }
    #[napi]
    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }
}
impl Default for SeedDeclarationVerifier {
    fn default() -> Self {
        Self::new()
    }
}
