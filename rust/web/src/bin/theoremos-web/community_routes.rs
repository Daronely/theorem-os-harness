//! Admit a public request, review only its Lean source on the private checker socket, then
//! revalidate credentials and quotas before atomically committing the reviewed input.
use super::{
    App, Community, ErrBox, ReadError,
    community::task_number,
    community_account, community_admission as journal, community_lock,
    identity::{self, Actor},
    session_http::millis,
};
use http_body_util::{BodyExt, Full};
use hyper::{Request, body::Bytes};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::net::UnixStream;

pub const TASKS: &str = "/api/community/tasks";
pub const SUBMISSIONS: &str = "/api/community/submissions";
type Result<T> = std::result::Result<T, Failure>;
pub struct Failure(pub u16, pub Value);
impl Failure {
    fn message(status: u16, message: &str) -> Self {
        Self(status, json!({"error":message}))
    }
    fn unavailable() -> Self {
        Self::message(503, "证明校验服务暂不可用。")
    }
    fn refusal(v: &Value) -> Self {
        Self(
            v["status"].as_u64().unwrap_or(500) as u16,
            json!({"error":v["error"]}),
        )
    }
}
impl From<ReadError> for Failure {
    fn from(e: ReadError) -> Self {
        match e {
            ReadError::Http(status, msg) => Self::message(status as u16, msg),
            ReadError::Invalid(msg) => {
                eprintln!("Community admission failed: {msg}");
                Self::message(500, "服务暂时不可用。")
            }
        }
    }
}

