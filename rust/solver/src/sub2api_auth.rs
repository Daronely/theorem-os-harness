//! The gateway bearer stays in the host and is refreshed only when a request needs it.
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{
    process::Command,
    sync::{Mutex, watch},
};

const MAX_BYTES: usize = 8192;
const UNAVAILABLE: &str = "host_credential_unavailable";
type Result<T> = std::result::Result<T, &'static str>;

pub struct AuthCommand {
    pub executable: PathBuf,
    pub profile: PathBuf,
    pub args: Vec<String>,
    pub environment: HashMap<String, String>,
    pub timeout: Duration,
    pub refresh: Duration,
}

pub enum Source {
    Environment(Option<String>),
    Command(AuthCommand),
}

pub struct Credential {
    source: Source,
    stopped: watch::Sender<bool>,
    cached: Mutex<Option<(String, Instant)>>,
}

fn bearer(token: &str) -> Result<String> {
    if token.len() > MAX_BYTES {
        return Err(UNAVAILABLE);
    }
    let token =
        token.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()));
    let text = token.trim_end_matches('=');
    if text.is_empty()
        || !text.bytes().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'~' | b'+' | b'/' | b'-')
        })
    {
        return Err(UNAVAILABLE);
    }
    Ok(token.to_owned())
}

impl Credential {
    pub fn new(source: Source) -> Self {
        Self {
            source,
            stopped: watch::channel(false).0,
            cached: Mutex::new(None),
        }
    }

    pub fn close(&self) {
        self.stopped.send_replace(true);
        if let Ok(mut cache) = self.cached.try_lock() {
            cache.take();
        }
    }

    pub async fn load(&self) -> Result<String> {
        let mut stopped = self.stopped.subscribe();
        let mut cache = tokio::select! {
            biased;
            _ = stopped.wait_for(|value| *value) => return Err(UNAVAILABLE),
            cache = self.cached.lock() => cache,
        };
        if let Some((key, _)) = cache
            .as_ref()
            .filter(|(_, expires)| *expires > Instant::now())
        {
            return Ok(key.clone());
        }
        let auth = match &self.source {
            Source::Command(auth) => auth,
            Source::Environment(key) => return bearer(key.as_deref().unwrap_or_default()),
        };
        if !auth.executable.is_absolute()
            || !auth.profile.is_absolute()
            || auth.timeout.is_zero()
            || auth.timeout > Duration::from_secs(10)
            || auth.refresh.is_zero()
            || auth.refresh > Duration::from_secs(86_400)
            || auth.args.len() > 32
            || auth
                .args
                .iter()
                .any(|arg| arg.contains('\0') || arg.encode_utf16().count() > 8192)
        {
            return Err(UNAVAILABLE);
        }
        let mut command = Command::new(&auth.executable);
        command
            .args(&auth.args)
            .env_clear()
            .envs(&auth.environment)
            .current_dir(&auth.profile);
        let result =
            theoremos_supervision::capture::run(command, MAX_BYTES, Some(auth.timeout), async {
                let _ = stopped.wait_for(|value| *value).await;
            })
            .await
            .map_err(|_| UNAVAILABLE)?;
        let stdout = result["stdout"].as_str().ok_or(UNAVAILABLE)?;
        if result["exitCode"] != 0
            || result["timedOut"] != false
            || result["aborted"] != false
            || result["stdoutSha256"] != format!("{:x}", Sha256::digest(stdout.as_bytes()))
            || *self.stopped.borrow()
        {
            return Err(UNAVAILABLE);
        }
        let key = bearer(stdout)?;
        cache.replace((key.clone(), Instant::now() + auth.refresh));
        Ok(key)
    }
}
