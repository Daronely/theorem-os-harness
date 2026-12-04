use napi::{Env, Error, Result, Task, bindgen_prelude::AsyncTask};
use napi_derive::napi;
use serde_json::Value;
use std::path::Path;
use theoremos_retrieval::{Scanner, capture};

#[napi]
pub fn capture_retrieval_corpus(root: String, scopes: Vec<String>) -> AsyncTask<Capture> {
    AsyncTask::new(Capture { root, scopes })
}
pub struct Capture {
    root: String,
    scopes: Vec<String>,
}
impl Task for Capture {
    type Output = Value;
    type JsValue = napi::JsUnknown;
    fn compute(&mut self) -> Result<Value> {
        capture(Path::new(&self.root), std::mem::take(&mut self.scopes)).map_err(Error::from_reason)
    }
    fn resolve(&mut self, env: Env, output: Value) -> Result<Self::JsValue> {
        env.to_js_value(&output)
    }
}

#[napi]
pub fn verify_retrieval_corpus(root: String, manifest: String) -> Result<()> {
    let mut scanner = Scanner::open(Path::new(&root), &manifest).map_err(Error::from_reason)?;
    while scanner.next_source().map_err(Error::from_reason)?.is_some() {}
    Ok(())
}

#[napi]
pub fn search_retrieval_corpus(
    root: String,
    manifest: String,
    queries: Vec<String>,
    limit: f64,
    goal: Option<String>,
    cache: Option<Value>,
) -> Result<String> {
    let cache = cache
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    theoremos_retrieval::search::run(
        Path::new(&root),
        &manifest,
        &queries,
        goal.as_deref(),
        limit,
        cache.as_ref(),
        true,
    )
    .map_err(Error::from_reason)
}

/// Read declaration headers for tooling that compares a checkout to its published catalog.
#[napi]
pub fn retrieval_declarations(source: String) -> Result<Value> {
    serde_json::to_value(theoremos_retrieval::searchable(&source))
        .map_err(|e| Error::from_reason(e.to_string()))
}
