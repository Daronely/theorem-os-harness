//! Browser session endpoints. The same active set backs Rust and the remaining service routes.
use super::*;
use crate::session_http as storage;
use subtle::ConstantTimeEq;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RequestScope {
    OwnedRead,
    ResearchRead,
    ResearchWrite,
    ModulePlan,
    CreateJob,
    ControlJob,
    AdminMaintenance,
    AdminRead,
    AdminAccounts,
}

pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub cookies: Vec<String>,
    pub owner: Option<String>,
    pub worker_image: Option<String>,
}
impl Reply {
    fn error(code: u16, msg: &str) -> Self {
        Self {
            status: code,
            body: json!({"error":msg}),
            cookies: vec![],
            owner: None,
            worker_image: None,
        }
    }
}
pub struct BrowserRequest<'a> {
    pub root: &'a Path,
    pub cookies: &'a str,
    pub ip: &'a str,
    pub secure: bool,
    pub now: i64,
    pub runs: bool,
    pub logout_csrf: Option<&'a str>,
}
pub(super) fn cookie(name: &str, value: &str, age: i64, secure: bool) -> String {
    format!(
        "{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={age}{}",
        if secure { "; Secure" } else { "" }
    )
}
pub(super) fn session_cookie(session: &Session, settings: &Settings, secure: bool) -> String {
    let email = settings.auth.is_some();
    let anonymous = email && session.account.is_none();
    let max_age = if email && !anonymous {
        365 * 24 * 3600
    } else if anonymous {
        settings.ttl.min(3_600_000) / 1000
    } else {
        settings.ttl / 1000
    };
    cookie(
        if anonymous {
            "theoremos_bootstrap"
        } else {
            "theoremos_session"
        },
        &session.id,
        max_age,
        secure,
    )
}
impl Sessions {
    pub(super) fn revoke(&mut self, root: &Path, id: &str) -> Result<(), ReadError> {
        self.forget(id);
        if self.settings.as_ref().is_some_and(|s| s.auth.is_none()) {
            crate::research_projects::forget_owner(root, id)?;
            if let Some(publications) = self.publications.upgrade() {
                publications.delete_owner(id)?;
            }
        }
        storage::remove(root, id)
    }
    pub(super) fn cookie_identity(
        &mut self,
        root: &Path,
        cookies: &str,
    ) -> Result<Option<Session>, ReadError> {
        self.cookie_identity_mode(root, cookies, false)
    }
    pub(super) fn cookie_identity_mode(
        &mut self,
        root: &Path,
        cookies: &str,
        deleting: bool,
    ) -> Result<Option<Session>, ReadError> {
        let get = |name: &str| {
            cookies.split(';').map(str::trim).find_map(|s| {
                s.split_once('=')
                    .filter(|(k, _)| *k == name)
                    .map(|(_, v)| v)
            })
        };
        let mut primary = get("theoremos_session")
            .and_then(|id| self.active.get(id))
            .cloned();
        let Some(auth) = self.settings.as_ref().and_then(|s| s.auth.as_ref()) else {
            return Ok(primary);
        };
        if let Some(active) = &primary
            && let Some(account) = &active.account
        {
            let stored = record(
                &root
                    .join("accounts")
                    .join(format!("{}.json", digest(account.login()))),
            )?;
            if let Some(stored) = stored.filter(|row| row["id"] == account.id) {
                if stored["deletionPending"] == true {
                    if deleting {
                        return Ok(primary);
                    }
                    // Retain the credential so its holder can retry an interrupted deletion.
                    primary = None;
                } else if auth.allowed(account.login(), &stored)? {
                    return Ok(primary);
                }
            }
            if let Some(active) = &primary {
                self.revoke(root, &active.id)?;
                primary = None;
            }
        }
        Ok(get("theoremos_bootstrap")
            .and_then(|id| self.active.get(id))
            .filter(|s| s.account.is_none())
            .cloned()
            .or(primary))
    }
    fn admit(&mut self, r: &BrowserRequest) -> Result<Session, ReadError> {
        self.visitors.retain(|_, (_, end)| *end > r.now);
        let cap = ReadError::Http(503, "当前会话数已满，请稍后重试。");
        if let Some((count, _)) = self.visitors.get(r.ip) {
            if *count >= 30 {
                return Err(ReadError::Http(
                    429,
                    "登录页面打开过于频繁，请十分钟后重试。",
                ));
            }
        } else if self.visitors.len() >= 2000 {
            return Err(ReadError::Http(429, "请求较多，请稍后重试。"));
        }
        let anonymous = self.active.values().filter(|s| s.account.is_none());
        if anonymous.clone().count() >= 200 || self.active.len() >= 2000 {
            if self.settings.as_ref().unwrap().auth.is_none() {
                return Err(cap);
            }
            let id = anonymous
                .min_by_key(|s| s.touched_at)
                .ok_or(cap)?
                .id
                .clone();
            self.revoke(r.root, &id)?;
        }
        self.visitors
            .entry(r.ip.into())
            .or_insert((0, r.now + 600_000))
            .0 += 1;
        Ok(Session {
            id: storage::random_token()?,
            csrf: storage::random_token()?,
            touched_at: r.now,
            account: None,
            password_reset_until: None,
        })
    }
    pub fn browser(&mut self, r: BrowserRequest) -> Result<Option<Reply>, ReadError> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        let email = settings.auth.is_some();
        let expired = self.expired(r.now);
        if !email && !self.native_only && !expired.is_empty() {
            return Ok(None);
        } // Anonymous runs have backend-owned cancellation and cleanup.
        for id in expired {
            self.revoke(r.root, &id)?;
        }
        let current = self.cookie_identity(r.root, r.cookies)?;
        let fresh = current.is_none();
        let mut session = match current {
            Some(s) => s,
            None if r.logout_csrf.is_some() => {
                return Ok(Some(Reply::error(401, "会话已过期，请刷新页面。")));
            }
            None => self.admit(&r)?,
        };
        let settings = self.settings.as_ref().unwrap();
        let owner = if email {
            session
                .account
                .as_ref()
                .map(|a| format!("account:{}", a.id))
        } else {
            Some(session.id.clone())
        };
        let draft_owner = digest(owner.as_deref().unwrap_or(&session.id));
        if let Some(csrf) = r.logout_csrf {
            if let Some(active) = self.active.get_mut(&session.id) {
                active.touched_at = r.now;
            }
            if csrf.len() != 64 || !bool::from(csrf.as_bytes().ct_eq(session.csrf.as_bytes())) {
                let mut denied = Reply::error(403, "会话校验失败，请刷新页面。");
                denied.owner = Some(draft_owner);
                return Ok(Some(denied));
            }
            if !email {
                session.touched_at = r.now;
                storage::save(r.root, &session.id, &session)?;
                let mut denied = Reply::error(404, "当前服务未启用登录。");
                denied.owner = Some(draft_owner);
                denied
                    .cookies
                    .push(session_cookie(&session, settings, r.secure));
                self.active.insert(session.id.clone(), session);
                return Ok(Some(denied));
            }
            self.revoke(r.root, &session.id)?;
            return Ok(Some(Reply {
                status: 200,
                body: json!({"ok":true}),
                owner: Some(draft_owner),
                worker_image: None,
                cookies: ["theoremos_session", "theoremos_bootstrap"]
                    .map(|name| cookie(name, "", 0, r.secure))
                    .into(),
            }));
        }
        session.touched_at = r.now;
        storage::save(r.root, &session.id, &session)?;
        let mut body = settings.context["base"].clone();
        body["csrfToken"] = json!(session.csrf);
        body["draftOwner"] = json!(draft_owner);
        body["auth"] = json!(if email { "email" } else { "none" });
        if record(&r.root.join("operations/maintenance.json"))?
            .is_some_and(|v| v["enabled"] == true)
        {
            body["maintenance"] = true.into();
        }
        if let Some(account) = &session.account {
            let mut view = json!({});
            let field = if account.fields.contains_key("username") {
                "username"
            } else {
                "email"
            };
            if let Some(value) = account.fields.get(field) {
                view[field] = value.clone();
            }
            if let Some(auth) = &settings.auth {
                let login = account.login();
                let stored = record(
                    &r.root
                        .join("accounts")
                        .join(format!("{}.json", digest(login))),
                )?
                .unwrap_or(Value::Null);
                let admin = auth.admins.contains(login);
                if admin {
                    view["admin"] = true.into()
                }
                if let Some(terms) = body.get("termsVersion")
                    && stored["termsVersion"] != *terms
                {
                    body["termsRequired"] = true.into()
                }
                view["passwordSet"] = storage::has_password(r.root, login)?.into();
                view["passwordResetAllowed"] = session
                    .password_reset_until
                    .is_some_and(|t| t > r.now)
                    .into();
                if stored["completionEmail"] == false {
                    view["completionEmail"] = false.into()
                }
                if !admin && let Some(limits) = settings.context.get("quota") {
                    body["quota"] = storage::quota(r.root, &account.id, limits, r.now)?;
                }
                let overrides = &settings.context["accountUrls"][&account.id];
                let providers = body["providers"].as_array_mut().unwrap();
                for provider in providers.iter_mut() {
                    if let Some(id) = provider["id"].as_str()
                        && let Some(url) = overrides[id].as_str()
                    {
                        provider["baseUrl"] = url.into();
                    }
                }
                if admin && let Some(ids) = settings.context["adminKeyIds"].as_array() {
                    let configured = settings.context["base"]["providers"].as_array().unwrap();
                    let server_keys = ids
                        .iter()
                        .filter(|id| {
                            providers.iter().zip(configured).any(|(p, default)| {
                                p["id"] == **id && p["baseUrl"] == default["baseUrl"]
                            })
                        })
                        .collect::<Vec<_>>();
                    if !server_keys.is_empty() {
                        view["serverKeys"] = json!(server_keys);
                    }
                }
                if settings.context["vault"] == true {
                    view["keyVault"] = true.into();
                    let keys = storage::saved_keys(r.root, &account.id, providers)?;
                    if !keys.is_empty() {
                        view["savedKeys"] = keys.into()
                    }
                }
            }
            body["account"] = view;
        }
        if r.runs
            && let Some(id) = owner
        {
            body["runs"] = self.run_view(r.root, &id)?;
        }
        let cookies = if fresh || !email {
            vec![session_cookie(&session, settings, r.secure)]
        } else {
            vec![]
        };
        let worker_image = settings.context["workerImage"].as_str().map(str::to_owned);
        self.active.insert(session.id.clone(), session);
        Ok(Some(Reply {
            status: 200,
            body,
            cookies,
            worker_image,
            owner: None,
        }))
    }
}

