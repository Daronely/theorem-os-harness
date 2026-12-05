//! Workbench HTTP listener. Routes awaiting migration stream to the legacy service on a private Unix socket.
use http_body_util::{BodyExt, Full, combinators::UnsyncBoxBody};
use hyper::{
    Request, Response, Uri, Version,
    body::{Bytes, Incoming},
    header::{HeaderMap, HeaderName, HeaderValue},
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    env,
    error::Error,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, UnixStream},
    process::{Child, Command},
    signal::unix::{SignalKind, signal},
};
use url::Url;
#[path = "../../community.rs"]
mod community;
mod community_account;
#[path = "../../community_admission.rs"]
mod community_admission;
mod community_lean;
#[path = "../../community_lock.rs"]
mod community_lock;
mod community_routes;
mod community_worker;
mod conversations;
mod explanation_queue;
mod failed_explain;
#[path = "../../formalization_binding.rs"]
mod formalization_binding;
#[path = "../../formalization_confirmation.rs"]
mod formalization_confirmation;
mod formalization_queue;
mod formalization_reads;
mod formalization_write;
mod identity;
mod installed_library;
mod knowledge_reads;
mod language_worker;
mod login_return;
mod module_plans;
mod operations;
mod papers;
mod prechecks;
mod product;
mod proof_budget_origin;
mod proof_continuation;
mod proof_control;
mod proof_dispatch;
mod proof_download;
mod proof_execution;
mod proof_explanations;
mod proof_formalization;
mod proof_input;
#[path = "../../proof_message.rs"]
#[allow(dead_code)]
mod proof_message;
mod proof_notifications;
mod proof_policy;
mod proof_replay;
mod proof_scheduler;
mod proof_submit;
mod provider_config;
mod quota;
#[path = "../../record_file.rs"]
mod record_file;
mod research_asset_material;
mod research_asset_provenance;
mod research_asset_routes;
mod research_asset_usage;
mod research_asset_verify;
#[path = "../../research_assets.rs"]
mod research_assets;
mod research_configuration;
mod research_projects;
mod research_publication;
mod research_rates;
#[path = "../../run_admission.rs"]
mod run_admission;
mod run_archive;
mod run_delete;
#[path = "../../run_execution.rs"]
mod run_execution;
#[path = "../../run_lifecycle.rs"]
mod run_lifecycle;
mod run_observations;
#[path = "../../run_projection.rs"]
mod run_projection;
mod run_queue;
mod run_reads;
#[path = "../../run_share_lock.rs"]
mod run_share_lock;
mod run_shares;
#[path = "../../run_telemetry.rs"]
mod run_telemetry;
mod run_write;
mod session_http;
#[path = "../../static_files.rs"]
mod static_files;
mod trajectory;
mod trajectory_index;
mod vault;
mod workspace_catalog;
use community::{Community, ReadError};
use identity::{Identity, Sessions, run_list};
use static_files::StaticFiles;

