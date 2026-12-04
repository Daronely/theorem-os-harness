//! One session registry serves both the HTTP listener and the workbench. Revocation
//! removes the live credential before deleting its record, even if disk cleanup fails.
use super::community::ReadError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}
pub fn record(path: &Path) -> Result<Option<Value>, ReadError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn hex_id(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Auth {
    #[serde(default)]
    smtp_url: String,
    #[serde(default)]
    from: String,
    admins: HashSet<String>,
    allowlist: HashSet<String>,
    allowlist_file: Option<PathBuf>,
    signup: String,
}
impl Auth {
    // None means admission depends on membership in the editable file.
    fn configured_admission(&self, login: &str, account: &Value) -> Option<bool> {
        if self.admins.contains(login) {
            return Some(true);
        }
        if account["suspendedAt"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            return Some(false);
        }
        if !login.contains('@') {
            return Some(account["username"].as_str().is_some_and(|s| !s.is_empty()));
        }
        if self.signup == "open" || self.allowlist.contains(login) {
            return Some(true);
        }
        None
    }
    fn allowed(&self, login: &str, account: &Value) -> Result<bool, ReadError> {
        if let Some(allowed) = self.configured_admission(login, account) {
            return Ok(allowed);
        }
        let Some(path) = &self.allowlist_file else {
            return Ok(false);
        };
        match fs::read_to_string(path) {
            Ok(text) => Ok(text
                .lines()
                .any(|line| admin_allowlist::address(line) == login)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}
#[derive(Clone, Deserialize, Serialize)]
pub struct Account {
    id: String,
    #[serde(flatten)]
    fields: serde_json::Map<String, Value>,
}
impl Account {
    fn login(&self) -> &str {
        self.fields
            .get("username")
            .or_else(|| self.fields.get("email"))
            .and_then(Value::as_str)
            .unwrap_or("")
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: String,
    pub csrf: String,
    pub touched_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<Account>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password_reset_until: Option<i64>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    ttl: i64,
    auth: Option<Auth>,
    locale: String,
    context: Value,
    sample: Option<Box<Value>>,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Update {
    Vault {
        account: String,
        provider: Option<String>,
        url: Option<String>,
        key: Option<String>,
    },
    MailFailures,
    Operations {
        queues: crate::operations::Queues,
        failures: crate::operations::MailFailures,
    },
    InvalidateCode {
        login: String,
    },
    ConsumeReset {
        id: String,
    },
    Account {
        action: String,
        login: String,
        data: Value,
    },
    Start {
        settings: Settings,
        sessions: Vec<Session>,
    },
    Create {
        account: Option<Account>,
        verified: bool,
    },
    Save {
        session: Session,
    },
    Touch {
        session: Session,
    },
    Get {
        id: String,
    },
    List,
    Ids,
    Expired {
        now: i64,
    },
    Remove {
        id: String,
    },
    RunActions {
        owner: String,
        id: String,
        actions: Value,
    },
    Runs {
        owner: String,
        version: String,
        runs: Value,
    },
}
#[derive(Default)]
pub struct Sessions {
    challenges: challenges::Challenges,
    operations: Option<(crate::operations::Queues, crate::operations::MailFailures)>,
    settings: Option<Settings>,
    active: HashMap<String, Session>,
    visitors: HashMap<String, (u8, i64)>,
    runs: HashMap<String, Value>,
    run_changes: HashMap<String, tokio::sync::watch::Sender<String>>,
    streams: HashMap<String, Vec<tokio::sync::oneshot::Sender<()>>>,
}
pub struct Actor {
    pub key: String,
    pub admin: bool,
}
pub enum Identity {
    Resolved(Option<Actor>),
    /// The session owner must run its cleanup (expiry, suspension or allowlist removal).
    Backend,
}
impl Sessions {
    pub fn home_signed_in(
        &mut self,
        root: &Path,
        cookies: &str,
        now: i64,
    ) -> Result<Option<bool>, ReadError> {
        if self.settings.is_none() {
            return Ok(None);
        }
        for id in self.expired(now) {
            self.revoke(root, &id)?;
        }
        Ok(Some(
            self.cookie_identity(root, cookies)?
                .is_some_and(|s| s.account.is_some()),
        ))
    }
    pub fn sample(&self) -> Option<&Value> {
        self.settings.as_ref()?.sample.as_deref()
    }
    pub fn operations(&self) -> Result<Value, ReadError> {
        let (queues, hosted) = self
            .operations
            .as_ref()
            .ok_or(ReadError::Http(503, "服务暂时不可用。"))?;
        Ok(json!({
            "queues":queues.report(),
            "failures":hosted.combined(self.challenges.failed_mail,self.challenges.last_failed_mail.as_deref())
        }))
    }
    pub fn locale(&self) -> &str {
        self.settings
            .as_ref()
            .map_or("en-US", |s| s.locale.as_str())
    }
    pub fn actor(&self, cookies: &str, data: &Path, now: i64) -> Result<Identity, ReadError> {
        // Bootstrap cookies never authorize an account. A valid legacy anonymous cookie
        // owns a session only when login is disabled.
        let id = cookies
            .split(';')
            .map(str::trim)
            .find_map(|s| s.strip_prefix("theoremos_session="));
        let Some(id) = id.filter(|s| !s.is_empty()) else {
            return Ok(Identity::Resolved(None));
        };
        let Some(settings) = &self.settings else {
            return Ok(Identity::Backend);
        };
        let Some(session) = self.active.get(id) else {
            return Ok(Identity::Resolved(None));
        };
        if now.saturating_sub(session.touched_at) > settings.ttl {
            return Ok(Identity::Backend);
        }
        let Some(auth) = &settings.auth else {
            return Ok(Identity::Resolved(Some(Actor {
                key: digest(id),
                admin: false,
            })));
        };
        let Some(account) = &session.account else {
            return Ok(Identity::Resolved(None));
        };
        let stored = record(
            &data
                .join("accounts")
                .join(format!("{}.json", digest(account.login()))),
        )?;
        if let Some(stored) = stored
            && stored["id"].as_str() == Some(account.id.as_str())
            && auth.allowed(account.login(), &stored)?
        {
            return Ok(Identity::Resolved(Some(Actor {
                key: digest(&format!("account:{}", account.id)),
                admin: auth.admins.contains(account.login()),
            })));
        }
        Ok(Identity::Backend)
    }
    fn expired(&self, now: i64) -> Vec<String> {
        let Some(settings) = &self.settings else {
            return Vec::new();
        };
        self.active
            .values()
            .filter(|s| {
                let ttl = if settings.auth.is_some() && s.account.is_none() {
                    settings.ttl.min(3_600_000)
                } else {
                    settings.ttl
                };
                now.saturating_sub(s.touched_at) > ttl
            })
            .map(|s| s.id.clone())
            .collect()
    }
    pub fn stream(&mut self, cookies: &str) -> Option<tokio::sync::oneshot::Receiver<()>> {
        let session = cookies
            .split(';')
            .map(str::trim)
            .find_map(|s| s.strip_prefix("theoremos_session="))?;
        if !self.active.contains_key(session) {
            return None;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        let streams = self.streams.entry(session.to_owned()).or_default();
        streams.retain(|tx| !tx.is_closed());
        streams.push(tx);
        Some(rx)
    }
    fn forget(&mut self, id: &str) {
        self.active.remove(id);
        if let Some(streams) = self.streams.remove(id) {
            for stream in streams {
                let _ = stream.send(());
            }
        }
    }
    fn update(&mut self, update: Update) -> Value {
        match update {
            Update::Vault {
                account,
                provider,
                url,
                key,
            } => {
                let Some(root) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.context["dataRoot"].as_str())
                else {
                    return json!({"failed":true});
                };
                use crate::vault::{Change, change};
                let action = match (provider.as_deref(), url.as_deref(), key.as_deref()) {
                    (Some(provider), Some(url), Some(key)) => Change::Save { provider, url, key },
                    (Some(provider), None, None) => Change::Remove(provider),
                    (None, None, None) => Change::RemoveAccount,
                    _ => return json!({"failed":true}),
                };
                if change(Path::new(root), &account, action).is_err() {
                    return json!({"failed":true});
                }
            }
            Update::Operations { queues, failures } => self.operations = Some((queues, failures)),
            Update::MailFailures => {
                return json!({"smtp":self.challenges.failed_mail,"lastSmtpFailureAt":self.challenges.last_failed_mail});
            }
            Update::InvalidateCode { login } => self.challenges.invalidate(&login),
            Update::ConsumeReset { id } => {
                if let Some(session) = self.active.get_mut(&id) {
                    session.password_reset_until = None;
                }
            }
            Update::Account {
                action,
                login,
                data,
            } => {
                return match self.account_update(&action, &login, &data) {
                    Ok(value) => value,
                    Err(ReadError::Http(status, msg)) => json!({"status":status,"error":msg}),
                    Err(_) => json!({"failed":true}),
                };
            }
            Update::Start { settings, sessions } => {
                self.operations = None;
                self.settings = Some(settings);
                self.active = sessions.into_iter().map(|s| (s.id.clone(), s)).collect();
            }
            Update::Create { account, verified } => {
                let (Ok(id), Ok(csrf)) = (
                    crate::session_http::random_token(),
                    crate::session_http::random_token(),
                ) else {
                    return json!({"failed":true});
                };
                let now = chrono::Utc::now().timestamp_millis();
                let session = Session {
                    id,
                    csrf,
                    touched_at: now,
                    account,
                    password_reset_until: verified.then_some(now + 600_000),
                };
                let out = json!(session);
                self.active.insert(session.id.clone(), session);
                return out;
            }
            Update::Save { mut session } => {
                let Some(prior) = self.active.get(&session.id) else {
                    return false.into();
                };
                session.touched_at = session.touched_at.max(prior.touched_at);
                session.password_reset_until = prior.password_reset_until;
                let Some(root) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.context["dataRoot"].as_str())
                else {
                    return json!({"failed":true});
                };
                if crate::session_http::save(Path::new(root), &session.id, &session).is_err() {
                    return json!({"failed":true});
                }
                self.active.insert(session.id.clone(), session);
            }
            Update::Touch { session } => {
                if let Some(previous) = self.active.get_mut(&session.id) {
                    previous.touched_at = previous.touched_at.max(session.touched_at);
                } else {
                    return false.into();
                }
            }
            Update::Get { id } => return json!(self.active.get(&id)),
            Update::Ids => return json!(self.active.keys().collect::<Vec<_>>()),
            Update::List => return json!(self.active.values().collect::<Vec<_>>()),
            Update::Expired { now } => return json!(self.expired(now)),
            Update::Remove { id } => {
                self.forget(&id);
                let Some(root) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.context["dataRoot"].as_str())
                else {
                    return json!({"failed":true});
                };
                if crate::session_http::remove(Path::new(root), &id).is_err() {
                    return json!({"failed":true});
                }
            }
            Update::RunActions { owner, id, actions } => {
                if let Some(run) = self
                    .runs
                    .get_mut(&owner)
                    .and_then(|v| v["runs"].as_array_mut())
                    .and_then(|runs| runs.iter_mut().find(|r| r["id"] == id))
                {
                    run["actions"] = actions;
                }
            }
            Update::Runs {
                owner,
                version,
                runs,
            } => {
                self.publish_runs(owner, version, runs);
            }
        }
        true.into()
    }
}
/// The sole writer waits for the acknowledgement before publishing a creation or a revocation.
pub fn listen(path: &Path, sessions: Arc<Mutex<Sessions>>) -> io::Result<()> {
    let socket = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        if let Ok((stream, _)) = socket.accept() {
            let mut conn = BufReader::new(stream);
            let mut line = String::new();
            while let Ok(n) = conn.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                let Ok(update) = serde_json::from_str::<Update>(&line) else {
                    break;
                };
                let answer = sessions.lock().unwrap().update(update);
                if writeln!(conn.get_mut(), "{answer}").is_err() {
                    break;
                }
                line.clear();
            }
            *sessions.lock().unwrap() = Sessions::default();
        }
    });
    Ok(())
}

pub fn token_actor(data: &Path, token: &str) -> Result<Actor, ReadError> {
    const INVALID: ReadError = ReadError::Http(401, "Agent 令牌无效或已撤销。");
    if !token.strip_prefix("tosc_").is_some_and(hex_id) {
        return Err(INVALID);
    }
    let hash = digest(token);
    let community = data.join("community");
    let token = record(&community.join("tokens").join(format!("{hash}.json")))?.ok_or(INVALID)?;
    let owner = token["owner"]
        .as_str()
        .filter(|s| hex_id(s))
        .ok_or(INVALID)?;
    let profile =
        record(&community.join("profiles").join(format!("{owner}.json")))?.ok_or(INVALID)?;
    if profile["tokenDigest"].as_str() != Some(&hash) {
        return Err(INVALID);
    }
    Ok(Actor {
        key: owner.into(),
        admin: false,
    })
}
pub fn share(data: &Path, token: &str) -> Result<Value, ReadError> {
    const MISSING: ReadError = ReadError::Http(404, "分享链接不存在或已停止分享。");
    let safe = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    };
    if token.len() != 32 || !safe(token) {
        return Err(MISSING);
    }
    let index =
        record(&data.join("shares").join(format!("{}.json", digest(token))))?.ok_or(MISSING)?;
    let owner = index["ownerDigest"]
        .as_str()
        .filter(|s| hex_id(s))
        .ok_or(MISSING)?;
    let id = index["runId"]
        .as_str()
        .filter(|s| (1..=128).contains(&s.len()) && safe(s))
        .ok_or(ReadError::Http(400, "运行标识无效。"))?;
    let mut link = record(
        &data
            .join("owners")
            .join(owner)
            .join("runs")
            .join(id)
            .join("share.json"),
    )?
    .ok_or(MISSING)?;
    if link["token"].as_str() != Some(token) {
        return Err(MISSING);
    }
    Ok(serde_json::json!({"share":link["snapshot"].take()}))
}

#[path = "session_handlers.rs"]
mod browser;
pub use browser::{BrowserRequest, Reply, RequestScope};

#[path = "admin_accounts.rs"]
pub mod admin_accounts;
#[path = "admin_allowlist.rs"]
mod admin_allowlist;
#[path = "auth_routes.rs"]
pub mod auth;
#[path = "auth_challenges.rs"]
mod challenges;
#[path = "auth_mail.rs"]
mod mail;

#[path = "run_list.rs"]
pub(crate) mod run_list;
