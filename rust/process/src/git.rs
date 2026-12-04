use napi::{Error, Result, bindgen_prelude::Buffer};
use napi_derive::napi;
use std::{collections::HashMap, time::Duration};

#[napi(object, use_nullable = true)]
pub struct GitResult {
    pub stdout: Buffer,
    pub stderr: Buffer,
    pub status: Option<i32>,
    pub signal: Option<i32>,
    pub errno: Option<i32>,
}

#[napi]
pub fn run_git(
    root: String,
    args: Vec<String>,
    max_bytes: u32,
    timeout_ms: u32,
    env: HashMap<String, String>,
    input: Option<Buffer>,
) -> Result<GitResult> {
    let executor = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::from_reason(e.to_string()))?;
    let result = executor.block_on(theoremos_solver::git::run(
        &root,
        &args,
        &env,
        input.as_deref().unwrap_or_default(),
        max_bytes as usize,
        Duration::from_millis(u64::from(timeout_ms)),
    ));
    let signal = result.signal();
    let status = result.status.and_then(|s| s.code());
    let errno = result.error.map(|e| e.raw_os_error().unwrap_or(libc::EIO));
    Ok(GitResult {
        stdout: result.stdout.into(),
        stderr: result.stderr.into(),
        signal,
        status,
        errno,
    })
}
