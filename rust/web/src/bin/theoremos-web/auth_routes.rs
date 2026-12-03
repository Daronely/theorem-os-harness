//! Credentials use the same account files, scrypt parameters and session registry as the hosted workbench.
use super::{
    browser::{cookie, session_cookie},
    challenges::{self, at, hex, unhex, uuid},
    *,
};
use crate::session_http as store;
use rand::{Rng, RngCore, rngs::OsRng};
use regex::Regex;
use std::sync::LazyLock;
use subtle::ConstantTimeEq;

type Result<T> = std::result::Result<T, ReadError>;
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");
const SIGN_IN: ReadError = ReadError::Http(401, "请先登录。");
const SUSPENDED: ReadError = ReadError::Http(403, "这个账号目前无法使用，请联系支持。");
const CLOSED: ReadError =
    ReadError::Http(403, "这个邮箱还没有内测资格。请先申请内测，通过后再登录。");
const AUTH_DISABLED: ReadError = ReadError::Http(404, "当前服务未启用登录。");
const SMTP_ERROR: ReadError = ReadError::Http(502, "验证码邮件发送失败，请稍后重试。");
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)+$").unwrap()
});
static USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_-]{2,31}$").unwrap());
pub(super) fn normalize(value: &Value, email_only: bool) -> Result<String> {
    let value = value
        .as_str()
        .unwrap_or_default()
        .trim_matches(theoremos_lean::declarations::whitespace)
        .to_lowercase();
    if email_only || value.contains('@') {
        if value.len() > 254 || !EMAIL.is_match(&value) {
            return Err(ReadError::Http(400, "请输入有效的邮箱地址。"));
        }
    } else if !USER.is_match(&value) {
        return Err(ReadError::Http(
            400,
            "用户名需为 3–32 位，以字母开头，仅包含字母、数字、下划线或连字符。",
        ));
    }
    Ok(value)
}
fn wrong(login: &str) -> ReadError {
    ReadError::Http(
        401,
        if login.contains('@') {
            "邮箱或密码不正确。"
        } else {
            "账号或密码不正确。"
        },
    )
}
fn password(root: &Path, login: &str) -> Result<Option<Value>> {
    Ok(record(&at(root, "passwords", login))?.filter(|r| {
        r["algorithm"] == "scrypt"
            && unhex(&r["salt"], 16).is_some()
            && unhex(&r["digest"], 64).is_some()
    }))
}
fn derive(pw: &str, salt: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 64];
    scrypt::scrypt(
        pw.as_bytes(),
        salt,
        &scrypt::Params::new(15, 8, 1, 64).expect("valid Node scrypt parameters"),
        &mut out,
    )
    .expect("fixed output length");
    out
}
fn matches(value: &str, record: &Option<Value>) -> bool {
    let salt = record
        .as_ref()
        .and_then(|r| unhex(&r["salt"], 16))
        .unwrap_or_else(|| vec![0; 16]);
    let expected = record
        .as_ref()
        .and_then(|r| unhex(&r["digest"], 64))
        .unwrap_or_else(|| vec![0; 64]);
    let same = derive(value, &salt).ct_eq(&expected);
    record.is_some() && bool::from(same)
}
fn terms(ctx: &Value, body: &Value, account: &mut Value, now: i64) -> Result<bool> {
    let Some(version) = ctx["base"]["termsVersion"]
        .as_str()
        .filter(|s| !s.is_empty())
    else {
        return Ok(false);
    };
    if account["termsVersion"] == version {
        return Ok(false);
    }
    if body["terms"] != true {
        return Err(ReadError::Http(400, "请先阅读并同意使用条款与隐私说明。"));
    }
    if body["termsVersion"] != version {
        return Err(ReadError::Http(
            428,
            "使用条款已更新，请刷新页面后重新确认。",
        ));
    }
    account["termsVersion"] = version.into();
    account["termsAt"] = store::millis(now).into();
    Ok(true)
}
fn allowed(s: &Sessions, login: &str, account: &Value) -> Result<bool> {
    s.settings
        .as_ref()
        .and_then(|s| s.auth.as_ref())
        .ok_or(AUTH_DISABLED)?
        .allowed(login, account)
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
pub struct Gate {
    pub id: String,
    pub reply: Reply,
}
fn key_provider(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/api/auth/keys/")?;
    let valid = (1..=40).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    valid.then_some(id)
}
pub fn handles(route: &str, method: &str) -> bool {
    if matches!(method, "PUT" | "DELETE") && key_provider(route).is_some() {
        return true;
    }
    matches!(
        (route, method),
        (
            "/api/auth/captcha"
                | "/api/auth/code"
                | "/api/auth/verify"
                | "/api/auth/password/login"
                | "/api/auth/terms",
            "POST"
        ) | ("/api/auth/account" | "/api/auth/password", "PATCH")
    )
}
impl Sessions {
    /// Hosted job milestones and administrator changes share the account writer with HTTP.
    pub(super) fn account_update(
        &mut self,
        action: &str,
        login: &str,
        data: &Value,
    ) -> Result<Value> {
        let settings = self.settings.as_ref().ok_or(AUTH_DISABLED)?;
        let root = Path::new(settings.context["dataRoot"].as_str().ok_or(AUTH_DISABLED)?);
        let path = at(root, "accounts", login);
        if action == "delete" {
            for file in [at(root, "passwords", login), path] {
                match fs::remove_file(file) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
            self.challenges.invalidate(login);
            return Ok(Value::Null);
        }
        let Some(mut account) = record(&path)? else {
            if action == "milestone" {
                return Ok(Value::Null);
            }
            return Err(ReadError::Http(404, "账号不存在。"));
        };
        match action {
            "suspend" => {
                if data["suspended"] == true {
                    if settings
                        .auth
                        .as_ref()
                        .is_some_and(|a| a.admins.contains(login))
                    {
                        return Err(ReadError::Http(400, "管理员账号不能暂停。"));
                    }
                    if account["suspendedAt"].is_null() {
                        account["suspendedAt"] = store::millis(now()).into();
                        if data["cleanupRequired"] == true {
                            account["suspensionCleanupPending"] = true.into();
                        }
                    }
                    self.challenges.invalidate(login);
                } else {
                    let fields = account.as_object_mut().unwrap();
                    fields.remove("suspendedAt");
                    fields.remove("suspensionCleanupPending");
                }
            }
            "milestone" => {
                let field = data["field"]
                    .as_str()
                    .filter(|s| matches!(*s, "firstRunAt" | "firstAcceptedAt"))
                    .ok_or_else(|| ReadError::Invalid("web_milestone_invalid".into()))?;
                if account["id"] != data["id"] || !account[field].is_null() {
                    return Ok(Value::Null);
                }
                account[field] = data["at"].clone();
            }
            _ => return Err(ReadError::Invalid("web_account_action_invalid".into())),
        }
        store::write_record(&path, &account)?;
        Ok(account)
    }
    pub fn auth_gate(&mut self, root: &Path, cookies: &str, csrf: &str) -> Result<Option<Gate>> {
        let Some(settings) = &self.settings else {
            return Ok(None);
        };
        if settings.auth.is_none() {
            return Ok(None);
        }
        let at = now();
        for id in self.expired(at) {
            self.revoke(root, &id)?;
        }
        let mut session = self.cookie_identity(root, cookies)?.ok_or(EXPIRED)?;
        let owner = session
            .account
            .as_ref()
            .map(|a| format!("account:{}", a.id))
            .unwrap_or_else(|| session.id.clone());
        let mut reply = Reply {
            status: 200,
            body: Value::Null,
            cookies: vec![],
            owner: Some(digest(&owner)),
            worker_image: None,
        };
        session.touched_at = at;
        self.active.insert(session.id.clone(), session.clone());
        if !bool::from(csrf.as_bytes().ct_eq(session.csrf.as_bytes())) {
            reply.status = 403;
            reply.body = json!({"error":"会话校验失败，请刷新页面。"});
        } else {
            store::save(root, &session.id, &session)?;
        }

        Ok(Some(Gate {
            id: session.id,
            reply,
        }))
    }
    fn rotate(
        &mut self,
        root: &Path,
        prior: &Session,
        account: &Value,
        email_verified: bool,
        secure: bool,
        reply: &mut Reply,
    ) -> Result<Value> {
        let id = account["id"]
            .as_str()
            .ok_or_else(|| ReadError::Invalid("web_account_invalid".into()))?;
        let (kind, login) = if let Some(u) = account["username"].as_str() {
            ("username", u)
        } else {
            (
                "email",
                account["email"]
                    .as_str()
                    .ok_or_else(|| ReadError::Invalid("web_account_invalid".into()))?,
            )
        };
        let identity = json!({(kind):login});
        let settings = self.settings.as_ref().unwrap();
        if let Some(quota) = settings.context.get("quota") {
            restore_quota(root, quota, id, login)?;
        }
        let at = now();
        let next = Session {
            id: store::random_token()?,
            csrf: store::random_token()?,
            touched_at: at,
            account: Some(Account {
                id: id.into(),
                fields: identity.as_object().unwrap().clone(),
            }),
            password_reset_until: email_verified.then_some(at + 600_000),
        };
        let cookies = vec![
            session_cookie(&next, settings, secure),
            cookie("theoremos_bootstrap", "", 0, secure),
        ];
        self.revoke(root, &prior.id)?;
        store::save(root, &next.id, &next)?;
        let out = json!({"account":identity,"csrfToken":next.csrf});
        self.active.insert(next.id.clone(), next);
        reply.cookies = cookies;
        Ok(out)
    }
}
fn restore_quota(root: &Path, limits: &Value, id: &str, login: &str) -> Result<()> {
    let usage = at(root, "usage", id);
    let rec = record(&usage)?.unwrap_or(Value::Null);
    let end = rec["windowEnd"].as_i64().or_else(|| {
        rec["windowStart"]
            .as_i64()
            .map(|s| s + limits["windowHours"].as_i64().unwrap_or(24) * 3_600_000)
    });
    if rec["schema"] == "theorem-os.web-usage.v1" && end.is_some_and(|t| t > now()) {
        return Ok(());
    }
    // A retained record can only have been created after the shared identity key was persisted.
    let Some(policy) = record(&root.join("usage-policy/identity.json"))? else {
        return Ok(());
    };
    let key = unhex(&policy["secret"], 32)
        .ok_or_else(|| ReadError::Invalid("web_quota_identity_invalid".into()))?;
    let identity = hex(&challenges::hmac(
        &key,
        &format!("theorem-os.quota.v1\n{login}"),
    ));
    let retained = root.join("usage-retained").join(format!("{identity}.json"));
    if let Some(old) = record(&retained)? {
        if old["expiresAt"].as_i64().is_some_and(|t| t > now()) {
            store::write_record(
                &usage,
                &json!({"schema":"theorem-os.web-usage.v1","accountId":id,"windowStart":old["windowStart"],"windowEnd":old["expiresAt"],"counts":old["counts"]}),
            )?;
        }
        fs::remove_file(retained)?;
    }
    Ok(())
}
pub struct Action<'a> {
    pub mail_socket: &'a Path,
    pub sessions: &'a Mutex<Sessions>,
    pub root: &'a Path,
    pub cookies: &'a str,
    pub secure: bool,
    pub id: &'a str,
    pub route: &'a str,
    pub method: &'a str,
    pub ip: &'a str,
    pub body: &'a Value,
}
impl Action<'_> {
    fn lock(&self) -> Result<(std::sync::MutexGuard<'_, Sessions>, Session)> {
        let mut s = self.sessions.lock().unwrap();
        let session = s
            .cookie_identity(self.root, self.cookies)?
            .filter(|a| a.id == self.id)
            .ok_or(EXPIRED)?;
        let settings = s.settings.as_ref().unwrap();
        let ttl = if session.account.is_none() {
            settings.ttl.min(3_600_000)
        } else {
            settings.ttl
        };
        if now() - session.touched_at > ttl {
            return Err(EXPIRED);
        }
        Ok((s, session))
    }
    fn saved_key(&self, s: &Sessions, session: &Session, provider: &str) -> Result<Value> {
        use crate::vault::{self, Change};
        let account = session.account.as_ref().ok_or(SIGN_IN)?;
        let ctx = &s.settings.as_ref().unwrap().context;
        if ctx["vault"] != true {
            return Err(ReadError::Http(404, "当前服务未启用保存 Key。"));
        }
        let mut providers = ctx["base"]["providers"]
            .as_array()
            .ok_or_else(|| ReadError::Invalid("web_providers_invalid".into()))?
            .clone();
        for p in &mut providers {
            if let Some(url) = p["id"]
                .as_str()
                .and_then(|id| ctx["accountUrls"][&account.id][id].as_str())
            {
                p["baseUrl"] = url.into();
            }
        }
        if self.method == "PUT" {
            let record = record(&at(self.root, "accounts", account.login()))?.ok_or(SIGN_IN)?;
            if let Some(terms) = ctx["base"]["termsVersion"].as_str()
                && record["termsVersion"] != terms
            {
                return Err(ReadError::Http(428, "使用条款已更新，请先确认后继续。"));
            }
            let url = providers
                .iter()
                .find(|p| p["id"] == provider)
                .and_then(|p| p["baseUrl"].as_str())
                .ok_or(ReadError::Http(400, "请选择可用的服务商"))?;
            let key = self.body["apiKey"]
                .as_str()
                .filter(|v| {
                    self.body.as_object().is_some_and(|o| o.len() == 1)
                        && (8..=4096).contains(&v.len())
                        && v.bytes().all(|b| (0x21..=0x7e).contains(&b))
                })
                .ok_or(ReadError::Http(400, "请填写有效的 API Key。"))?;
            vault::change(self.root, &account.id, Change::Save { provider, url, key })?;
        } else {
            vault::change(self.root, &account.id, Change::Remove(provider))?;
        }
        Ok(json!({"savedKeys":vault::list(self.root,&account.id,&providers)?}))
    }
    pub fn execute(&self, reply: &mut Reply) -> Result<Value> {
        let root = self.root;
        let ip = self.ip;
        let body = self.body;
        let (mut s, session) = self.lock()?;
        let account = |login: &str| record(&at(root, "accounts", login));
        if let Some(provider) = key_provider(self.route) {
            return self.saved_key(&s, &session, provider);
        }
        match self.route {
            "/api/auth/captcha" => s.challenges.captcha(ip, now()),
            "/api/auth/code" => {
                s.challenges.spend_captcha(ip, body, now())?;
                let email = normalize(&body["email"], true)?;
                let stored = account(&email)?.unwrap_or(Value::Null);
                if !allowed(&s, &email, &stored)? {
                    return Err(if stored["suspendedAt"].is_string() {
                        SUSPENDED
                    } else {
                        CLOSED
                    });
                }
                let dispatch = s.challenges.begin_send(&email, now())?;
                let auth = s.settings.as_ref().unwrap().auth.as_ref().unwrap();
                let (smtp, from) = (auth.smtp_url.clone(), auth.from.clone());
                drop(s);
                let code = format!("{:06}", OsRng.gen_range(0..1_000_000));
                let delivered = super::mail::send(&smtp, &from, &email, &code, self.mail_socket);
                let mut s = self.sessions.lock().unwrap();
                let active = s.challenges.finish_send(&email, &dispatch);
                if delivered.is_err() {
                    s.challenges.failed_mail += 1;
                    s.challenges.last_failed_mail = Some(store::millis(now()));
                    eprintln!("[smtp_delivery_failed] verification code delivery failed");
                    return Err(SMTP_ERROR);
                }
                let current = account(&email)?.unwrap_or(Value::Null);
                if !active || !allowed(&s, &email, &current)? || current["id"] != stored["id"] {
                    return Err(CLOSED);
                }
                s.challenges.sent(&email, &code, now());
                Ok(json!({"email":email,"expiresInSeconds":600,"resendAfterSeconds":60}))
            }
            "/api/auth/verify" => {
                let email = normalize(&body["email"], true)?;
                s.challenges.verify(&email, &body["code"], now())?;
                let current = account(&email)?;
                if !allowed(&s, &email, current.as_ref().unwrap_or(&Value::Null))? {
                    return Err(CLOSED);
                }
                let new = current.is_none();
                let mut current = match current {
                    Some(a) => a,
                    None => json!({"email":email,"id":uuid()?,"createdAt":store::millis(now())}),
                };
                if terms(
                    &s.settings.as_ref().unwrap().context,
                    body,
                    &mut current,
                    now(),
                )? || new
                {
                    store::write_record(&at(root, "accounts", &email), &current)?;
                }
                s.rotate(root, &session, &current, true, self.secure, reply)
            }
            "/api/auth/password/login" => {
                let value = ["login", "username", "email"]
                    .iter()
                    .map(|k| &body[k])
                    .find(|v| !v.is_null())
                    .unwrap_or(&Value::Null);
                let login = normalize(value, false)?;
                if !s
                    .challenges
                    .allow(format!("password-ip:{ip}"), 20, 3_600_000, now())
                    || !s
                        .challenges
                        .allow(format!("password-email:{login}"), 5, 3_600_000, now())
                {
                    return Err(ReadError::Http(
                        429,
                        if login.contains('@') {
                            "密码尝试过多，请一小时后再试，或使用邮箱验证码登录。"
                        } else {
                            "密码尝试过多，请一小时后再试。"
                        },
                    ));
                }
                let pw = body["password"]
                    .as_str()
                    .filter(|v| v.len() <= 256)
                    .ok_or_else(|| wrong(&login))?;
                let old = account(&login)?.unwrap_or(Value::Null);
                let prior = password(root, &login)?;
                drop(s);
                let ok = matches(pw, &prior);
                let (mut s, session) = self.lock()?;
                let mut current = account(&login)?.ok_or_else(|| wrong(&login))?;
                if !ok
                    || old["id"] != current["id"]
                    || !allowed(&s, &login, &current)?
                    || prior != password(root, &login)?
                {
                    return Err(wrong(&login));
                }
                let dirty = terms(
                    &s.settings.as_ref().unwrap().context,
                    body,
                    &mut current,
                    now(),
                )?;
                let first = current["username"].is_string() && current["firstLoginAt"].is_null();
                if first {
                    current["firstLoginAt"] = store::millis(now()).into();
                }
                if dirty || first {
                    store::write_record(&at(root, "accounts", &login), &current)?;
                }
                s.rotate(root, &session, &current, false, self.secure, reply)
            }
            _ => {
                let who = session.account.as_ref().ok_or(SIGN_IN)?;
                let login = who.login();
                let mut current = account(login)?.ok_or(SIGN_IN)?;
                match self.route {
                    "/api/auth/terms" => {
                        if terms(
                            &s.settings.as_ref().unwrap().context,
                            body,
                            &mut current,
                            now(),
                        )? {
                            store::write_record(&at(root, "accounts", login), &current)?;
                        }
                        Ok(json!({"ok":true}))
                    }
                    "/api/auth/account" => {
                        let enabled = body["completionEmail"]
                            .as_bool()
                            .ok_or(ReadError::Http(400, "设置格式不正确。"))?;
                        if enabled {
                            if current["email"].is_null() {
                                return Err(ReadError::Http(
                                    400,
                                    "用户名账号未绑定邮箱，无法开启邮件提醒。",
                                ));
                            }
                            current.as_object_mut().unwrap().remove("completionEmail");
                        } else {
                            current["completionEmail"] = false.into();
                        }
                        store::write_record(&at(root, "accounts", login), &current)?;
                        Ok(json!({"completionEmail":enabled}))
                    }
                    "/api/auth/password" => {
                        let pw = body["password"]
                            .as_str()
                            .filter(|v| v.encode_utf16().count() >= 12 && v.len() <= 256)
                            .ok_or(ReadError::Http(400, "密码至少 12 位且不超过 256 字节。"))?;
                        if !s.challenges.allow(
                            format!("password-change:{login}"),
                            5,
                            3_600_000,
                            now(),
                        ) {
                            return Err(ReadError::Http(429, "密码修改过于频繁，请一小时后再试。"));
                        }
                        let is_email = current["email"].is_string();
                        let reset =
                            is_email && session.password_reset_until.is_some_and(|t| t > now());
                        let prior = password(root, login)?;
                        drop(s);
                        if !(reset
                            || prior.is_some()
                                && body["currentPassword"]
                                    .as_str()
                                    .is_some_and(|pw| matches(pw, &prior)))
                        {
                            return Err(ReadError::Http(
                                403,
                                if is_email {
                                    "请输入当前密码；忘记密码请用邮箱验证码重新登录后设置。"
                                } else {
                                    "请输入当前密码；忘记密码请联系管理员。"
                                },
                            ));
                        }
                        let mut salt = [0; 16];
                        OsRng.fill_bytes(&mut salt);
                        let digest = derive(pw, &salt);
                        let (mut s, mut active) = self.lock()?;
                        if reset && active.password_reset_until.is_none_or(|t| t <= now()) {
                            return Err(EXPIRED);
                        }
                        if password(root, login)? != prior {
                            return Err(ReadError::Http(409, "密码已变更，请刷新页面后重试。"));
                        }
                        store::write_record(
                            &at(root, "passwords", login),
                            &json!({"algorithm":"scrypt","salt":hex(&salt),"digest":hex(&digest)}),
                        )?;
                        active.password_reset_until = None;
                        s.active.insert(active.id.clone(), active.clone());
                        let mut outcome = store::save(root, &active.id, &active);
                        let others: Vec<_> = s
                            .active
                            .values()
                            .filter(|v| {
                                v.id != active.id
                                    && v.account.as_ref().is_some_and(|a| a.id == who.id)
                            })
                            .map(|v| v.id.clone())
                            .collect();
                        for id in others {
                            let revoked = s.revoke(root, &id);
                            if outcome.is_ok() {
                                outcome = revoked;
                            }
                        }
                        outcome?;
                        Ok(json!({"passwordSet":true}))
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}