type ErrBox = Box<dyn Error + Send + Sync>;
type Body = UnsyncBoxBody<Bytes, hyper::Error>;
type Resp = Response<Body>;
const PRIVATE_PEER: &str = "x-theoremos-socket-peer";
struct App {
    formalizations: Option<Arc<formalization_queue::Queue>>,
    public: Url,
    host: String,
    secure: bool,
    gated: bool,
    files: Mutex<StaticFiles>,
    static_root: PathBuf,
    frontend_build: Option<Value>,
    data: PathBuf,
    commit: Option<String>,
    worker_image: String,
    prechecks: Arc<prechecks::Queue>,
    publications: Option<Arc<research_publication::Queue>>,
    papers: Arc<papers::queue::Queue>,
    paper_pdf: papers::pdf::Pdf,
    proof_commands: proof_control::Commands,
    proof_scheduler: proof_scheduler::Scheduler,
    proof_helper: PathBuf,
    proof_socket: Option<PathBuf>,
    proof_submissions: tokio::sync::Mutex<()>,
    candidate_checks: research_projects::candidate_check::Checks,
    conversations: Arc<conversations::Store>,
    public_only: bool,
    upstream: Option<PathBuf>,
    limits: Value,
    worker: Option<community_worker::Worker>,
    community_checker: community_lean::Checker,
    trajectories: Arc<trajectory::Trajectories>,
    sessions: Arc<Mutex<Sessions>>,
    account_changes: tokio::sync::Mutex<()>,
    readiness: session_http::Readiness,
    proxy_ip: Option<HeaderName>,
    rates: Mutex<HashMap<String, (u16, Instant)>>,
}
fn full(bytes: impl Into<Bytes>) -> Body {
    Full::new(bytes.into())
        .map_err(|never| match never {})
        .boxed_unsync()
}
fn json(status: u16, body: Value) -> Resp {
    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .body(full(body.to_string()))
        .unwrap()
}
fn community_json(body: Value, accept: &str) -> Result<Resp, ErrBox> {
    json_text(body.to_string(), accept)
}
fn json_text(text: String, accept: &str) -> Result<Resp, ErrBox> {
    let encoding = if text.encode_utf16().count() >= 2048 {
        static_files::encoding(accept)
    } else {
        None
    };
    let reply = Response::builder().header("content-type", "application/json; charset=utf-8");
    let Some(encoding) = encoding else {
        return Ok(reply.body(full(text))?);
    };
    let mut bytes = Vec::new();
    if encoding == "br" {
        brotli::CompressorReader::new(text.as_bytes(), 4096, 4, 22).read_to_end(&mut bytes)?;
    } else {
        let mut sender = flate2::write::GzEncoder::new(bytes, flate2::Compression::new(6));
        sender.write_all(text.as_bytes())?;
        bytes = sender.finish()?;
    }
    Ok(reply
        .header("content-encoding", encoding)
        .header("vary", "Accept-Encoding")
        .body(full(bytes))?)
}
fn api_json(result: Result<Value, ReadError>, accept: &str) -> Result<Resp, ErrBox> {
    match result {
        Ok(body) => community_json(body, accept),
        Err(ReadError::Http(code, msg)) => Ok(error(code as u16, msg)),
        Err(ReadError::Invalid(e)) => Err(io::Error::other(e).into()),
    }
}
fn error(status: u16, message: &str) -> Resp {
    json(status, json!({"error":message}))
}
fn field<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers
        .get(name)
        .and_then(|s| s.to_str().ok())
        .unwrap_or("")
}
fn security(response: &mut Resp, secure: bool) {
    let h = response.headers_mut();
    if !h.contains_key("cache-control") {
        h.insert(
            "cache-control",
            HeaderValue::from_static("no-store, no-transform"),
        );
    }
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        ("x-robots-tag", "noindex, nofollow"),
        (
            "permissions-policy",
            "camera=(), microphone=(), geolocation=()",
        ),
        (
            "content-security-policy",
            "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
        ),
    ] {
        h.insert(k, HeaderValue::from_static(v));
    }
    if secure {
        h.insert(
            "strict-transport-security",
            HeaderValue::from_static("max-age=31536000"),
        );
    }
}
fn decode_path(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'%'
            && !bytes
                .get(i + 1..i + 3)
                .is_some_and(|tail| tail.iter().all(u8::is_ascii_hexdigit))
        {
            return None;
        }
    }
    percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()
        .map(|v| v.into_owned())
}
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = field(headers, "authorization");
    let mut parts = value.split_whitespace();
    match (parts.next(), parts.next(), parts.next()) {
        (Some("Bearer"), Some(token), None) if value.starts_with("Bearer") => Some(token),
        _ => None,
    }
}
async fn read_json(req: &mut Request<Incoming>) -> Result<Value, ReadError> {
    let content = field(req.headers(), "content-type")
        .split(';')
        .next()
        .unwrap_or("")
        .trim_end();
    if !content.eq_ignore_ascii_case("application/json") {
        return Err(ReadError::Http(415, "请求必须使用 JSON。"));
    }
    let mut bytes = Vec::new();
    while let Some(frame) = req.body_mut().frame().await {
        let frame = frame.map_err(|_| ReadError::Http(400, "请求已中断。"))?;
        if let Ok(data) = frame.into_data() {
            if bytes.len() + data.len() > 160 * 1024 {
                return Err(ReadError::Http(413, "请求内容过大。"));
            }
            bytes.extend_from_slice(&data);
        }
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
        .map_err(|_| ReadError::Http(400, "JSON 内容无效。"))
}
fn strip_connection_headers(headers: &mut HeaderMap) {
    let names: Vec<_> = headers
        .get_all("connection")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|s| HeaderName::from_bytes(s.trim().as_bytes()).ok())
        .collect();
    for name in names {
        headers.remove(name);
    }
    for name in [
        "connection",
        "proxy-connection",
        "keep-alive",
        "transfer-encoding",
        "upgrade",
        "te",
        "trailer",
        "proxy-authorization",
        "proxy-authenticate",
    ] {
        headers.remove(name);
    }
}
struct SessionStream {
    incoming: Incoming,
    revoked: tokio::sync::oneshot::Receiver<()>,
}
impl hyper::body::Body for SessionStream {
    type Data = Bytes;
    type Error = hyper::Error;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, Self::Error>>> {
        use std::{future::Future, pin::Pin, task::Poll};
        if Pin::new(&mut self.revoked).poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Pin::new(&mut self.incoming).poll_frame(cx)
    }
}
async fn forward(req: Request<Incoming>, socket: &Path, peer: IpAddr) -> Result<Resp, ErrBox> {
    forward_stream(req, socket, peer, None).await
}
async fn forward_stream(
    mut req: Request<Incoming>,
    socket: &Path,
    peer: IpAddr,
    revoked: Option<tokio::sync::oneshot::Receiver<()>>,
) -> Result<Resp, ErrBox> {
    let stream = match UnixStream::connect(socket).await {
        Ok(stream) => stream,
        Err(err) => {
            eprintln!("Workbench backend connection failed: {err}");
            return Ok(error(503, "服务暂时不可用。"));
        }
    };
    let (mut tx, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let uri = Uri::builder()
        .path_and_query(req.uri().path_and_query().map_or("/", |s| s.as_str()))
        .build()?;
    *req.uri_mut() = uri;
    *req.version_mut() = Version::HTTP_11;
    strip_connection_headers(req.headers_mut());
    req.headers_mut()
        .insert(PRIVATE_PEER, HeaderValue::from_str(&peer.to_string())?);
    let mut response = tx.send_request(req).await?;
    strip_connection_headers(response.headers_mut());
    if let Some(revoked) = revoked
        && response.status().is_success()
    {
        return Ok(response.map(|incoming| SessionStream { incoming, revoked }.boxed_unsync()));
    }
    Ok(response.map(|b| b.boxed_unsync()))
}
impl App {
    async fn finish_reply(&self, mut reply: identity::Reply, accept: &str) -> Result<Resp, ErrBox> {
        if let Some(image) = reply.worker_image {
            reply.body["runtime"] = self.readiness.probe(&image).await;
        }
        let mut response = community_json(reply.body, accept)?;
        *response.status_mut() = hyper::StatusCode::from_u16(reply.status)?;
        for cookie in reply.cookies {
            response
                .headers_mut()
                .append("set-cookie", HeaderValue::from_str(&cookie)?);
        }
        if let Some(owner) = reply.owner {
            response
                .headers_mut()
                .insert("x-theoremos-owner", HeaderValue::from_str(&owner)?);
        }
        Ok(response)
    }
    async fn settings_write(
        self: &Arc<Self>,
        mut req: Request<Incoming>,
        url: Url,
        accept: &str,
    ) -> Result<Resp, ErrBox> {
        let scope = if url.path() == "/api/admin/maintenance" {
            identity::RequestScope::AdminMaintenance
        } else {
            identity::RequestScope::ModulePlan
        };
        let cookies = req
            .headers()
            .get_all("cookie")
            .iter()
            .filter_map(|header| header.to_str().ok())
            .collect::<Vec<_>>()
            .join(";");
        let csrf = field(req.headers(), "x-csrf-token").to_owned();
        let app = self.clone();
        let initial_cookie = cookies.clone();
        let admission = tokio::task::spawn_blocking(move || {
            app.sessions.lock().unwrap().begin_request(
                &app.data,
                &initial_cookie,
                &csrf,
                app.secure,
                scope,
            )
        })
        .await?;
        let (mut reply, id) = match admission {
            Ok(admission) => admission,
            Err(error) => return api_json(Err(error), accept),
        };
        if reply.status != 200 {
            return self.finish_reply(reply, accept).await;
        }
        let body = if req.method() != "DELETE" {
            read_json(&mut req).await.map(Some)
        } else {
            Ok(None)
        };
        let result = match body {
            Err(error) => Err(error),
            Ok(body) => {
                let app = self.clone();
                let owner = reply.owner.clone().unwrap();
                tokio::task::spawn_blocking(move || {
                    let mut sessions = app.sessions.lock().unwrap();
                    if !sessions.current(&app.data, &cookies, &id)? {
                        return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                    }
                    if scope == identity::RequestScope::AdminMaintenance {
                        product::set_maintenance(&app.data, body.as_ref().unwrap_or(&Value::Null))
                    } else {
                        module_plans::write(&app.data, &owner, &url, body)
                    }
                })
                .await?
            }
        };
        match result {
            Ok(body) => reply.body = body,
            Err(ReadError::Http(code, message)) => {
                reply.status = code as u16;
                reply.body = json!({"error":message});
            }
            Err(error) => return api_json(Err(error), accept),
        }
        self.finish_reply(reply, accept).await
    }
    async fn community_write(
        self: &Arc<Self>,
        mut req: Request<Incoming>,
        path: String,
        peer: IpAddr,
        socket: Option<&Path>,
    ) -> Result<Resp, ErrBox> {
        let app = self.clone();
        let cookies = req
            .headers()
            .get_all("cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(";");
        let csrf = field(req.headers(), "x-csrf-token").to_owned();
        let token = bearer(req.headers()).map(str::to_owned);
        let initial_token = token.clone();
        let admission = matches!(
            path.as_str(),
            community_routes::TASKS | community_routes::SUBMISSIONS
        );
        let token_allowed = path == community_routes::SUBMISSIONS
            || community_account::task_action(&path)
                .is_some_and(|(_, a)| matches!(a, "claim" | "release"));
        let accept = field(req.headers(), "accept-encoding").to_owned();
        let initial = cookies.clone();
        let gate = tokio::task::spawn_blocking(move || {
            app.sessions.lock().unwrap().begin_community(
                &app.data,
                &initial,
                &csrf,
                initial_token.as_deref().map(|token| (token, token_allowed)),
                app.secure,
                chrono::Utc::now().timestamp_millis(),
            )
        })
        .await?;
        let mut access = match gate {
            Err(e) => return api_json(Err(e), &accept),
            Ok(None) if admission => return Ok(error(503, "服务暂时不可用。")),
            Ok(None) => {
                return match socket {
                    Some(socket) => forward(req, socket, peer).await,
                    None => Ok(error(401, "会话已过期，请刷新页面。")),
                };
            }
            Ok(Some(access)) => access,
        };
        if let Some((id, actor)) = access.credential {
            let result = match read_json(&mut req).await {
                Err(e) => Err(e),
                Ok(body) if admission => {
                    let gate = community_routes::Access {
                        app: self.clone(),
                        cookies,
                        session: id,
                        token,
                        actor,
                    };
                    let (status, body) = Arc::new(gate)
                        .admit(&path, body)
                        .await
                        .unwrap_or_else(|e| (e.0, e.1));
                    access.reply.status = status;
                    Ok(body)
                }
                Ok(body) => {
                    let app = self.clone();
                    tokio::task::spawn_blocking(move || {
                        let mut sessions = app.sessions.lock().unwrap();
                        if let Some(token) = token.as_deref() {
                            identity::token_actor(&app.data, token)?;
                        }
                        if let Some(id) = &id
                            && !sessions.current(&app.data, &cookies, id)?
                        {
                            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                        }
                        community_account::write(community_account::AccountWrite {
                            root: &app.data,
                            route: &path,
                            key: &actor.key,
                            admin: actor.admin,
                            now: chrono::Utc::now().timestamp_millis(),
                            locale: sessions.locale(),
                            limits: app.limits.clone(),
                            body: &body,
                            worker: app.worker.as_ref().unwrap(),
                        })
                    })
                    .await?
                }
            };
            match result {
                Ok(body) => access.reply.body = body,
                Err(ReadError::Http(code, message)) => {
                    access.reply.status = code as u16;
                    access.reply.body = json!({"error":message});
                }
                Err(err) => return api_json(Err(err), &accept),
            }
        }
        self.finish_reply(access.reply, &accept).await
    }
    async fn auth_write(
        self: &Arc<Self>,
        mut req: Request<Incoming>,
        route: String,
        peer: IpAddr,
        socket: Option<&Path>,
    ) -> Result<Resp, ErrBox> {
        let accept = field(req.headers(), "accept-encoding").to_owned();
        let cookies = req
            .headers()
            .get_all("cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .collect::<Vec<_>>()
            .join(";");
        let csrf = field(req.headers(), "x-csrf-token").to_string();
        let app = self.clone();
        let first = cookies.clone();
        let gate = tokio::task::spawn_blocking(move || {
            app.sessions
                .lock()
                .unwrap()
                .auth_gate(&app.data, &first, &csrf)
        })
        .await?;
        let mut gate = match gate {
            Ok(Some(gate)) => gate,
            Ok(None) => {
                return match socket {
                    Some(socket) => forward(req, socket, peer).await,
                    None => Ok(error(401, "会话已过期，请刷新页面。")),
                };
            }
            Err(e) => return api_json(Err(e), &accept),
        };
        if gate.reply.status != 200 {
            return self.finish_reply(gate.reply, &accept).await;
        }
        let method = req.method().clone();
        let body = if route == "/api/auth/captcha" || method == "DELETE" {
            Ok(Value::Null)
        } else {
            read_json(&mut req).await
        };
        let body = match body {
            Ok(body) => body,
            Err(e) => return api_json(Err(e), &accept),
        };
        let app = self.clone();
        let ip = self.client_ip(req.headers(), peer);
        // Node's default crypto pool admitted four simultaneous 32 MiB password derivations.
        static PASSWORD_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
        let password_slot = if route.starts_with("/api/auth/password") {
            Some(PASSWORD_SLOTS.acquire().await?)
        } else {
            None
        };
        let reply = tokio::task::spawn_blocking(move || {
            let _password_slot = password_slot;
            let result = identity::auth::Action {
                sessions: &app.sessions,
                root: &app.data,
                cookies: &cookies,
                secure: app.secure,
                id: &gate.id,
                route: &route,
                method: method.as_str(),
                ip: &ip,
                body: &body,
            }
            .execute(&mut gate.reply);
            match result {
                Ok(body) => gate.reply.body = body,
                Err(ReadError::Http(status, msg)) => {
                    gate.reply.status = status as u16;
                    gate.reply.body = json!({"error":msg});
                }
                Err(e) => return Err(e),
            }
            Ok(gate.reply)
        })
        .await?;
        match reply {
            Ok(r) => self.finish_reply(r, &accept).await,
            Err(e) => api_json(Err(e), &accept),
        }
    }
    fn client_ip(&self, headers: &HeaderMap, peer: IpAddr) -> String {
        self.proxy_ip
            .as_ref()
            .and_then(|header| headers.get(header))
            .and_then(|s| s.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(64).collect())
            .unwrap_or_else(|| peer.to_string())
    }
    fn rate(&self, headers: &HeaderMap, peer: IpAddr) -> Option<Resp> {
        let key = self.client_ip(headers, peer);
        let now = Instant::now();
        let mut rates = self.rates.lock().unwrap();
        rates.retain(|_, (_, until)| *until > now);
        if !rates.contains_key(&key) && rates.len() >= 2000 {
            return Some(error(429, "请求较多，请稍后重试。"));
        }
        let rate = rates
            .entry(key)
            .or_insert((0, now + Duration::from_secs(60)));
        rate.0 = rate.0.saturating_add(1);
        if rate.0 <= 600 {
            return None;
        }
        let mut response = error(429, "请求过于频繁，请稍后重试。");
        response.headers_mut().insert(
            "retry-after",
            HeaderValue::from(rate.1.saturating_duration_since(now).as_secs() + 1),
        );
        response.headers_mut().insert(
            "x-theoremos-rate-limit-scope",
            HeaderValue::from_static("api"),
        );
        Some(response)
    }
    async fn handle(
        self: Arc<Self>,
        req: Request<Incoming>,
        peer: SocketAddr,
    ) -> Result<Resp, Infallible> {
        let mut response = match self.route(req, peer.ip()).await {
            Ok(r) => r,
            Err(e) => {
                eprintln!("web request failed: {e}");
                error(500, "服务暂时不可用。")
            }
        };
        security(&mut response, self.secure);
        Ok(response)
    }
    async fn route(
        self: &Arc<Self>,
        mut req: Request<Incoming>,
        peer: IpAddr,
    ) -> Result<Resp, ErrBox> {
        let target = req.uri().to_string();
        let upstream = self.upstream.as_deref();
        if target == "/healthz" {
            let mut status = json!({"ok":true});
            if let Some(commit) = &self.commit {
                status["commit"] = json!(commit);
            }
            return Ok(json(200, status));
        }
        if target == "/readyz" && req.method() == "GET" {
            return self.product_status(true).await;
        }
        if field(req.headers(), "host") != self.host {
            return Ok(error(403, "访问地址与服务配置不一致。"));
        }
        let origin = self.public.origin().ascii_serialization();
        if req
            .headers()
            .get_all("origin")
            .iter()
            .any(|v| !v.is_empty() && v.as_bytes() != origin.as_bytes())
        {
            return Ok(error(403, "跨站请求已拒绝。"));
        }
        let Ok(url) = self.public.join(&target) else {
            return Ok(error(403, "访问地址无效。"));
        };
        if url.origin() != self.public.origin() {
            return Ok(error(403, "访问地址无效。"));
        }
        let Some(path) = decode_path(url.path()) else {
            return Ok(error(400, "访问地址无效。"));
        };
        if url.path().starts_with("/api/") {
            if let Some(limited) = self.rate(req.headers(), peer) {
                return Ok(limited);
            }
            let route = url.path();
            let accept = field(req.headers(), "accept-encoding").to_owned();
            if !self.public_only
                && ((route == "/api/admin/accounts" && req.method() == "PATCH")
                    || (route == "/api/admin/overview" && req.method() == "GET")
                    || (route == "/api/admin/allowlist"
                        && (req.method() == "POST" || req.method() == "DELETE")))
            {
                return identity::admin_accounts::handle(self, req, &accept).await;
            }
            if !self.public_only && route == "/api/admin/operations" && req.method() == "GET" {
                return operations::read(self, &req, &accept).await;
            }
            if route == "/api/product/status" && req.method() == "GET" {
                return self.product_status(false).await;
            }
            // Both backends write project records. Keep one writer while
            // the other project mutations are still in the dispatcher.
            if !self.public_only
                && let Some(route) = research_projects::route(req.method().as_str(), &path)
                && (upstream.is_none() || route.serves_with_dispatcher())
            {
                return research_projects::handle(self, req, url, route, &accept).await;
            }
            if !self.public_only
                && route == "/api/research/workspace/rates"
                && matches!(req.method().as_str(), "GET" | "PUT")
            {
                return research_rates::handle(self, req, &accept).await;
            }
            if !self.public_only
                && let Some(route) = research_asset_routes::route(req.method().as_str(), &path)
                && let Some(queue) = self.publications.as_ref()
            {
                return research_asset_routes::handle(self, queue, req, url, route, &accept).await;
            }
            if !self.public_only && route == "/api/research/configuration" && req.method() == "POST"
            {
                return research_configuration::handle(self, req, &accept).await;
            }
            if !self.public_only
                && req.method() == "POST"
                && let Some(provider) = identity::provider_check::route(route)
            {
                return identity::provider_check::handle(self, req, provider, &accept).await;
            }
            if !self.public_only
                && ((req.method() == "PUT" && route == "/api/admin/maintenance")
                    || (req.method() == "POST" && route == "/api/module-plans")
                    || (req.method() == "DELETE" && module_plans::delete_id(route).is_some()))
            {
                return self.settings_write(req, url, &accept).await;
            }
            if !self.public_only
                && req.method() == "GET"
                && (knowledge_reads::route(route).is_some() || workspace_catalog::route(route))
            {
                let app = self.clone();
                let target = url.clone();
                let accepted = accept.clone();
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let reply = tokio::task::spawn_blocking(move || {
                    let access = app.sessions.lock().unwrap().run_list(
                        &app.data,
                        &cookies,
                        app.secure,
                        run_list::Selection::Owner,
                    );
                    match access {
                        Ok(Some(access)) if workspace_catalog::route(target.path()) => {
                            workspace_catalog::response(&app.data, access, target.path(), &accepted)
                                .map(Some)
                        }
                        Ok(Some(access)) => {
                            knowledge_reads::response(&app.data, access, &target, &accepted)
                                .map(Some)
                        }
                        Ok(None) => Ok(None),
                        Err(error) => api_json(Err(error), &accepted).map(Some),
                    }
                })
                .await??;
                if let Some(reply) = reply {
                    return Ok(reply);
                }
            }
            if !self.public_only
                && req.method() == "GET"
                && matches!(route, "/api/runs" | "/api/runs/stream")
            {
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let stream = route == "/api/runs/stream";
                let app = self.clone();
                let view = tokio::task::spawn_blocking(move || {
                    let selection = if stream {
                        run_list::Selection::Stream
                    } else {
                        run_list::Selection::List
                    };
                    let access = app
                        .sessions
                        .lock()
                        .unwrap()
                        .run_list(&app.data, &cookies, app.secure, selection)?;
                    let Some(mut access) = access else {
                        return Ok(None);
                    };
                    access.load(&app.data, selection)?;
                    Ok(Some(access))
                })
                .await?;
                match view {
                    Ok(Some(access)) => {
                        return access.response(
                            field(req.headers(), "if-none-match"),
                            &accept,
                            self.data.clone(),
                            self.sessions.clone(),
                        );
                    }
                    Err(e) => return api_json(Err(e), &accept),
                    Ok(None) => {}
                }
            }
            if !self.public_only
                && req.method() == "GET"
                && let Some(read) = formalization_reads::route(route)
            {
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|value| value.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let app = self.clone();
                let target = url.clone();
                let accepted = accept.clone();
                let access = tokio::task::spawn_blocking(move || {
                    app.sessions.lock().unwrap().run_list(
                        &app.data,
                        &cookies,
                        app.secure,
                        run_list::Selection::Owner,
                    )
                })
                .await?;
                match access {
                    Ok(Some(access)) => {
                        let list = matches!(read, formalization_reads::Route::List);
                        let readiness = if list {
                            self.readiness.probe(&self.worker_image).await
                        } else {
                            Value::Null
                        };
                        let app = self.clone();
                        let reply = tokio::task::spawn_blocking(move || {
                            let sessions = app.sessions.lock().unwrap();
                            let generation = if list {
                                match sessions.formalization_generation(
                                    &app.data,
                                    &access.session_id,
                                    &readiness,
                                ) {
                                    Ok(Some(value)) => Some(value),
                                    Ok(None) => return Ok(None),
                                    Err(error) => return api_json(Err(error), &accepted).map(Some),
                                }
                            } else {
                                None
                            };
                            let live = app.formalizations.as_ref().map_or_else(
                                || sessions.formalization_live(&access.owner),
                                |queue| queue.views(&access.owner),
                            );
                            drop(sessions);
                            formalization_reads::response(
                                access, &app.data, &target, &accepted, live, generation,
                            )
                            .map(Some)
                        })
                        .await??;
                        if let Some(reply) = reply {
                            return Ok(reply);
                        }
                    }
                    Err(error) => return api_json(Err(error), &accept),
                    Ok(None) => {}
                }
            }
            if !self.public_only
                && req.method() == "GET"
                && let Some((id, op)) = run_reads::route(route)
            {
                // The sample has its own read-only response for historical command endpoints.
                let sample = id == run_reads::SAMPLE;
                if !sample
                    || !(op.starts_with("commands/")
                        || op.starts_with("guidance/")
                        || op.starts_with("archives/"))
                {
                    let cookies = req
                        .headers()
                        .get_all("cookie")
                        .iter()
                        .filter_map(|v| v.to_str().ok())
                        .collect::<Vec<_>>()
                        .join(";");
                    let app = self.clone();
                    let target = url.clone();
                    let accepted = accept.clone();
                    let read = tokio::task::spawn_blocking(move || {
                        let (run_id, op) = run_reads::route(target.path()).unwrap();
                        let selection = if sample {
                            run_list::Selection::Owner
                        } else {
                            run_list::Selection::Single(run_id)
                        };
                        let resolved = app
                            .sessions
                            .lock()
                            .unwrap()
                            .run_list(&app.data, &cookies, app.secure, selection);
                        let mut access = match resolved {
                            Ok(Some(access)) => access,
                            Ok(None) => return Ok(None),
                            Err(e) => return api_json(Err(e), &accepted).map(Some),
                        };
                        if let Err(error) = access.load(&app.data, selection) {
                            return api_json(Err(error), &accepted).map(Some);
                        }
                        let sessions = app.sessions.lock().unwrap();
                        let example = if sample {
                            sessions.sample().cloned()
                        } else {
                            None
                        };
                        let mut explanations = proof_explanations::ReadView::default();
                        if matches!(op, "explanations" | "explanations/item") && example.is_none() {
                            explanations.active = sessions.explanation_views(&access.owner, run_id);
                        }
                        if op == "explanations" {
                            let run = example
                                .as_ref()
                                .map(|sample| &sample["run"])
                                .or_else(|| run_reads::by_id(&access.view["runs"], run_id));
                            if let Some(run) = run
                                && run["result"]["proof"]
                                    .as_str()
                                    .is_some_and(|proof| !proof.is_empty())
                            {
                                match sessions.explanation_generation(
                                    &app.data,
                                    &access.session_id,
                                    run,
                                    example.is_some(),
                                ) {
                                    Ok(value) => explanations.generation = Some(value),
                                    Err(error) => return api_json(Err(error), &accepted).map(Some),
                                }
                            }
                        }
                        drop(sessions);
                        run_reads::response(
                            access,
                            &app,
                            &target,
                            example.as_ref(),
                            &accepted,
                            explanations,
                        )
                    })
                    .await??;
                    if let Some(reply) = read {
                        return Ok(reply);
                    }
                }
            }
            if !self.public_only
                && req.method() == "POST"
                && let Some(id) = proof_explanations::create_route(route)
            {
                return proof_explanations::create(self, req, id.to_owned(), &accept).await;
            }
            if !self.public_only
                && let Some((id, operation)) = papers::route(route)
            {
                return papers::handle(self, req, &url, id.to_owned(), operation, &accept).await;
            }
            if !self.public_only
                && let Some(route) = conversations::route(route)
            {
                return conversations::handle(self, req, route, &accept).await;
            }
            if !self.public_only
                && req.method() == "POST"
                && let Some(id) = failed_explain::route(route)
            {
                return failed_explain::handle(self, req, id.to_owned(), &accept).await;
            }
            if !self.public_only
                && let Some(id) = run_shares::route(req.method().as_str(), route)
            {
                return run_shares::write(self, req, id.to_owned(), &accept).await;
            }
            if let Some(queue) = &self.formalizations
                && let Some(operation) = formalization_write::route(req.method().as_str(), route)
            {
                return formalization_write::handle(self, queue, req, operation, &accept).await;
            }
            if !self.public_only
                && req.method() == "DELETE"
                && let Some(id) = run_delete::route(route)
            {
                return run_delete::handle(self, req, id.to_owned(), &accept).await;
            }
            if !self.public_only
                && let Some(id) = proof_explanations::control_route(req.method().as_str(), route)
            {
                let id = id.to_owned();
                return proof_explanations::control(self, &req, url, id, &accept).await;
            }
            if !self.public_only && req.method() == "POST" && route == "/api/precheck" {
                return prechecks::handle(self, req, &accept).await;
            }
            if !self.public_only
                && req.method() == "POST"
                && let Some(operation) = run_write::route(route)
            {
                return run_write::handle(self, req, operation, upstream).await;
            }
            if !self.public_only && route == "/api/auth/account" && req.method() == "DELETE" {
                return identity::account_delete::handle(self, req, &accept).await;
            }
            if !self.public_only && identity::auth::handles(route, req.method().as_str()) {
                return self.auth_write(req, route.to_owned(), peer, upstream).await;
            }
            if !self.public_only
                && req.method() == "POST"
                && (matches!(
                    route,
                    community_routes::TASKS
                        | community_routes::SUBMISSIONS
                        | community_account::PROFILE
                        | community_account::TOKEN
                        | community_account::REVOKE
                ) || community_account::task_action(route).is_some())
            {
                return self
                    .community_write(req, route.to_owned(), peer, upstream)
                    .await;
            }
            if !self.public_only
                && ((route == "/api/session" && req.method() == "GET")
                    || (route == "/api/auth/logout" && req.method() == "POST"))
            {
                let app = self.clone();
                let ip = self.client_ip(req.headers(), peer);
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let csrf = (route == "/api/auth/logout")
                    .then(|| field(req.headers(), "x-csrf-token").to_owned());
                let runs = url.query_pairs().any(|(key, _)| key == "runs");
                let reply = tokio::task::spawn_blocking(move || {
                    app.sessions
                        .lock()
                        .unwrap()
                        .browser(identity::BrowserRequest {
                            root: &app.data,
                            cookies: &cookies,
                            ip: &ip,
                            secure: app.secure,
                            now: chrono::Utc::now().timestamp_millis(),
                            runs,
                            logout_csrf: csrf.as_deref(),
                        })
                })
                .await?;
                match reply {
                    Ok(Some(r)) => return self.finish_reply(r, &accept).await,
                    Ok(None) => {}
                    Err(e) => return api_json(Err(e), &accept),
                }
            }
            if let Some(token) = route
                .strip_prefix("/api/share/")
                .filter(|s| !s.is_empty() && !s.contains('/'))
            {
                if req.method() != "GET" {
                    return Ok(error(405, "请求方法不受支持。"));
                }
                let data = self.data.clone();
                let token = token.to_owned();
                return tokio::task::spawn_blocking(move || {
                    api_json(identity::share(&data, &token), &accept)
                })
                .await?;
            }
            if req.method() == "GET" && route.starts_with("/api/community/") {
                let app = self.clone();
                let path = route.to_owned();
                // Node joins repeated Cookie fields with a semicolon.
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|s| s.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let token = bearer(req.headers()).map(str::to_owned);
                let only = self.public_only;
                let response =
                    tokio::task::spawn_blocking(move || -> Result<Option<Resp>, ErrBox> {
                        let now = chrono::Utc::now().timestamp_millis();
                        let sessions = app.sessions.lock().unwrap();
                        let identity = match (token.as_deref(), only) {
                            (Some(_), true) => {
                                return Ok(Some(error(401, "请使用完整工作台访问个人社区记录。")));
                            }
                            (None, true) => Ok(Identity::Resolved(None)),
                            (Some(token), false) => identity::token_actor(&app.data, token)
                                .map(|actor| Identity::Resolved(Some(actor))),
                            (None, false) => sessions.actor(&cookies, &app.data, now),
                        };
                        let locale = sessions.locale().to_owned();
                        drop(sessions);
                        let result = match identity {
                            Ok(Identity::Backend) => return Ok(None),
                            Ok(Identity::Resolved(actor)) => {
                                Community::new(&app.data, now, !only, &locale, app.limits.clone())
                                    .and_then(|s| {
                                        s.read(
                                            &path,
                                            actor.as_ref().map(|a| a.key.as_str()),
                                            actor.as_ref().is_some_and(|a| a.admin),
                                        )
                                    })
                            }
                            Err(e) => Err(e),
                        }
                        .map(|mut body| {
                            if only && path == "/api/community/overview" {
                                body["readOnly"] = true.into();
                            }
                            body
                        });
                        Ok(Some(api_json(result, &accept)?))
                    })
                    .await??;
                if let Some(response) = response {
                    return Ok(response);
                }
            }
            if let Some(socket) = upstream {
                if route == "/api/runs/stream" && req.method() == "GET" {
                    let cookies = req
                        .headers()
                        .get_all("cookie")
                        .iter()
                        .filter_map(|s| s.to_str().ok())
                        .collect::<Vec<_>>()
                        .join(";");
                    let revoked = self.sessions.lock().unwrap().stream(&cookies);
                    return forward_stream(req, socket, peer, revoked).await;
                }
                return forward(req, socket, peer).await;
            }
            return Ok(if req.method() == "GET" {
                error(404, "接口不存在。")
            } else {
                error(405, "请求方法不受支持。")
            });
        }
        if req.method() != "GET" && req.method() != "HEAD" {
            return Ok(error(405, "请求方法不受支持。"));
        }
        let relative = path.trim_start_matches('/');
        let home = relative.is_empty()
            || static_files::asset_path(relative).as_deref() == Some(Path::new("index.html"));
        if home && (self.gated || self.public_only) {
            if !self.public_only {
                let cookies = req
                    .headers()
                    .get_all("cookie")
                    .iter()
                    .filter_map(|v| v.to_str().ok())
                    .collect::<Vec<_>>()
                    .join(";");
                let app = self.clone();
                let signed = tokio::task::spawn_blocking(move || {
                    app.sessions.lock().unwrap().home_signed_in(
                        &app.data,
                        &cookies,
                        chrono::Utc::now().timestamp_millis(),
                    )
                })
                .await?;
                match signed {
                    Ok(Some(true)) => {}
                    Ok(None) if upstream.is_some() => {
                        let query = &url[url::Position::AfterPath..url::Position::AfterQuery];
                        *req.uri_mut() = format!("/index.html{query}").parse()?;
                        return forward(req, upstream.unwrap(), peer).await;
                    }
                    Ok(Some(false) | None) => {
                        return Ok(Response::builder()
                            .status(302)
                            .header(
                                "location",
                                format!(
                                    "/login.html{}",
                                    login_return::query(url.query().unwrap_or(""))
                                ),
                            )
                            .body(full(Bytes::new()))?);
                    }
                    Err(e) => return api_json(Err(e), ""),
                }
            } else {
                // The standalone reader has no login service. Open the public community page as its home.
                return Ok(Response::builder()
                    .status(302)
                    .header(
                        "location",
                        format!(
                            "/community.html{}",
                            &url[url::Position::AfterPath..url::Position::AfterQuery]
                        ),
                    )
                    .body(full(Bytes::new()))?);
            }
        }
        let app = self.clone();
        let relative = if relative.is_empty() {
            "index.html"
        } else {
            relative
        };
        let english = url
            .query_pairs()
            .find(|(key, _)| key == "lang")
            .is_some_and(|(_, value)| value == "en");
        let relative = match (relative, english) {
            ("guide.html", true) => "guide.en.html",
            ("terms.html", true) => "terms.en.html",
            ("privacy.html", true) => "privacy.en.html",
            _ => relative,
        }
        .to_owned();
        let accept = field(req.headers(), "accept-encoding").to_owned();
        let tags = field(req.headers(), "if-none-match").to_owned();
        let head = req.method() == "HEAD";
        let reply = tokio::task::spawn_blocking(move || {
            app.files
                .lock()
                .unwrap()
                .serve(&app.static_root, &relative, &accept, &tags, head)
        })
        .await??;
        if let Some(message) = reply.error {
            return Ok(error(reply.status as u16, &message));
        }
        let mut out = Response::builder().status(reply.status as u16);
        for (name, value) in reply.headers {
            out = out.header(name, value);
        }
        Ok(out.body(full(reply.body.unwrap_or_default()))?)
    }
}

async fn wait_child(child: &mut Option<Child>) -> io::Result<std::process::ExitStatus> {
    if let Some(child) = child {
        child.wait().await
    } else {
        std::future::pending().await
    }
}
async fn run() -> Result<(), ErrBox> {
    let args: Vec<_> = env::args().skip(1).collect();
    let (only, compatibility) = match args.as_slice() {
        [] => (false, false),
        [a] if a == "--public-only" => (true, false),
        [a] if a == "--native-only" => (false, false),
        [a] if a == "--compatibility" => (false, true),
        [a] if a == "--help" || a == "-h" => {
            println!(
                "theoremos-web [--compatibility | --public-only]\nStart the Rust workbench HTTP service. --compatibility enables the legacy Bun dispatcher. --public-only serves public pages and anonymous community reads."
            );
            return Ok(());
        }
        _ => return Err("Usage: theoremos-web [--compatibility | --public-only]".into()),
    };
    let listen = env::var("THEOREMOS_WEB_HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = env::var("THEOREMOS_WEB_PORT")
        .unwrap_or_else(|_| "8787".into())
        .parse::<u16>()?;
    let public = Url::parse(
        &env::var("THEOREMOS_WEB_PUBLIC_URL")
            .unwrap_or_else(|_| format!("http://127.0.0.1:{port}")),
    )?;
    if !matches!(public.scheme(), "http" | "https")
        || public.path() != "/"
        || public.username() != ""
        || public.password().is_some()
        || public.query().is_some()
        || public.fragment().is_some()
    {
        return Err("Invalid public origin".into());
    }
    let host = public[url::Position::BeforeHost..url::Position::AfterPort].to_string();
    let loopback = matches!(public.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let default_auth = if loopback { "none" } else { "email" };
    let gated = match env::var("THEOREMOS_WEB_AUTH")
        .ok()
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(default_auth)
    {
        "email" => true,
        "none" => false,
        _ => return Err("Invalid web authentication mode".into()),
    };
    let socket_dir = if only {
        None
    } else {
        Some(
            tempfile::Builder::new()
                .prefix("theoremos-web-")
                .permissions(std::fs::Permissions::from_mode(0o700))
                .tempdir()?,
        )
    };
    let upstream = socket_dir
        .as_ref()
        .filter(|_| compatibility)
        .map(|d| d.path().join("backend.sock"));
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let incoming = TcpListener::bind((listen.as_str(), port)).await?;
    let data = theoremos_library::io::absolute(&PathBuf::from(
        env::var_os("THEOREMOS_WEB_DATA_ROOT")
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "out/web-data".into()),
    ))?;
    if !only {
        run_delete::recover(&data)
            .map_err(|error| io::Error::other(format!("Cannot recover deleted runs: {error:?}")))?;
        proof_execution::recover(&data).map_err(|error| {
            io::Error::other(format!("Cannot recover the proof queue: {error:?}"))
        })?;
    }
    let worker_image = env::var("THEOREMOS_WEB_WORKER_IMAGE")
        .ok()
        .filter(|image| !image.is_empty())
        .unwrap_or_else(|| "theorem-os-worker:local".into());
    let helper = match env::var_os("THEOREMOS_WEB_DOCKER_HOST") {
        Some(path) => PathBuf::from(path),
        None => env::current_exe()?.with_file_name("theoremos-web-docker"),
    };
    let providers = if only {
        None
    } else {
        Some(provider_config::Providers::from_env(gated)?)
    };
    let trajectories = Arc::new(trajectory::Trajectories::default());
    let sessions = Arc::new(Mutex::new(Sessions::with_providers(providers)));
    if !only && !compatibility {
        sessions
            .lock()
            .unwrap()
            .start_native(&data, &worker_image, gated, loopback)?;
    }
    let publications = (!only)
        .then(|| {
            research_publication::Queue::open(
                data.clone(),
                sessions.clone(),
                research_asset_verify::Checker::new(helper.clone(), worker_image.clone()),
            )
        })
        .transpose()
        .map_err(|error| {
            io::Error::other(format!("Cannot recover research publications: {error:?}"))
        })?;
    let formalizations = (!only)
        .then(|| {
            formalization_queue::Queue::open(data.clone(), helper.clone(), worker_image.clone())
        })
        .transpose()
        .map_err(|error| io::Error::other(format!("Cannot recover formalizations: {error:?}")))?;
    let explanations = (!only)
        .then(|| {
            explanation_queue::Queue::start(
                data.clone(),
                helper.clone(),
                worker_image.clone(),
                Arc::downgrade(&sessions),
            )
        })
        .transpose()
        .map_err(|error| {
            io::Error::other(format!("Cannot recover proof explanations: {error:?}"))
        })?;
    let papers = papers::queue::Queue::new(data.clone());
    let conversations = conversations::Store::new(data.clone(), !only)
        .map_err(|error| io::Error::other(format!("Cannot recover conversations: {error:?}")))?;
    if !only {
        papers
            .recover()
            .map_err(|error| io::Error::other(format!("Cannot recover paper drafts: {error:?}")))?;
    }
    {
        let mut session_state = sessions.lock().unwrap();
        session_state.explanations = explanations.clone();
        session_state.papers = Some(papers.clone());
        session_state.conversations = Some(conversations.clone());
        if let Some(queue) = &publications {
            session_state.publications = Arc::downgrade(queue);
        }
    }
    let proof_socket = socket_dir.as_ref().map(|dir| dir.path().join("proof.sock"));
    let proof_dispatch = proof_socket
        .as_ref()
        .map(|socket| {
            proof_dispatch::Dispatch::listen(
                socket,
                helper.clone(),
                worker_image.clone(),
                !compatibility,
            )
        })
        .transpose()?;
    let mut child = if let Some(socket) = &upstream {
        let session_socket = socket.with_file_name("sessions.sock");
        identity::listen(
            &session_socket,
            data.clone(),
            sessions.clone(),
            trajectories.clone(),
        )?;
        let mut cmd = Command::new("bun");
        // A local Cargo build places the addon alongside the executable. Images set the explicit path.
        if env::var_os("THEOREMOS_WEB_STATIC_ADDON").is_none() {
            let addon = env::current_exe()?.with_file_name("libtheoremos_web.so");
            if addon.is_file() {
                cmd.env("THEOREMOS_WEB_STATIC_ADDON", addon);
            }
        }
        cmd.env("THEOREMOS_WEB_DOCKER_HOST", &helper);
        Some(
            cmd.arg("apps/web/server.ts")
                .env("THEOREMOS_WEB_BACKEND_SOCKET", socket)
                .env("THEOREMOS_WEB_SESSION_SOCKET", session_socket)
                .env("THEOREMOS_WEB_PROOF_SOCKET", proof_socket.as_ref().unwrap())
                .env(
                    "THEOREMOS_WEB_JOBS_SOCKET",
                    socket.with_file_name("jobs.sock"),
                )
                .env("THEOREMOS_WEB_NATIVE_COMMUNITY", "1")
                .kill_on_drop(true)
                .spawn()?,
        )
    } else {
        None
    };
    if let (Some(socket), Some(backend)) = (&upstream, &mut child) {
        while !socket.exists() {
            tokio::select! {
                _ = term.recv() => return Ok(()),
                _ = int.recv() => return Ok(()),
                status = backend.wait() => return Err(format!("Workbench backend exited: {}", status?).into()),
                _ = tokio::time::sleep(Duration::from_millis(25)) => {}
            }
        }
    }
    let static_root =
        PathBuf::from(env::var_os("THEOREMOS_WEB_STATIC_ROOT").unwrap_or_else(|| "out/web".into()));
    let limits: Value = serde_json::from_str(include_str!("../../../community-limits.json"))?;
    let community_checker = community_lean::Checker::new(helper.clone(), worker_image.clone());
    let worker = (!only)
        .then(|| {
            community_worker::Worker::start(
                data.clone(),
                community_checker.clone(),
                limits["sourceBytes"].as_u64().unwrap() as usize,
            )
        })
        .transpose()
        .map_err(|e| io::Error::other(format!("Community restart failed: {e:?}")))?;
    let app = Arc::new(App {
        formalizations: formalizations.clone(),
        secure: public.scheme() == "https",
        public,
        host,
        gated,
        files: Mutex::new(StaticFiles::default()),
        frontend_build: product::frontend(&static_root),
        static_root,
        data,
        commit: env::var("THEOREMOS_SOURCE_COMMIT").ok().filter(|s| {
            (7..=40).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        }),
        prechecks: prechecks::Queue::new(helper.clone(), worker_image.clone()),
        publications: publications.clone(),
        papers: papers.clone(),
        conversations: conversations.clone(),
        public_only: only,
        proof_commands: proof_control::Commands::new(helper.clone()),
        proof_scheduler: proof_scheduler::Scheduler::default(),
        proof_helper: helper.clone(),
        proof_socket,
        proof_submissions: tokio::sync::Mutex::new(()),
        candidate_checks: research_projects::candidate_check::Checks::default(),
        paper_pdf: papers::pdf::Pdf::new(
            helper,
            env::var("THEOREMOS_WEB_TEX_IMAGE")
                .ok()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "theorem-os-tex:local".into()),
        ),
        worker_image,
        upstream,
        worker,
        community_checker,
        trajectories,
        limits,
        sessions,
        account_changes: tokio::sync::Mutex::new(()),
        readiness: session_http::Readiness::new(),
        proxy_ip: env::var("THEOREMOS_WEB_CLIENT_IP_HEADER")
            .ok()
            .filter(|s| !s.is_empty())
            .map(|s| HeaderName::from_bytes(s.trim().as_bytes()))
            .transpose()?,
        rates: Mutex::new(HashMap::new()),
    });
    let (proof_stop, proof_shutdown) = tokio::sync::watch::channel(());
    if let Some(queue) = &formalizations {
        queue.attach(&app);
    }
    let proof_scheduler = tokio::spawn(proof_scheduler::Scheduler::drive(
        app.clone(),
        proof_shutdown,
    ));
    let publication_workers = publications
        .as_ref()
        .map(research_publication::Queue::workers);
    if gated && !only {
        let service = app.clone();
        tokio::spawn(async move { identity::account_delete::recover(&service).await });
    }
    eprintln!("TheoremOS web listening on {}", incoming.local_addr()?);
    let backend_status = loop {
        tokio::select! {
            _ = term.recv() => break None,
            _ = int.recv() => break None,
            status = wait_child(&mut child) => break Some(status),
            accepted = incoming.accept() => {
                let (stream, peer) = accepted?;
                let service = app.clone();
                tokio::spawn(async move {
                    let _ = hyper::server::conn::http1::Builder::new()
                        .timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(10))
                        .serve_connection(TokioIo::new(stream), service_fn(move |req| service.clone().handle(req, peer)))
                        .await;
                });
            }
        }
    };
    proof_scheduler::Scheduler::close(&app).await;
    drop(proof_stop);
    proof_scheduler.await?;
    if let Some(queue) = explanations {
        queue.close().await;
    }
    if let Some(queue) = publications {
        queue.stop();
    }
    if let Some(workers) = publication_workers {
        for worker in workers {
            worker.await?;
        }
    }
    if let Some(queue) = formalizations {
        queue.close().await;
    }
    papers.close();
    conversations.close().await;
    app.paper_pdf.close().await;
    if backend_status.is_none()
        && let Some(mut child) = child
    {
        if let Some(id) = child.id() {
            unsafe {
                libc::kill(id as i32, libc::SIGTERM);
            }
        }
        child.wait().await?;
    }
    if let Some(dispatch) = proof_dispatch {
        dispatch.close().await?;
    }
    if let Some(status) = backend_status {
        return Err(format!("Workbench backend exited: {}", status?).into());
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), ErrBox> {
    run().await
}
