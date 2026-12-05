//! One session registry serves both the HTTP listener and the workbench. Revocation
//! removes the live credential before deleting its record, even if disk cleanup fails.
use super::community::ReadError;
pub use super::record_file::read_record as record;
use super::run_queue;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Weak},
};

pub fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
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
        if account["deletionPending"] == true {
            return Some(false);
        }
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
    #[serde(default)]
    research_queue: run_queue::Limits,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Update {
    ProofProvider {
        session: String,
        provider: String,
        #[serde(rename = "apiKey")]
        api_key: Option<String>,
    },
    ProofContinuation {
        session: String,
        selection: crate::proof_continuation::Selection,
    },
    ProofFormalization {
        session: String,
        selection: crate::proof_formalization::Selection,
    },
    ProofBudgetOrigin {
        session: String,
        selection: crate::proof_budget_origin::Selection,
    },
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
    RunQueue {
        #[serde(flatten)]
        action: run_queue::Action,
    },
    ExplanationQueue {
        request: crate::explanation_queue::Request,
    },
    PaperQueue {
        action: String,
        owner: String,
        #[serde(rename = "runId")]
        run_id: Option<String>,
    },
    ConversationQueue {
        action: String,
        owner: String,
    },
    Quota {
        #[serde(flatten)]
        action: QuotaAction,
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
    FormalizationLive {
        live: Value,
    },
    Runs {
        owner: String,
        version: String,
    },
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum QuotaAction {
    Take {
        account_id: String,
        kind: crate::quota::Kind,
    },
    Refund {
        account_id: String,
        kind: crate::quota::Kind,
    },
    Restore {
        account_id: String,
        login: String,
    },
    Forget {
        account_id: String,
        login: Option<String>,
    },
    Prune,
}

impl QuotaAction {
    fn apply(self, root: &Path, limits: &Value, now: i64) -> Result<Value, ReadError> {
        use crate::quota;
        match self {
            Self::Take { account_id, kind } => quota::take(root, &account_id, limits, kind, now)
                .map(|allowed| json!({"allowed":allowed})),
            Self::Refund { account_id, kind } => {
                quota::refund(root, &account_id, limits, kind, now).map(|_| Value::Null)
            }
            Self::Restore { account_id, login } => {
                quota::restore(root, &account_id, &login, limits, now).map(|_| Value::Null)
            }
            Self::Forget { account_id, login } => {
                quota::forget(root, &account_id, login.as_deref(), limits, now).map(|_| Value::Null)
            }
            Self::Prune => quota::prune(root, now).map(|_| Value::Null),
        }
    }
}
#[derive(Default)]
pub struct Sessions {
    challenges: challenges::Challenges,
    pub(super) explanations: Option<Arc<crate::explanation_queue::Queue>>,
    pub(super) papers: Option<Arc<crate::papers::queue::Queue>>,
    pub(super) conversations: Option<Arc<crate::conversations::Store>>,
    pub(super) publications: Weak<crate::research_publication::Queue>,
    operations: Option<(crate::operations::Queues, crate::operations::MailFailures)>,
    settings: Option<Settings>,
    native_only: bool,
    providers: Option<crate::provider_config::Providers>,
    active: HashMap<String, Session>,
    visitors: HashMap<String, (u8, i64)>,
    research: run_queue::Queue,
    pub(super) proof_queue_changed: Arc<tokio::sync::Notify>,
    run_actions: HashMap<String, HashMap<String, Value>>,
    formalization_live: Value,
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
    pub(super) fn formalization_handoff_provider(
        &mut self,
        root: &Path,
        owner: &str,
        saved: &Value,
        retry: Option<(&str, &str)>,
    ) -> Result<Value, ReadError> {
        let unavailable = ReadError::Http(503, "服务暂时不可用。");
        let expired = ReadError::Http(401, "会话已过期，请刷新页面。");
        let provider_id = saved["formalization"]["providerId"]
            .as_str()
            .unwrap_or("sub2api");
        if let Some((cookies, id)) = retry {
            if !self.admission_current(root, cookies, id, chrono::Utc::now().timestamp_millis())?
                || self.proof_owner(id).as_deref() != Some(owner)
            {
                return Err(expired);
            }
            let settings = self.settings.as_ref().ok_or(unavailable)?;
            let session = self.active.get(id).ok_or(expired)?;
            if let Some(version) = settings.context["base"]["termsVersion"].as_str()
                && let Some(account) = &session.account
                && record(&challenges::at(root, "accounts", account.login()))?
                    .is_none_or(|stored| stored["termsVersion"] != version)
            {
                return Err(ReadError::Http(428, "使用条款已更新，请先确认后继续。"));
            }
            let provider = self
                .provider_for(session, provider_id)
                .filter(|provider| crate::formalization_reads::provider(provider).is_some())
                .ok_or(ReadError::Http(
                    409,
                    "这次运行的 Codex 模型服务已不在配置中。",
                ))?;
            if !saved["provider"].is_null() && provider["baseUrl"] != saved["provider"]["baseUrl"] {
                return Err(ReadError::Http(409, "模型服务地址已改变，请创建新任务。"));
            }
            Ok(provider)
        } else {
            let settings = self.settings.as_ref().ok_or(unavailable)?;
            if let Some(auth) = &settings.auth {
                let id = owner.strip_prefix("account:").unwrap_or_default();
                let accounts = admin_accounts::accounts(root)?;
                let account = accounts.iter().find(|account| account["id"] == id);
                if !account
                    .map(|account| auth.allowed(admin_accounts::login(account), account))
                    .transpose()?
                    .unwrap_or(false)
                {
                    return Err(ReadError::Http(404, "形式化任务不存在。"));
                }
            }
            let provider = &saved["provider"];
            if provider["id"] != provider_id
                || crate::formalization_reads::provider(provider).is_none()
            {
                return Err(ReadError::Http(409, "这份形式化不能用于新的证明。"));
            }
            Ok(provider.clone())
        }
    }

    pub(super) fn proof_allowance(&self, id: &str) -> Option<(String, Value)> {
        let account = self.active.get(id)?.account.as_ref()?;
        let settings = self.settings.as_ref()?;
        let limits = &settings.context["quota"];
        (!settings.auth.as_ref()?.admins.contains(account.login()) && limits.is_object())
            .then(|| (account.id.clone(), limits.clone()))
    }

    pub(super) fn proof_owner(&self, id: &str) -> Option<String> {
        let session = self.active.get(id)?;
        Some(
            session
                .account
                .as_ref()
                .map_or_else(|| id.to_owned(), |a| format!("account:{}", a.id)),
        )
    }

    pub(super) fn submission_milestone(&mut self, id: &str, at: &str) -> Result<(), ReadError> {
        if let Some(account) = self.active.get(id).and_then(|s| s.account.clone()) {
            self.account_update(
                "milestone",
                account.login(),
                &json!({"id":account.id,"field":"firstRunAt","at":at}),
            )?;
        }
        Ok(())
    }

    pub(super) fn proof_milestone(&mut self, owner: &str, field: &str) {
        let Some(id) = owner.strip_prefix("account:") else {
            return;
        };
        let Some(root) = self
            .settings
            .as_ref()
            .and_then(|settings| settings.context["dataRoot"].as_str())
        else {
            return;
        };
        if let Ok(accounts) = admin_accounts::accounts(Path::new(root))
            && let Some(account) = accounts.iter().find(|a| a["id"] == id)
        {
            let login = admin_accounts::login(account);
            let at = crate::session_http::millis(chrono::Utc::now().timestamp_millis());
            let _ =
                self.account_update("milestone", login, &json!({"id":id,"field":field,"at":at}));
        }
    }

    pub(super) fn proof_mail(&self, root: &Path, owner: &str) -> Option<(String, String, String)> {
        let id = owner.strip_prefix("account:")?;
        let auth = self.settings.as_ref()?.auth.as_ref()?;
        let accounts = admin_accounts::accounts(root).ok()?;
        let account = accounts.iter().find(|account| account["id"] == id)?;
        let email = account["email"].as_str()?;
        if account["completionEmail"] == false || !auth.allowed(email, account).ok()? {
            return None;
        }
        Some((auth.smtp_url.clone(), auth.from.clone(), email.to_owned()))
    }

    pub(super) fn proof_mail_failed(&mut self) {
        self.challenges.failed_mail += 1;
        self.challenges.last_failed_mail = Some(crate::session_http::millis(
            chrono::Utc::now().timestamp_millis(),
        ));
    }

    pub(super) fn send_proof_mail(
        url: &str,
        from: &str,
        email: &str,
        subject: &str,
        text: String,
    ) -> Result<(), ()> {
        mail::notice(url, from, email, subject, text)
    }

    pub(super) fn save_proof_key(&self, root: &Path, id: &str, provider: &Value, key: &str) {
        if let Some(account) = self.active.get(id).and_then(|s| s.account.as_ref())
            && self
                .settings
                .as_ref()
                .is_some_and(|s| s.context["vault"] == true)
        {
            let _ = crate::vault::change(
                root,
                &account.id,
                crate::vault::Change::Save {
                    provider: provider["id"].as_str().unwrap_or_default(),
                    url: provider["baseUrl"].as_str().unwrap_or_default(),
                    key,
                },
            );
        }
    }

    pub(super) fn proof_queue(&mut self, action: run_queue::Action) -> Value {
        let mut owners = self.research.waiting_owners();
        let (result, revision) = self.research.apply(action);
        if let Some(revision) = revision {
            owners.extend(self.research.waiting_owners());
            for owner in owners {
                self.wake_runs(&owner, &format!("research/{revision}"));
            }
            self.proof_queue_changed.notify_one();
        }
        result
    }

    pub(super) fn compatibility_ready(&self) -> bool {
        self.research.compatibility_ready()
    }

    pub(super) fn with_providers(providers: Option<crate::provider_config::Providers>) -> Self {
        Self {
            providers,
            ..Self::default()
        }
    }
    pub(super) fn formalization_live(&self, owner: &str) -> HashMap<String, Value> {
        let prefix = format!("{owner}/");
        self.formalization_live
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| {
                key.strip_prefix(&prefix)
                    .map(|id| (id.into(), value.clone()))
            })
            .collect()
    }

    pub(super) fn formalization_generation(
        &self,
        data: &Path,
        session_id: &str,
        readiness: &Value,
    ) -> Result<Option<Value>, ReadError> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        let Some(config) = settings.context.get("formalization") else {
            return Ok(None);
        };
        let account = self.active.get(session_id).and_then(|s| s.account.as_ref());
        let context = &settings.context;
        let providers = context["base"]["providers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let saved = if let Some(account) = account {
            let urls = &context["accountUrls"][&account.id];
            let admin = settings
                .auth
                .as_ref()
                .is_some_and(|auth| auth.admins.contains(account.login()));
            let mut choices = Vec::new();
            for provider in providers {
                let mut chosen = provider.clone();
                let id = provider["id"].as_str().unwrap_or_default();
                if let Some(url) = urls[id].as_str() {
                    chosen["baseUrl"] = url.into();
                }
                if let Some(url) = crate::formalization_reads::provider(&chosen) {
                    let key = if context["vault"] == true
                        && !crate::vault::list(data, &account.id, std::slice::from_ref(&chosen))?
                            .is_empty()
                    {
                        "saved"
                    } else if admin
                        && chosen["baseUrl"] == provider["baseUrl"]
                        && context["adminKeyIds"]
                            .as_array()
                            .is_some_and(|ids| ids.contains(&chosen["id"]))
                    {
                        "server"
                    } else {
                        "required"
                    };
                    choices.push(crate::formalization_reads::choice(chosen, &url, key));
                }
            }
            choices
        } else {
            providers
                .iter()
                .filter_map(|provider| {
                    let url = crate::formalization_reads::provider(provider)?;
                    Some(crate::formalization_reads::choice(
                        provider.clone(),
                        &url,
                        "required",
                    ))
                })
                .collect()
        };
        Ok(Some(crate::formalization_reads::generation(
            config, readiness, saved,
        )))
    }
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
    pub fn explanation_views(&self, owner: &str, run_id: &str) -> HashMap<String, Value> {
        self.explanations
            .as_ref()
            .map(|queue| queue.views(owner, run_id))
            .unwrap_or_default()
    }

    fn explanation_provider(
        &self,
        session_id: &str,
        run: &Value,
        sample: bool,
    ) -> Result<Value, &'static str> {
        if sample {
            return Err("sample");
        }
        if !crate::proof_explanations::accepted(run) {
            return Err("not_accepted");
        }
        let settings = self.settings.as_ref().ok_or("runtime")?;
        let session = self.active.get(session_id).ok_or("runtime")?;
        let id = run["providerId"].as_str().ok_or("provider")?;
        let context = &settings.context;
        let chosen = self.provider_for(session, id).ok_or("provider")?;
        if !crate::proof_explanations::gateway(&chosen) {
            return Err("provider");
        }
        if run["model"] != "deepseek-flash" {
            return Err("model");
        }
        if context["explanation"]["runtime"] != true {
            return Err("runtime");
        }
        Ok(chosen)
    }

    pub fn explanation_generation(
        &self,
        root: &Path,
        session_id: &str,
        run: &Value,
        sample: bool,
    ) -> Result<Value, ReadError> {
        let chosen = match self.explanation_provider(session_id, run, sample) {
            Ok(provider) => provider,
            Err(reason) => return Ok(json!({"available":false, "reason":reason})),
        };
        let settings = self.settings.as_ref().unwrap();
        let context = &settings.context;
        let runtime = &context["explanation"];
        let account = self.active.get(session_id).and_then(|s| s.account.as_ref());
        let key = if let Some(account) = account {
            if context["vault"] == true
                && !crate::vault::list(root, &account.id, std::slice::from_ref(&chosen))?.is_empty()
            {
                "saved"
            } else if self
                .server_provider_key(
                    self.active.get(session_id).unwrap(),
                    chosen["id"].as_str().unwrap_or_default(),
                    chosen["baseUrl"].as_str().unwrap_or_default(),
                )
                .is_some()
            {
                "server"
            } else {
                "required"
            }
        } else {
            "required"
        };
        Ok(
            json!({"available":true,"model":run["model"],"effort":crate::proof_explanations::effort(&run["effort"]),"key":key,
            "maxRunSeconds":runtime["maxRunSeconds"],"maxTotalTokens":runtime["maxTotalTokens"],"reference":runtime["reference"]}),
        )
    }
    pub fn operations(&self) -> Result<Value, ReadError> {
        let (queues, hosted) = self
            .operations
            .as_ref()
            .ok_or(ReadError::Http(503, "服务暂时不可用。"))?;
        let mut report = queues.report();
        report["research"] = self.research.counts();
        if let Some(queue) = &self.explanations {
            report["explanation"] = queue.counts();
        }
        if let Some(queue) = &self.papers {
            report["paper"] = queue.counts();
        }
        if let Some(queue) = &self.conversations {
            report["conversation"] = queue.counts();
        }
        Ok(json!({
            "queues":report,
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
        self.forget_run_projection(id);
        self.close_streams(id);
    }

    fn close_streams(&mut self, id: &str) {
        if let Some(streams) = self.streams.remove(id) {
            for stream in streams {
                let _ = stream.send(());
            }
        }
    }
    fn update(&mut self, update: Update) -> Value {
        match update {
            Update::ProofContinuation { .. }
            | Update::ProofFormalization { .. }
            | Update::ProofBudgetOrigin { .. } => {
                unreachable!("proof input reads run outside the session lock")
            }
            Update::ProofProvider {
                session,
                provider,
                api_key,
            } => {
                return match self.proof_provider(&session, &provider, api_key.as_deref()) {
                    Ok(value) => value,
                    Err(ReadError::Http(status, error)) => json!({"status":status,"error":error}),
                    Err(_) => json!({"failed":true}),
                };
            }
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
            Update::RunQueue { action } => return self.proof_queue(action),
            Update::ConversationQueue { action, owner } => {
                let Some(queue) = &self.conversations else {
                    return json!({"error":"服务暂时不可用。"});
                };
                let owner = digest(&owner);
                return match action.as_str() {
                    "stop" | "forget" => {
                        queue.stop_owner(&owner, action == "stop");
                        json!({"value":true})
                    }
                    _ => json!({"error":"服务暂时不可用。"}),
                };
            }
            Update::PaperQueue {
                action,
                owner,
                run_id,
            } => {
                let Some(queue) = &self.papers else {
                    return json!({"value":false});
                };
                let owner = digest(&owner);
                let value = match action.as_str() {
                    "beginDelete" => queue.begin_delete(&owner, run_id.as_deref()),
                    "endDelete" => {
                        queue.end_delete(&owner);
                        true
                    }
                    "stop" => {
                        queue.stop(&owner);
                        true
                    }
                    _ => false,
                };
                return json!({"value":value});
            }
            Update::ExplanationQueue { request } => {
                return match (&self.explanations, &self.settings) {
                    (Some(queue), Some(settings)) => {
                        queue.dispatch(request, &settings.context["explanation"])
                    }
                    _ => json!({"status":503,"error":"服务暂时不可用。"}),
                };
            }
            Update::Quota { action } => {
                let Some(settings) = &self.settings else {
                    return json!({"failed":true});
                };
                let Some(root) = settings.context["dataRoot"].as_str() else {
                    return json!({"failed":true});
                };
                return action
                    .apply(
                        Path::new(root),
                        &settings.context["quota"],
                        chrono::Utc::now().timestamp_millis(),
                    )
                    .unwrap_or_else(|_| json!({"failed":true}));
            }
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
                self.install(settings, sessions);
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
                let Some(root) = self
                    .settings
                    .as_ref()
                    .and_then(|s| s.context["dataRoot"].as_str())
                else {
                    self.forget(&id);
                    return json!({"failed":true});
                };
                let root = PathBuf::from(root);
                if self.revoke(&root, &id).is_err() {
                    return json!({"failed":true});
                }
            }
            Update::RunActions { owner, id, actions } => {
                self.run_actions
                    .entry(owner)
                    .or_default()
                    .insert(id, actions);
            }
            Update::FormalizationLive { live } => self.formalization_live = live,
            Update::Runs { owner, version } => self.wake_runs(&owner, &version),
        }
        true.into()
    }
}
fn proof_owner(sessions: &Sessions, session_id: &str) -> Result<String, ReadError> {
    let settings = sessions
        .settings
        .as_ref()
        .ok_or(ReadError::Http(503, "服务暂时不可用。"))?;
    let session = sessions
        .active
        .get(session_id)
        .ok_or(ReadError::Http(401, "会话已过期，请刷新页面。"))?;
    Ok(match (&settings.auth, &session.account) {
        (None, _) => session_id.to_owned(),
        (Some(_), Some(account)) => format!("account:{}", account.id),
        (Some(_), None) => return Err(ReadError::Http(401, "请先登录。")),
    })
}

fn proof_input_reply(result: Result<Value, ReadError>) -> Value {
    match result {
        Ok(value) => value,
        Err(ReadError::Http(status, error)) => json!({"status":status,"error":error}),
        Err(_) => json!({"failed":true}),
    }
}

/// The sole writer waits for the acknowledgement before publishing a creation or a revocation.
pub fn listen(
    path: &Path,
    data: std::path::PathBuf,
    sessions: Arc<Mutex<Sessions>>,
    trajectories: Arc<crate::trajectory::Trajectories>,
) -> io::Result<()> {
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
                let answer = match update {
                    Update::ProofContinuation { session, selection } => {
                        let owner = proof_owner(&sessions.lock().unwrap(), &session);
                        proof_input_reply(owner.and_then(|owner| {
                            crate::proof_continuation::freeze(
                                &data,
                                &digest(&owner),
                                &trajectories,
                                selection,
                            )
                        }))
                    }
                    Update::ProofFormalization { session, selection } => {
                        let owner = proof_owner(&sessions.lock().unwrap(), &session);
                        proof_input_reply(owner.and_then(|owner| {
                            crate::proof_formalization::freeze(&data, &digest(&owner), selection)
                        }))
                    }
                    Update::ProofBudgetOrigin { session, selection } => {
                        let owner = proof_owner(&sessions.lock().unwrap(), &session);
                        proof_input_reply(owner.and_then(|owner| {
                            crate::proof_budget_origin::check(&data, &owner, selection)
                        }))
                    }
                    update => sessions.lock().unwrap().update(update),
                };
                if writeln!(conn.get_mut(), "{answer}").is_err() {
                    break;
                }
                line.clear();
            }
            let mut sessions = sessions.lock().unwrap();
            let explanations = sessions.explanations.take();
            let papers = sessions.papers.take();
            let conversations = sessions.conversations.take();
            let publications = std::mem::take(&mut sessions.publications);
            let providers = sessions.providers.take();
            *sessions = Sessions::with_providers(providers);
            sessions.explanations = explanations;
            sessions.papers = papers;
            sessions.conversations = conversations;
            sessions.publications = publications;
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
#[path = "session_startup.rs"]
mod startup;
pub use browser::{BrowserRequest, Reply, RequestScope};

#[path = "explanation_admission.rs"]
mod explanation_admission;
#[path = "paper_admission.rs"]
mod paper_admission;
pub use explanation_admission::ExplanationInput;

#[path = "provider_check.rs"]
pub(super) mod provider_check;
#[path = "provider_credentials.rs"]
mod provider_credentials;

#[path = "account_delete.rs"]
pub mod account_delete;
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

#[path = "formalization_write/admission.rs"]
mod formalization_admission;
