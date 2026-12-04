use crate::sub2api_http::promise;
use napi::{Env, JsObject, Result};
use napi_derive::napi;
use std::{collections::HashMap, sync::Arc, time::Duration};
use theoremos_solver::sub2api_auth::{AuthCommand, Credential, Source};

#[napi(object)]
pub struct Sub2apiCommand {
    pub executable: String,
    pub profile: String,
    pub args: Vec<String>,
    pub environment: HashMap<String, String>,
    pub timeout_ms: u32,
    pub refresh_ms: u32,
}

#[napi]
pub struct Sub2apiCredential(Arc<Credential>);

#[napi]
impl Sub2apiCredential {
    #[napi(constructor)]
    pub fn new(token: Option<String>, command: Option<Sub2apiCommand>) -> Self {
        let source = match command {
            None => Source::Environment(token),
            Some(command) => Source::Command(AuthCommand {
                executable: command.executable.into(),
                profile: command.profile.into(),
                args: command.args,
                environment: command.environment,
                timeout: Duration::from_millis(command.timeout_ms.into()),
                refresh: Duration::from_millis(command.refresh_ms.into()),
            }),
        };
        Self(Arc::new(Credential::new(source)))
    }

    #[napi]
    pub fn load(&self, env: Env) -> Result<JsObject> {
        let credential = self.0.clone();
        promise(env, async move { credential.load().await })
    }

    #[napi]
    pub fn close(&self) {
        self.0.close();
    }
}
