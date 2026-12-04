use napi::{Env, Error, Result, Task, bindgen_prelude::AsyncTask};
use napi_derive::napi;
use std::{
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[napi]
pub struct ProofEnvironmentLease {
    held: Arc<Mutex<Option<UnixStream>>>,
    cancel: watch::Sender<bool>,
}

pub struct Acquire {
    held: Arc<Mutex<Option<UnixStream>>>,
    cancel: watch::Receiver<bool>,
    path: String,
    token: String,
    deadline: Instant,
}

impl Task for Acquire {
    type Output = ();
    type JsValue = ();
    fn compute(&mut self) -> Result<()> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Error::from_reason(error.to_string()))?;
        runtime.block_on(async {
            let handshake = theoremos_lean::lease::acquire(self.path.as_ref(), &self.token);
            let stream = tokio::select! {
                biased;
                _ = self.cancel.wait_for(|&closed| closed) => {
                    return Err(Error::from_reason("Proof environment lease cancelled."));
                }
                reply = tokio::time::timeout_at(self.deadline.into(), handshake) => {
                    reply.map_err(|_| Error::from_reason("Proof environment lease handshake timed out."))?
                         .map_err(Error::from_reason)?
                }
            };
            let mut held = self.held.lock().unwrap();
            if *self.cancel.borrow() {
                return Err(Error::from_reason("Proof environment lease cancelled."));
            }
            *held = Some(stream);
            Ok(())
        })
    }
    fn resolve(&mut self, _env: Env, _output: ()) -> Result<()> {
        Ok(())
    }
}

#[napi]
impl ProofEnvironmentLease {
    #[napi(constructor)]
    pub fn new() -> Self {
        Self {
            held: Arc::default(),
            cancel: watch::channel(false).0,
        }
    }
    #[napi]
    pub fn acquire(&self, path: String, token: String, timeout_ms: u32) -> AsyncTask<Acquire> {
        AsyncTask::new(Acquire {
            path,
            token,
            held: self.held.clone(),
            cancel: self.cancel.subscribe(),
            deadline: Instant::now() + Duration::from_millis(timeout_ms.into()),
        })
    }
    #[napi]
    pub fn close(&self) {
        self.cancel.send_replace(true);
        self.held.lock().unwrap().take();
    }
}
impl Default for ProofEnvironmentLease {
    fn default() -> Self {
        Self::new()
    }
}
