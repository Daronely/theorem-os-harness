//! Account suspension and the administrator's account and allowlist view.
use super::{ReadError, Sessions, auth::normalize, digest, hex_id, record};
use crate::{
    App, ErrBox, Resp, api_json, field, identity::RequestScope, read_json, run_write, session_http,
};
use hyper::{Request, body::Incoming};
use icu_collator::Collator;
use icu_locale_core::Locale;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, io, path::Path, sync::Arc};

type Result<T> = std::result::Result<T, ReadError>;
const MISSING: ReadError = ReadError::Http(404, "账号不存在。");
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");
const INVALID: ReadError = ReadError::Http(400, "请检查账号与暂停状态。");
const CHANGED: ReadError = ReadError::Http(409, "账号状态已变更，请重新读取。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "账号工作清理尚未完成，请稍后重试。");

pub(super) fn accounts(root: &Path) -> Result<Vec<Value>> {
    let dir = match fs::read_dir(root.join("accounts")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(error) => return Err(error.into()),
    };
    let mut paths = dir
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    let mut accounts = Vec::new();
    for path in paths {
        if path.extension().is_some_and(|x| x == "json")
            && path
                .file_stem()
                .and_then(|s| s.to_str())
                .is_some_and(hex_id)
            && let Some(account) = record(&path)?.filter(|v| !v.is_null())
        {
            accounts.push(account);
        }
    }
    Ok(accounts)
}
pub(super) fn login(account: &Value) -> &str {
    account["username"]
        .as_str()
        .or_else(|| account["email"].as_str())
        .unwrap_or("")
}
fn present(value: &Value) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty())
}

impl Sessions {
    fn admin_overview(&self, root: &Path) -> Result<Value> {
        let settings = self.settings.as_ref().ok_or(EXPIRED)?;
        let auth = settings.auth.as_ref().ok_or(EXPIRED)?;
        let admitted = auth.allowlist_entries()?;
        let accounts = accounts(root)?;
        let names: HashSet<_> = accounts.iter().map(login).collect();
        let locale: Locale = self
            .locale()
            .parse()
            .map_err(|_| ReadError::Invalid("web_admin_locale_invalid".into()))?;
        let collator = Collator::try_new(locale.into(), Default::default())
            .map_err(|e| ReadError::Invalid(e.to_string()))?;
        let mut allowlist: Vec<_> = admitted.iter().collect();
        allowlist.sort_by(|a, b| collator.compare(a.0, b.0));
        let entries=allowlist.into_iter().map(|(email,source)| json!({"email":email,"source":source,"account":names.contains(email.as_str())})).collect::<Vec<_>>();
        let total = admitted
            .keys()
            .map(String::as_str)
            .chain(names.iter().copied())
            .collect::<HashSet<_>>()
            .len();
        let mut counts = [total, 0, 0, 0];
        let limits = settings.context.get("quota").filter(|v| v.is_object());
        let now = chrono::Utc::now().timestamp_millis();
        let mut users = Vec::new();
        for account in &accounts {
            let login = login(account);
            let admin = auth.admins.contains(login);
            let suspended = present(&account["suspendedAt"]);
            let allowed = account["deletionPending"] != true
                && (admin
                    || !suspended
                        && (if login.contains('@') {
                            auth.signup == "open" || admitted.contains_key(login)
                        } else {
                            present(&account["username"])
                        }));
            let mut entry = json!({"admin":admin,"allowed":allowed});
            let key = if account.get("username").is_some() {
                "username"
            } else {
                "email"
            };
            if let Some(v) = account.get(key) {
                entry[key] = v.clone();
            }
            for key in ["createdAt", "firstRunAt", "firstAcceptedAt"] {
                if present(&account[key]) {
                    entry[key] = account[key].clone();
                }
            }
            if suspended {
                entry["suspended"] = true.into();
            }
            if !admin && let Some(limits) = limits {
                let used = session_http::quota(
                    root,
                    account["id"]
                        .as_str()
                        .ok_or_else(|| ReadError::Invalid("web_account_id_missing".into()))?,
                    limits,
                    now,
                )?;
                entry["usage"] = json!({"research":used["runs"]["used"],"formalizations":used["formalizations"]["used"],"explanations":used["explanations"]["used"]});
            }
            users.push(entry);
            if !present(&account["username"]) || present(&account["firstLoginAt"]) {
                counts[1] += 1;
                if present(&account["firstRunAt"]) {
                    counts[2] += 1;
                    if present(&account["firstAcceptedAt"]) {
                        counts[3] += 1;
                    }
                }
            }
        }
        users.sort_by(|a, b| {
            collator.compare(
                b["createdAt"].as_str().unwrap_or(""),
                a["createdAt"].as_str().unwrap_or(""),
            )
        });
        let steps = ["allowlisted", "logged_in", "submitted", "accepted"]
            .into_iter()
            .enumerate()
            .map(|(i, step)| {
                let mut row = json!({"step":step,"count":counts[i]});
                if i > 0 && counts[i - 1] > 0 {
                    row["ofPrevious"] =
                        json!((counts[i] as f64 / counts[i - 1] as f64 * 1000.).round() / 10.);
                }
                row
            })
            .collect::<Vec<_>>();
        let mut result = json!({"allowlist":entries,"accounts":users,"funnel":steps,"editable":auth.allowlist_file.is_some(),"signup":auth.signup});
        if let Some(limits) = limits {
            result["quota"] = json!({"windowHours":limits["windowHours"],"limits":{"research":limits["runs"],"formalizations":limits["formalizations"],"explanations":limits["explanations"]}});
        }
        Ok(result)
    }

