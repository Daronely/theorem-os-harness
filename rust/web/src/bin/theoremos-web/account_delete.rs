//! Keep a confirmed deletion pending while the workbench releases the account's work.
use super::{Reply, browser::cookie, challenges::at, digest, record};
use crate::{
    App, ErrBox, ReadError, Resp, api_json, field, read_json, record_file, run_share_lock,
    run_shares, run_write,
};
use hyper::{Request, body::Incoming};
use serde_json::{Value, json};
use std::{fs, io, path::Path, sync::Arc, time::Duration};

type Result<T> = std::result::Result<T, ReadError>;
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");
const SIGN_IN: ReadError = ReadError::Http(401, "请先登录。");
const DISABLED: ReadError = ReadError::Http(404, "当前服务未启用登录。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "账号工作清理尚未完成，请稍后重试。");

struct Account {
    id: String,
    login: String,
}

impl Account {
    fn owner(&self) -> String {
        format!("account:{}", self.id)
    }

    fn pending(&self, data: &Path) -> Result<bool> {
        Ok(record(&at(data, "accounts", &self.login))?
            .is_some_and(|stored| stored["id"] == self.id && stored["deletionPending"] == true))
    }
}

fn begin(app: &App, cookies: &str, id: &str, body: Value) -> Result<Account> {
    let mut sessions = app.sessions.lock().unwrap();
    let ttl = sessions.settings.as_ref().ok_or(UNAVAILABLE)?.ttl;
    let now = chrono::Utc::now().timestamp_millis();
    let account = sessions
        .cookie_identity_mode(&app.data, cookies, true)?
        .filter(|session| session.id == id && now.saturating_sub(session.touched_at) <= ttl)
        .ok_or(EXPIRED)?
        .account
        .ok_or(SIGN_IN)?;
    let login = account.login();
    let path = at(&app.data, "accounts", login);
    let mut saved = record(&path)?
        .filter(|row| row["id"] == account.id)
        .ok_or(EXPIRED)?;
    let confirmation = ["login", "username", "email"]
        .into_iter()
        .find_map(|key| body.get(key).filter(|value| !value.is_null()));
    if !confirmation.and_then(Value::as_str).is_some_and(|value| {
        value
            .trim_matches(theoremos_lean::declarations::whitespace)
            .to_lowercase()
            == login
    }) {
        return Err(ReadError::Http(
            400,
            if saved["username"].is_string() {
                "请输入当前账号的用户名以确认删除。"
            } else {
                "请输入当前账号的邮箱以确认删除。"
            },
        ));
    }
    if saved["deletionPending"] != true {
        saved["deletionPending"] = true.into();
        record_file::write_record(&path, &saved)?;
    }
    let ids = sessions
        .active
        .values()
        .filter(|session| {
            session
                .account
                .as_ref()
                .is_some_and(|actor| actor.id == account.id)
        })
        .map(|session| session.id.clone())
        .collect::<Vec<_>>();
    for id in ids {
        sessions.close_streams(&id);
    }
    sessions.challenges.invalidate(login);
    Ok(Account {
        login: login.to_owned(),
        id: account.id,
    })
}

fn remove_dir(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(fs::File::open(path.parent().unwrap())?.sync_all()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn remove_owner(data: &Path, owner_dir: &Path) -> Result<()> {
    let _guard = run_share_lock::lock(data)?;
    for child in ["runs", "retired-runs"] {
        let runs = match fs::read_dir(owner_dir.join(child)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in runs {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                run_shares::retire_index(data, &entry.path())?;
            }
        }
    }
    remove_dir(owner_dir)
}

fn finish(app: &App, account: &Account) -> Result<()> {
    if !account.pending(&app.data)? {
        return Ok(());
    }
    let owner = account.owner();
    let key = digest(&owner);
    let explanations = app
        .sessions
        .lock()
        .unwrap()
        .explanations
        .clone()
        .ok_or(UNAVAILABLE)?;
    if !app.papers.begin_delete(&key, None) {
        return Err(ReadError::Http(409, "账号正在删除。"));
    }
    if !explanations.begin_owner_delete(&key) {
        app.papers.end_delete(&key);
        return Err(ReadError::Http(409, "账号正在删除。"));
    }
    let result = (|| {
        if app.upstream.is_none() {
            let _sessions = app.sessions.lock().unwrap();
            crate::research_projects::forget_owner(&app.data, &owner)?;
        }
        app.conversations.stop_owner(&key, false);
        if let Some(queue) = &app.formalizations {
            queue.forget_owner(&key);
        }
        let owner_dir = app.data.join("owners").join(&key);
        remove_owner(&app.data, &owner_dir)?;
        app.trajectories.forget_owner(&owner_dir);
        let mut sessions = app.sessions.lock().unwrap();
        if let Some(queue) = &app.publications {
            queue.delete_owner(&owner)?;
        }
        crate::vault::change(&app.data, &account.id, crate::vault::Change::RemoveAccount)?;
        if let Some(quota) = sessions
            .settings
            .as_ref()
            .and_then(|s| s.context.get("quota"))
        {
            crate::quota::forget(
                &app.data,
                &account.id,
                Some(&account.login),
                quota,
                chrono::Utc::now().timestamp_millis(),
            )?;
        }
        // Keep the account pending until the password and all credentials are removed.
        remove_credential(&at(&app.data, "passwords", &account.login))?;
        sessions.revoke_account(&app.data, &account.id)?;
        remove_credential(&at(&app.data, "accounts", &account.login))?;
        sessions.challenges.invalidate(&account.login);
        sessions.forget_run_projection(&owner);
        Ok(())
    })();
    explanations.end_run_delete(&key, "");
    app.papers.end_delete(&key);
    result
}

fn remove_credential(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(fs::File::open(path.parent().unwrap())?.sync_all()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

async fn complete(app: &Arc<App>, account: Account) -> Result<()> {
    if !account.pending(&app.data)? {
        return Ok(());
    }
    crate::proof_scheduler::Scheduler::stop_owner(app, &digest(&account.owner())).await?;
    if let Some(socket) = &app.upstream {
        // The compatibility dispatcher owns its active jobs and serializes its project writes.
        let response = tokio::time::timeout(
            Duration::from_secs(30),
            run_write::dispatch(
                &socket.with_file_name("jobs.sock"),
                "/delete-account",
                json!({"login":account.login,"accountId":account.id}),
            ),
        )
        .await;
        if !matches!(response, Ok(Ok((200, ref body))) if body["cleaned"] == true) {
            return Err(UNAVAILABLE);
        }
    }
    let service = app.clone();
    tokio::task::spawn_blocking(move || finish(&service, &account))
        .await
        .map_err(|error| ReadError::Invalid(error.to_string()))?
}

pub async fn recover(app: &Arc<App>) {
    let pending = match super::admin_accounts::accounts(&app.data) {
        Ok(accounts) => accounts,
        Err(error) => {
            eprintln!("[web_account_delete_recovery_failed] {error:?}");
            return;
        }
    };
    for account in pending
        .into_iter()
        .filter(|account| account["deletionPending"] == true)
    {
        let login = super::admin_accounts::login(&account);
        if let Some(id) = account["id"].as_str().filter(|id| !id.is_empty())
            && !login.is_empty()
        {
            let _change = app.account_changes.lock().await;
            let result = complete(
                app,
                Account {
                    id: id.into(),
                    login: login.into(),
                },
            )
            .await;
            if let Err(error) = result {
                eprintln!("[web_account_delete_recovery_failed] {error:?}");
            }
        }
    }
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
        .filter_map(|cookie| cookie.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let service = app.clone();
    let credential = cookies.clone();
    let gate = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let gate = sessions
            .auth_gate_mode(&service.data, &credential, &csrf, true)?
            .ok_or(if service.gated { UNAVAILABLE } else { DISABLED })?;
        if gate.reply.status == 200
            && sessions
                .active
                .get(&gate.id)
                .is_none_or(|session| session.account.is_none())
        {
            return Err(SIGN_IN);
        }
        Ok(gate)
    })
    .await?;
    let gate = match gate {
        Ok(gate) if gate.reply.status == 200 => gate,
        Ok(gate) => return app.finish_reply(gate.reply, accept).await,
        Err(error) => return api_json(Err(error), accept),
    };
    let body = match read_json(&mut req).await {
        Ok(body) => body,
        Err(error) => return api_json(Err(error), accept),
    };
    let _change = app.account_changes.lock().await;
    let service = app.clone();
    let account =
        tokio::task::spawn_blocking(move || begin(&service, &cookies, &gate.id, body)).await?;
    match account {
        Ok(account) => {
            if let Err(error) = complete(app, account).await {
                return api_json(Err(error), accept);
            }
        }
        Err(error) => return api_json(Err(error), accept),
    }
    let reply = Reply {
        status: 200,
        body: json!({"deleted":true}),
        cookies: ["theoremos_session", "theoremos_bootstrap"]
            .map(|kind| cookie(kind, "", 0, app.secure))
            .to_vec(),
        owner: None,
        worker_image: None,
    };
    app.finish_reply(reply, accept).await
}