pub(super) async fn checker(socket: &Path, route: &str, body: Value) -> Result<Value> {
    let call = async {
        let stream = UnixStream::connect(socket).await?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let req = Request::post(route)
            .header("host", "localhost")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(&body)?)))?;
        let res = tx.send_request(req).await?;
        let status = res.status();
        let reply: Value = serde_json::from_slice(&res.collect().await?.to_bytes())?;
        Ok::<_, ErrBox>((status, reply))
    };
    // Docker create, isolated mathlib check and cleanup each have their own deadline.
    let (status, reply) = tokio::time::timeout(
        Duration::from_secs(if matches!(route, "/task" | "/check") {
            150
        } else {
            10
        }),
        call,
    )
    .await
    .ok()
    .and_then(|r| r.ok())
    .ok_or_else(Failure::unavailable)?;
    if status.is_success() {
        Ok(reply)
    } else {
        Err(Failure(status.as_u16(), reply))
    }
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    title: String,
    #[serde(default)]
    description: String,
    environment: String,
    #[serde(default)]
    prelude: String,
    statement: String,
    #[serde(default = "ten")]
    base_points: f64,
    #[serde(default)]
    tags: Vec<String>,
}
fn ten() -> f64 {
    10.
}
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
}
fn fits(s: &str, n: usize) -> bool {
    s.encode_utf16().count() <= n
}
fn label(s: &str) -> bool {
    fits(s, 64)
        && !s
            .chars()
            .any(|c| c.is_ascii_control() || c == '<' || c == '>')
}
impl Draft {
    fn parse(raw: Value, limit: usize) -> Result<Self> {
        let invalid = || Failure::message(400, "题目字段无效。");
        let mut draft: Self = serde_json::from_value(raw).map_err(|_| invalid())?;
        draft.title = trim(&draft.title).into();
        for tag in &mut draft.tags {
            *tag = trim(tag).into();
        }
        if draft.title.is_empty()
            || !fits(&draft.title, 120)
            || !fits(&draft.description, 4000)
            || !matches!(draft.environment.as_str(), "standard" | "mathlib")
            || !fits(&draft.prelude, limit)
            || draft.statement.is_empty()
            || !fits(&draft.statement, limit)
            || draft.base_points.fract() != 0.
            || !(1.0..=1000.0).contains(&draft.base_points)
            || draft.tags.len() > 6
            || !draft.tags.iter().all(|s| !s.is_empty() && label(s))
        {
            return Err(invalid());
        }
        Ok(draft)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Submission {
    task_id: String,
    source: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    harness: String,
}
impl Submission {
    fn parse(raw: Value, limit: usize) -> Result<Self> {
        let invalid = || Failure::message(400, "提交字段无效。");
        let mut input: Self = serde_json::from_value(raw).map_err(|_| invalid())?;
        input.model = trim(&input.model).into();
        input.harness = trim(&input.harness).into();
        if task_number(&input.task_id).is_none()
            || !fits(&input.source, limit * 2)
            || !label(&input.model)
            || !label(&input.harness)
        {
            return Err(invalid());
        }
        Ok(input)
    }
}
pub struct Access {
    pub app: Arc<App>,
    pub socket: PathBuf,
    pub cookies: String,
    pub session: Option<String>,
    pub token: Option<String>,
    pub actor: Actor,
}
impl Access {
    async fn locked<T: Send + 'static>(
        self: &Arc<Self>,
        action: impl FnOnce(&Community, i64, bool) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let access = self.clone();
        tokio::task::spawn_blocking(move || {
            let app = &access.app;
            let mut sessions = app.sessions.lock().unwrap();
            let _guard = community_lock::lock(&app.data).map_err(ReadError::from)?;
            let now = chrono::Utc::now().timestamp_millis();
            let db = journal::store(&app.data, now)?;
            if let Some(id) = journal::recover(&db)? {
                app.worker.as_ref().unwrap().wake(id);
            }
            if let Some(token) = &access.token {
                if identity::token_actor(&app.data, token)?.key != access.actor.key {
                    return Err(Failure::message(401, "Agent 令牌无效或已撤销。"));
                }
            } else if let Some(id) = &access.session
                && !sessions.admission_current(&app.data, &access.cookies, id, now)?
            {
                return Err(Failure::message(401, "会话已过期，请刷新页面。"));
            }
            if !community_account::writable(&app.data)? {
                return Err(Failure::message(503, "服务正在维护，社区暂不接收修改。"));
            }
            action(&db, now, sessions.has_checker())
        })
        .await
        .map_err(|e| Failure::from(ReadError::Invalid(e.to_string())))?
    }
    pub async fn admit(self: Arc<Self>, route: &str, raw: Value) -> Result<(u16, Value)> {
        if route == TASKS {
            self.publish(raw).await
        } else {
            self.submit(raw).await
        }
    }
    async fn publish(self: &Arc<Self>, raw: Value) -> Result<(u16, Value)> {
        let admin = self.actor.admin;
        let limit = self.app.limits["statementBytes"].as_u64().unwrap() as usize;
        let (draft, id) = self
            .locked(move |db, _, _| {
                if !admin {
                    return Err(Failure::message(403, "只有管理员可以发布社区题目。"));
                }
                Ok((Draft::parse(raw, limit)?, journal::next_task(db)?))
            })
            .await?;
        let spec = json!({
            "id":id, "environment":draft.environment, "prelude":draft.prelude, "statement":draft.statement,
        });
        let built = checker(&self.socket, "/task", spec).await?;
        self.locked(move |db, now, _| {
            let points = draft.base_points as u16;
            let mut task = serde_json::to_value(draft).map_err(ReadError::from)?;
            for k in ["module", "file", "source"] {
                task[k] = built[k].as_str().ok_or_else(Failure::unavailable)?.into();
            }
            task["basePoints"] = points.into();
            task["id"] = id.into();
            task["openedAt"] = millis(now).into();
            task["status"] = "open".into();
            task["submissions"] = 0.into();
            let public = db.public_task(&task, 0)?;
            let result = journal::publish(db, admin, task, community_account::activity_file(now)?)?;
            if result.get("error").is_some() {
                return Err(Failure::refusal(&result));
            }
            Ok((201, json!({"task":public})))
        })
        .await
    }
    async fn submit(self: &Arc<Self>, raw: Value) -> Result<(u16, Value)> {
        let key = self.actor.key.clone();
        let limit = self.app.limits["sourceBytes"].as_u64().unwrap() as usize;
        let (input,spec) = self.locked(move |db, now, checker| {
            if db.profile(&key)?.is_none() {
                return Err(Failure::message(409, "请先设置社区公开名称，排行榜和动态只显示公开名称。"));
            }
            if !checker {
                return Err(Failure::unavailable());
            }
            let input = Submission::parse(raw,limit)?;
            let task = journal::eligible_task(db, &key, &input.task_id, now)?
                .map_err(|refusal|Failure::refusal(&refusal))?;
            let spec = json!({
                "module":task["module"], "environment":task["environment"], "source":input.source,
            });
            Ok((input,spec))
        }).await?;
        checker(&self.socket, "/submission", spec).await?;
        let key = self.actor.key.clone();
        let worker = self.app.worker.clone().unwrap();
        self.locked(move |db, now, _| {
            // Published task modules are immutable. Status and per-owner limits can change during review.
            let input = serde_json::to_value(input).map_err(ReadError::from)?;
            let result = journal::enqueue(
                db,
                &key,
                input,
                now,
                community_account::activity_file(now)?,
                || Ok(String::new()),
            )?;
            if result.get("error").is_some() {
                return Err(Failure::refusal(&result));
            }
            let id = result["id"].as_str().ok_or_else(Failure::unavailable)?;
            worker.wake(id.into());
            Ok((
                202,
                db.read(&format!("{SUBMISSIONS}/{id}"), Some(&key), false)?,
            ))
        })
        .await
    }
}