    pub(super) fn revoke_account(&mut self, root: &Path, id: &str) -> Result<()> {
        // A failed disk removal can outlive its in-memory session. Retry it before restoring access.
        let mut ids: HashSet<String> = self
            .active
            .values()
            .filter(|s| s.account.as_ref().is_some_and(|a| a.id == id))
            .map(|s| s.id.clone())
            .collect();
        let entries = match fs::read_dir(root.join("sessions")) {
            Ok(entries) => Some(entries),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        for entry in entries.into_iter().flatten() {
            let path = entry?.path();
            if path.extension().is_some_and(|s| s == "json")
                && path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(hex_id)
                && let Some(session) = record(&path)?
                && session["account"]["id"] == id
                && let Some(key) = session["id"].as_str().filter(|s| hex_id(s))
            {
                ids.insert(key.to_owned());
            }
        }
        let mut failure = None;
        for id in ids {
            if let Err(e) = self.revoke(root, &id) {
                failure = Some(e);
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

// The scheduler keeps the actual cancellation handles. Keep the account suspended until it has
// acknowledged their cleanup, including when an administrator retries after the socket was down.
async fn change(app: &Arc<App>, cookies: String, session: String, body: Value) -> Result<Value> {
    let value = ["login", "username", "email"]
        .into_iter()
        .find_map(|k| body.get(k).filter(|v| !v.is_null()))
        .ok_or(INVALID)?;
    if !value.is_string() {
        return Err(INVALID);
    }
    let suspended = body["suspended"].as_bool().ok_or(INVALID)?;
    let login = normalize(value, false)?;
    let _change = app.account_changes.lock().await;
    let service = app.clone();
    let target = login.clone();
    let credential = (cookies.clone(), session.clone());
    let (id, cleanup) = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.current(&service.data, &credential.0, &credential.1)? {
            return Err(EXPIRED);
        }
        let record = if suspended {
            sessions.account_update(
                "suspend",
                &target,
                &json!({"suspended":true,"cleanupRequired":true}),
            )?
        } else {
            record(&super::challenges::at(&service.data, "accounts", &target))?.ok_or(MISSING)?
        };
        let id = record["id"].as_str().ok_or(MISSING)?.to_owned();
        let cleanup = record["suspensionCleanupPending"] == true;
        if present(&record["suspendedAt"]) {
            sessions.revoke_account(&service.data, &id)?;
            if let Some(queue) = &service.formalizations {
                queue.suspend_owner(&digest(&format!("account:{id}")))?;
            }
        }
        Ok((id, cleanup))
    })
    .await
    .map_err(|e| ReadError::Invalid(e.to_string()))??;
    if cleanup {
        crate::proof_scheduler::Scheduler::stop_owner(app, &digest(&format!("account:{id}")))
            .await?;
        if let Some(socket) = &app.upstream {
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(60),
                run_write::dispatch(
                    &socket.with_file_name("jobs.sock"),
                    "/suspend",
                    json!({"login":login,"accountId":id}),
                ),
            )
            .await;
            if !matches!(response,Ok(Ok((200,v))) if v["stopped"]==true) {
                return Err(UNAVAILABLE);
            }
        } else {
            let owner = digest(&format!("account:{id}"));
            app.papers.stop(&owner);
            app.conversations.stop_owner(&owner, true);
            let explanations = app
                .sessions
                .lock()
                .unwrap()
                .explanations
                .clone()
                .ok_or(UNAVAILABLE)?;
            explanations.stop_owner(&owner)?;
        }
    }
    let service = app.clone();
    tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.current(&service.data, &cookies, &session)? {
            return Err(EXPIRED);
        }
        let path = super::challenges::at(&service.data, "accounts", &login);
        let mut stored = record(&path)?.ok_or(MISSING)?;
        if stored["id"] != id {
            return Err(CHANGED);
        }
        if !suspended {
            sessions.account_update("suspend", &login, &json!({"suspended":false}))?;
        } else if cleanup {
            stored
                .as_object_mut()
                .ok_or(CHANGED)?
                .remove("suspensionCleanupPending");
            session_http::write_record(&path, &stored)?;
        }
        sessions.admin_overview(&service.data)
    })
    .await
    .map_err(|e| ReadError::Invalid(e.to_string()))?
}

pub async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    accept: &str,
) -> std::result::Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let read = req.method() == "GET";
    let allowlist = req.uri().path() == "/api/admin/allowlist";
    let remove = req.method() == "DELETE";
    let service = app.clone();
    let credential = cookies.clone();
    let auth = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &credential,
            &csrf,
            service.secure,
            if read {
                RequestScope::AdminRead
            } else {
                RequestScope::AdminAccounts
            },
        )
    })
    .await?;
    let (mut reply, id) = match auth {
        Ok(v) => v,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status == 200 {
        let result = if read {
            let service = app.clone();
            tokio::task::spawn_blocking(move || {
                service
                    .sessions
                    .lock()
                    .unwrap()
                    .admin_overview(&service.data)
            })
            .await?
        } else {
            match read_json(&mut req).await {
                Ok(body) if allowlist => {
                    let service = app.clone();
                    tokio::task::spawn_blocking(move || {
                        let mut sessions = service.sessions.lock().unwrap();
                        if !sessions.current(&service.data, &cookies, &id)? {
                            return Err(EXPIRED);
                        }
                        sessions.update_allowlist(&service.data, &body, remove)?;
                        sessions.admin_overview(&service.data)
                    })
                    .await?
                }
                Ok(body) => change(app, cookies, id, body).await,
                Err(e) => Err(e),
            }
        };
        match result {
            Ok(body) => reply.body = body,
            Err(ReadError::Http(code, msg)) => {
                reply.status = code as u16;
                reply.body = json!({"error":msg});
            }
            Err(error) => return api_json(Err(error), accept),
        }
    }
    app.finish_reply(reply, accept).await
}
