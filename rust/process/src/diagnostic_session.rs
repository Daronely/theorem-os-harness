use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_lean::advisory::{Options, Session};

#[napi]
pub struct LeanDiagnosticSession {
    inner: Session,
}
#[napi]
impl LeanDiagnosticSession {
    #[napi(constructor)]
    pub fn new(
        project: String,
        library: String,
        files: Vec<String>,
        skip: Vec<String>,
        environment: String,
        limit: u32,
        tool: Option<String>,
    ) -> Result<Self> {
        let inner = Session::new(Options {
            root: project.into(),
            library,
            files,
            skip,
            environment,
            limit: limit as usize,
            tool,
        })
        .map_err(Error::from_reason)?;
        Ok(Self { inner })
    }
    #[napi]
    pub fn next(&mut self, expired: bool) -> Result<Value> {
        self.inner.next(expired).map_err(Error::from_reason)
    }
    #[napi]
    pub fn record(&mut self, result: Value) -> Result<Value> {
        self.inner.record(result).map_err(Error::from_reason)
    }
    #[napi]
    pub fn checkpoint(&self, result: Value) -> Result<()> {
        self.inner.checkpoint(&result).map_err(Error::from_reason)
    }
}