pub struct CommunityAccess {
    pub reply: Reply,
    pub credential: Option<(Option<String>, Actor)>,
}
impl Sessions {
    pub fn begin_community(
        &mut self,
        root: &Path,
        cookies: &str,
        csrf: &str,
        bearer: Option<(&str, bool)>,
        secure: bool,
        now: i64,
    ) -> Result<Option<CommunityAccess>, ReadError> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        let email = settings.auth.is_some();
        if let Some((token, allowed)) = bearer {
            let actor = token_actor(root, token)?;
            if allowed {
                if !crate::community_account::writable(root)? {
                    return Err(ReadError::Http(503, "服务正在维护，社区暂不接收修改。"));
                }
                return Ok(Some(CommunityAccess {
                    reply: Reply {
                        status: 200,
                        body: Value::Null,
                        owner: None,
                        cookies: vec![],
                        worker_image: None,
                    },
                    credential: Some((None, actor)),
                }));
            }
            return Err(ReadError::Http(
                403,
                "Agent 令牌不能执行这个操作，请在网页上完成。",
            ));
        }
        // Local previews own runs, so their scheduler performs expired-owner cleanup.
        // Refuse their expired cookies here even before that periodic cleanup.
        if email {
            for id in self.expired(now) {
                self.revoke(root, &id)?;
            }
        }
        let Some(mut session) = self.cookie_identity(root, cookies)? else {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        };
        if now.saturating_sub(session.touched_at) > self.settings.as_ref().unwrap().ttl {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        let login = session.account.as_ref().map(|a| a.login());
        let owner = if email {
            session
                .account
                .as_ref()
                .map(|a| format!("account:{}", a.id))
        } else {
            Some(session.id.clone())
        };
        let key = digest(owner.as_deref().unwrap_or(&session.id));
        let header = Some(key.clone());
        session.touched_at = now;
        self.active.insert(session.id.clone(), session.clone());
        let mut reply = Reply {
            status: 200,
            body: Value::Null,
            owner: header,
            worker_image: None,
            cookies: vec![],
        };
        let mut fail = |status, msg| {
            reply.status = status;
            reply.body = json!({"error":msg});
        };
        if csrf.len() != 64 || !bool::from(csrf.as_bytes().ct_eq(session.csrf.as_bytes())) {
            fail(403, "会话校验失败，请刷新页面。");
            return Ok(Some(CommunityAccess {
                reply,
                credential: None,
            }));
        }
        let settings = self.settings.as_ref().unwrap();
        if !email {
            reply
                .cookies
                .push(session_cookie(&session, settings, secure));
        }
        storage::save(root, &session.id, &session)?;
        let writable = crate::community_account::writable(root)?;
        if !writable || owner.is_none() {
            if !writable {
                fail(503, "服务正在维护，社区暂不接收修改。");
            } else {
                fail(401, "请先登录。");
            }
            return Ok(Some(CommunityAccess {
                reply,
                credential: None,
            }));
        }
        let admin = settings
            .auth
            .as_ref()
            .zip(login)
            .is_some_and(|(a, login)| a.admins.contains(login));
        Ok(Some(CommunityAccess {
            reply,
            credential: Some((Some(session.id), Actor { key, admin })),
        }))
    }
    pub fn begin_request(
        &mut self,
        root: &Path,
        cookies: &str,
        csrf: &str,
        secure: bool,
        scope: RequestScope,
    ) -> Result<(Reply, String), ReadError> {
        let now = chrono::Utc::now().timestamp_millis();
        let settings = self
            .settings
            .as_ref()
            .ok_or(ReadError::Http(503, "服务暂时不可用。"))?;
        let ttl = settings.ttl;
        let email = settings.auth.is_some();
        if email {
            for id in self.expired(now) {
                self.revoke(root, &id)?;
            }
        }
        let mut session = self
            .cookie_identity(root, cookies)?
            .filter(|s| now.saturating_sub(s.touched_at) <= ttl)
            .ok_or(ReadError::Http(401, "会话已过期，请刷新页面。"))?;
        let settings = self.settings.as_ref().unwrap();
        let owner = if email {
            session
                .account
                .as_ref()
                .map(|v| format!("account:{}", v.id))
        } else {
            Some(session.id.clone())
        };
        let mut reply = Reply {
            status: 200,
            body: Value::Null,
            cookies: vec![],
            owner: Some(digest(owner.as_deref().unwrap_or(&session.id))),
            worker_image: None,
        };
        session.touched_at = now;
        self.active.insert(session.id.clone(), session.clone());
        let admin = matches!(
            scope,
            RequestScope::AdminMaintenance | RequestScope::AdminRead | RequestScope::AdminAccounts
        );
        let status = if !matches!(
            scope,
            RequestScope::AdminRead | RequestScope::OwnedRead | RequestScope::ResearchRead
        ) && (csrf.len() != 64
            || !bool::from(csrf.as_bytes().ct_eq(session.csrf.as_bytes())))
        {
            Some((403, "会话校验失败，请刷新页面。"))
        } else {
            if !email {
                reply
                    .cookies
                    .push(session_cookie(&session, settings, secure));
            }
            storage::save(root, &session.id, &session)?;
            if owner.is_none() && !admin {
                Some((401, "请先登录。"))
            } else if !matches!(scope, RequestScope::ModulePlan | RequestScope::ResearchRead)
                && let Some(version) = settings.context["base"]["termsVersion"].as_str()
                && let Some(account) = &session.account
                && record(&super::challenges::at(root, "accounts", account.login()))?
                    .is_none_or(|v| v["termsVersion"] != version)
            {
                Some((428, "使用条款已更新，请先确认后继续。"))
            } else if admin
                && !settings
                    .auth
                    .as_ref()
                    .zip(session.account.as_ref())
                    .is_some_and(|(auth, account)| auth.admins.contains(account.login()))
            {
                Some((403, "需要管理员账号。"))
            } else if scope == RequestScope::CreateJob
                && record(&root.join("operations/maintenance.json"))?
                    .is_some_and(|v| v["enabled"] == true)
            {
                Some((
                    503,
                    "服务正在维护，暂不接收新任务；已有任务会继续，历史与下载仍可使用。",
                ))
            } else if scope == RequestScope::CreateJob && !crate::community_account::writable(root)?
            {
                Some((503, "存储空间暂时不足，请稍后重试。"))
            } else if scope == RequestScope::ResearchWrite
                && !crate::community_account::writable(root)?
            {
                Some((503, "服务暂不接收研究修改，请稍后重试。"))
            } else {
                None
            }
        };
        if let Some((status, msg)) = status {
            reply.status = status;
            reply.body = json!({"error":msg});
        }
        Ok((reply, session.id))
    }
    pub fn has_checker(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| s.context["base"]["precheck"] == true)
    }
    pub fn admission_current(
        &mut self,
        root: &Path,
        cookies: &str,
        id: &str,
        now: i64,
    ) -> Result<bool, ReadError> {
        let ttl = self.settings.as_ref().map_or(0, |s| s.ttl);
        Ok(self
            .cookie_identity(root, cookies)?
            .is_some_and(|s| s.id == id && now.saturating_sub(s.touched_at) <= ttl))
    }
    pub fn current(&mut self, root: &Path, cookies: &str, id: &str) -> Result<bool, ReadError> {
        Ok(self
            .cookie_identity(root, cookies)?
            .is_some_and(|s| s.id == id))
    }
}
