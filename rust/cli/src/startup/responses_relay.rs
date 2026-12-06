//! The private Responses transport for the solver and isolated model roles.
use super::{
    Result, Value, json,
    request_ledger::{self, Attempt, Ledger},
    uuid,
};
use futures_util::{
    StreamExt,
    stream::{self, FuturesUnordered},
};
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Request, Response,
    body::{Bytes, Frame, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::value::RawValue;
use std::{cell::RefCell, collections::HashMap, convert::Infallible, io, rc::Rc, time::Duration};
use subtle::ConstantTimeEq;
use theoremos_solver::{
    response_usage::Observer, responses_admission, sub2api_auth::Credential, sub2api_http::Exchange,
};
use tokio::{
    net::{TcpListener, TcpStream, UnixListener, UnixStream},
    sync::{mpsc, oneshot},
};

pub(super) const CAPABILITY_ENV: &str = "THEOREM_OS_MODEL_RELAY_CAPABILITY";
pub(super) const UPSTREAM: &str = "http://127.0.0.1:8080/v1";
pub(super) const API_KEY_ENV: &str = "SUB2API_WESTLAKE_API_KEY";
pub(super) const MODEL: &str = "deepseek-flash";
const LIMIT: usize = 8 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 8;
const IDLE: Duration = Duration::from_secs(300);
type Body = UnsyncBoxBody<Bytes, io::Error>;
type Payload = std::result::Result<Frame<Bytes>, io::Error>;
type RelayResult<T> = std::result::Result<T, (u16, &'static str)>;

enum Listener {
    Tcp(TcpListener),
    Unix(UnixListener),
}
enum Stream {
    Tcp(TcpStream),
    Unix(UnixStream),
}

pub(crate) struct Relay {
    listener: Listener,
    output_schema: Option<String>,
    host: String,
    token: String,
    bearer: String,
    credential: Rc<Credential>,
    model: String,
    effort: String,
    https_endpoint: Option<url::Url>,
    gateway_endpoint: Option<url::Url>,
    role_requests: Option<RoleRequests>,
    generic_role: bool,
}

impl Relay {
    pub async fn bind(
        credential: Rc<Credential>,
        model: &str,
        effort: &str,
        https_endpoint: Option<url::Url>,
    ) -> Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let host = listener.local_addr()?.to_string();
        let token = uuid()?.replace('-', "") + &uuid()?.replace('-', "");
        Ok(Self {
            listener: Listener::Tcp(listener),
            output_schema: None,
            host,
            bearer: format!("Bearer {token}"),
            token,
            credential,
            model: model.to_owned(),
            effort: effort.to_owned(),
            https_endpoint,
            gateway_endpoint: None,
            role_requests: None,
            generic_role: false,
        })
    }

    pub(super) fn set_gateway_endpoint(&mut self, endpoint: Option<url::Url>) {
        self.gateway_endpoint = endpoint;
    }

    pub fn url(&self) -> String {
        format!("http://{}/v1", self.host)
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub(crate) fn bind_role(
        socket: &std::path::Path,
        profile: super::direct::IsolatedRoleProfile,
        model: &str,
        effort: &str,
        schema: Option<&Value>,
    ) -> Result<Self> {
        let token = uuid()?.replace('-', "") + &uuid()?.replace('-', "");
        Ok(Self {
            listener: Listener::Unix(UnixListener::bind(socket)?),
            output_schema: schema.map(Value::to_string),
            host: "formalization-relay.local".into(),
            bearer: format!("Bearer {token}"),
            token,
            credential: profile.credential,
            model: model.into(),
            effort: effort.into(),
            https_endpoint: profile.https_endpoint,
            gateway_endpoint: None,
            role_requests: None,
            generic_role: false,
        })
    }

    pub(crate) fn bind_gateway_role(
        socket: &std::path::Path,
        endpoint: url::Url,
        credential: Rc<Credential>,
        model: &str,
        effort: &str,
        schema: Option<&Value>,
    ) -> Result<Self> {
        let profile = super::direct::IsolatedRoleProfile {
            provider: "sub2api".into(),
            https_endpoint: None,
            credential,
        };
        let mut relay = Self::bind_role(socket, profile, model, effort, schema)?;
        relay.gateway_endpoint = Some(endpoint);
        Ok(relay)
    }

    pub(crate) fn bind_generic_role(
        socket: &std::path::Path,
        credential: Rc<Credential>,
        endpoint: url::Url,
        model: &str,
        effort: &str,
        remaining_tokens: Option<u64>,
    ) -> Result<Self> {
        let profile = super::direct::IsolatedRoleProfile {
            provider: "cli".into(),
            https_endpoint: Some(endpoint),
            credential,
        };
        let mut relay = Self::bind_role(socket, profile, model, effort, None)?;
        relay.generic_role = true;
        relay.meter_role(remaining_tokens, None);
        Ok(relay)
    }

    pub(crate) fn meter_role(
        &mut self,
        remaining_tokens: Option<u64>,
        on_usage: Option<Box<dyn Fn(u64)>>,
    ) {
        self.role_requests = Some(RoleRequests {
            remaining_tokens,
            on_usage,
            ..Default::default()
        });
    }

    pub(crate) fn meter_shared_role(&mut self, budget: Rc<RoleRequests>) {
        self.role_requests = Some(RoleRequests {
            shared: Some(budget),
            ..Default::default()
        });
    }

    /// Called after the worker exits and any remaining relay responses have been dropped.
    pub(crate) fn role_usage(&self) -> (Value, Option<Value>) {
        self.role_requests.as_ref().unwrap().summary()
    }

    async fn accept(&self) -> io::Result<Stream> {
        match &self.listener {
            Listener::Tcp(listener) => listener.accept().await.map(|(s, _)| Stream::Tcp(s)),
            Listener::Unix(listener) => listener.accept().await.map(|(s, _)| Stream::Unix(s)),
        }
    }

    pub(crate) async fn serve(&self, ledger: &Ledger<'_>) -> Result<String> {
        self.serve_connections(Some(ledger)).await
    }

    pub(crate) async fn serve_role(&self) -> Result<String> {
        self.serve_connections(None).await
    }

    async fn serve_connections(&self, ledger: Option<&Ledger<'_>>) -> Result<String> {
        let mut connections = FuturesUnordered::new();
        loop {
            tokio::select! {
                accepted = self.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let stream = accepted?;
                    connections.push(async move {
                        match stream {
                            Stream::Tcp(stream) => self.connection(stream, ledger).await,
                            Stream::Unix(stream) => self.connection(stream, ledger).await,
                        }
                    });
                }
                _ = connections.next(), if !connections.is_empty() => {
                    if let Some(ledger) = ledger {
                        ledger.check()?;
                    }
                }
            }
        }
    }

    async fn connection<T>(&self, stream: T, ledger: Option<&Ledger<'_>>)
    where
        T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        // The pump is dropped synchronously when the connection or the turn ends.
        let (send_pump, receive_pump) =
            oneshot::channel::<(Output<'_, '_>, mpsc::Sender<Payload>)>();
        let send_pump = RefCell::new(Some(send_pump));
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .max_headers(64)
            .header_read_timeout(Duration::from_secs(10))
            .keep_alive(false)
            .serve_connection(
                TokioIo::new(stream),
                service_fn(|request| async {
                    let reply = match self.handle(request, ledger).await {
                        Ok((content_type, output)) => {
                            let (send, mut receive) = mpsc::channel(1);
                            if let Some(sender) = send_pump.borrow_mut().take() {
                                let _ = sender.send((output, send));
                            }
                            let frames = stream::poll_fn(move |cx| receive.poll_recv(cx));
                            response(200, &content_type, StreamBody::new(frames).boxed_unsync())
                        }
                        Err(failure) => error(failure),
                    };
                    Ok::<_, Infallible>(reply)
                }),
            );
        let pump = async {
            if let Ok((output, send)) = receive_pump.await {
                output.pump(send).await;
            }
        };
        tokio::pin!(connection);
        tokio::select! {
            _ = &mut connection => {}
            _ = pump => { let _ = connection.await; }
        }
    }

    async fn handle<'a, 'state>(
        &'a self,
        request: Request<Incoming>,
        ledger: Option<&'a Ledger<'state>>,
    ) -> RelayResult<(String, Output<'a, 'state>)> {
        let headers = request.headers();
        for key in [
            header::HOST,
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::CONTENT_LENGTH,
            header::TRANSFER_ENCODING,
        ] {
            if headers.get_all(key).iter().count() > 1 {
                return Err((400, "duplicate_request_header"));
            }
        }
        if field(headers, header::HOST) != Some(&self.host)
            || headers.contains_key(header::ORIGIN)
            || headers.get("sec-fetch-site").is_some_and(|v| v != "none")
        {
            return Err((403, "invalid_relay_host"));
        }
        if !headers
            .get(header::AUTHORIZATION)
            .is_some_and(|value| value.as_bytes().ct_eq(self.bearer.as_bytes()).into())
        {
            return Err((401, "invalid_relay_authorization"));
        }
        if request.uri().scheme().is_some()
            || request.uri().authority().is_some()
            || request.uri().path_and_query().map(|p| p.as_str()) != Some("/v1/responses")
        {
            return Err((404, "unknown_relay_route"));
        }
        if request.method() != hyper::Method::POST {
            return Err((405, "unsupported_relay_method"));
        }
        if field(headers, header::CONTENT_TYPE).is_none_or(|s| media_type(s) != "application/json")
        {
            return Err((415, "expected_json_request"));
        }
        if headers
            .get(header::CONTENT_ENCODING)
            .is_some_and(|s| s != "identity")
        {
            return Err((415, "unsupported_content_encoding"));
        }
        let bytes = tokio::time::timeout(Duration::from_secs(30), read_body(request.into_body()))
            .await
            .map_err(|_| (408, "relay_request_timeout"))??;
        let body = String::from_utf8(bytes).map_err(|_| (400, "invalid_request_json"))?;
        let body = if self.generic_role {
            let mut value: Value =
                serde_json::from_str(&body).map_err(|_| (400, "invalid_request_json"))?;
            value
                .as_object_mut()
                .ok_or((400, "invalid_request_json"))?
                .entry("store")
                .or_insert(Value::Bool(false));
            value.to_string()
        } else {
            body
        };
        responses_admission::admit(
            &body,
            &self.model,
            &self.effort,
            self.output_schema.as_deref(),
        )
        .map_err(|e| (400, e))?;
        let fields: HashMap<String, &RawValue> =
            serde_json::from_str(&body).map_err(|_| (400, "invalid_request_json"))?;
        let streaming = fields.get("stream").is_some_and(|v| v.get() == "true");
        let thread = fields
            .get("client_metadata")
            .and_then(|v| serde_json::from_str::<HashMap<String, String>>(v.get()).ok())
            .and_then(|mut v| v.remove("thread_id"))
            .filter(|id| ledger.is_some_and(|l| l.state.borrow()["threadId"] == id.as_str()));
        let key = self.credential.load().await.map_err(|e| (502, e))?;
        let attempt = ledger
            .map(|l| l.begin(thread.as_deref()))
            .transpose()
            .map_err(|e| (403, e))?;
        let role_attempt = self
            .role_requests
            .as_ref()
            .map(RoleRequests::begin)
            .transpose()
            .map_err(|error| (403, error))?;
        let exchange = Exchange::default();
        let upstream = tokio::time::timeout(IDLE, async {
            match &self.https_endpoint {
                Some(endpoint) if self.generic_role => {
                    exchange
                        .start_sealed(endpoint, key.clone(), streaming, body)
                        .await
                }
                Some(endpoint) => {
                    exchange
                        .start_https(endpoint, key.clone(), streaming, body)
                        .await
                }
                None => match &self.gateway_endpoint {
                    Some(endpoint) => {
                        exchange
                            .start_gateway(endpoint, key.clone(), streaming, body)
                            .await
                    }
                    None => exchange.start(8080, key.clone(), streaming, body).await,
                },
            }
        })
        .await;
        let (status, content_type) = match upstream {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => {
                if let Some(attempt) = attempt {
                    attempt.finish(request_ledger::failure("upstream-transport-error"));
                }
                return Err((502, "upstream_transport_failed"));
            }
            Err(_) => {
                if let Some(attempt) = attempt {
                    attempt.finish(request_ledger::failure("upstream-transport-error"));
                }
                return Err((504, "upstream_response_idle_timeout"));
            }
        };
        if !(200..300).contains(&status) {
            if let Some(attempt) = attempt {
                attempt.finish(request_ledger::failure("upstream-http-error"));
            }
            let status = if (400..600).contains(&status) {
                status
            } else {
                502
            };
            return Err((status, "upstream_request_failed"));
        }
        let content_type = media_type(&content_type);
        let streaming_response = content_type == "text/event-stream";
        if !streaming_response && (streaming || content_type != "application/json") {
            if let Some(attempt) = attempt {
                attempt.finish(request_ledger::failure("upstream-transport-error"));
            }
            return Err((502, "unsupported_upstream_response"));
        }
        let output = Output {
            exchange,
            observer: Observer::new(streaming_response),
            streaming: streaming_response,
            attempt,
            role_attempt,
            redactor: Redactor {
                secret: key,
                tail: Vec::new(),
            },
            idle: tokio::time::Instant::now() + IDLE,
        };
        Ok((content_type, output))
    }
}

#[derive(Default)]
pub(crate) struct RoleRequests {
    remaining_tokens: Option<u64>,
    on_usage: Option<Box<dyn Fn(u64)>>,
    state: RefCell<RoleRequestState>,
    shared: Option<Rc<Self>>,
}

#[derive(Default)]
struct RoleRequestState {
    started: u64,
    reported: u64,
    pending: u64,
    usage: serde_json::Map<String, Value>,
}

impl RoleRequests {
    pub(crate) fn budget(limit: u64) -> Rc<Self> {
        Rc::new(Self {
            remaining_tokens: (limit != 0).then_some(limit),
            ..Default::default()
        })
    }

    fn begin(&self) -> std::result::Result<RoleAttempt<'_>, &'static str> {
        let mut state = self.state.borrow_mut();
        if let Some(remaining) = self.remaining_tokens {
            if state.started != state.reported + state.pending {
                return Err("math_model_usage_unavailable");
            }
            if state
                .usage
                .get("totalTokens")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                >= remaining
            {
                return Err("math_total_token_limit");
            }
        }
        let shared = self
            .shared
            .as_ref()
            .map(|budget| budget.begin())
            .transpose()?;
        state.started += 1;
        state.pending += 1;
        Ok(RoleAttempt {
            tally: self,
            settled: false,
            shared: shared.map(Box::new),
        })
    }

    fn summary(&self) -> (Value, Option<Value>) {
        let state = self.state.borrow();
        (
            json!({"startedRequests":state.started,"reportedRequests":state.reported,
                "pendingRequests":0,"incomplete":state.started != state.reported}),
            (!state.usage.is_empty()).then(|| Value::Object(state.usage.clone())),
        )
    }
}

struct RoleAttempt<'a> {
    tally: &'a RoleRequests,
    settled: bool,
    shared: Option<Box<Self>>,
}

impl RoleAttempt<'_> {
    fn finish(mut self, receipt: &Value) {
        if let Some(shared) = self.shared.take() {
            shared.finish(receipt);
        }
        self.settled = true;
        let mut state = self.tally.state.borrow_mut();
        state.pending -= 1;
        if let Some(usage) = receipt["usage"].as_object() {
            let mut merged = state.usage.clone();
            let valid = usage.iter().all(|(key, value)| {
                let previous = merged.get(key).and_then(Value::as_u64).unwrap_or(0);
                let Some(total) = value
                    .as_u64()
                    .and_then(|number| previous.checked_add(number))
                    .filter(|&total| total <= 9_007_199_254_740_991)
                else {
                    return false;
                };
                merged.insert(key.clone(), total.into());
                true
            });
            if valid {
                state.usage = merged;
                state.reported += u64::from(receipt["complete"] == true);
                let total = state.usage.get("totalTokens").and_then(Value::as_u64);
                drop(state);
                if let Some((notify, total)) = self.tally.on_usage.as_ref().zip(total) {
                    notify(total);
                }
            }
        }
    }
}

impl Drop for RoleAttempt<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.tally.state.borrow_mut().pending -= 1;
        }
    }
}

struct Output<'a, 'state> {
    exchange: Exchange,
    observer: Observer,
    attempt: Option<Attempt<'a, 'state>>,
    role_attempt: Option<RoleAttempt<'a>>,
    redactor: Redactor,
    streaming: bool,
    idle: tokio::time::Instant,
}

impl Output<'_, '_> {
    async fn pump(mut self, send: mpsc::Sender<Payload>) {
        loop {
            let (bytes, terminal) = match tokio::time::timeout_at(self.idle, self.exchange.read())
                .await
            {
                Ok(Ok(Some(bytes))) => {
                    if self.observer.accept(&bytes) != 0 || (!self.streaming && !bytes.is_empty()) {
                        self.idle = tokio::time::Instant::now() + IDLE;
                    }
                    let terminal = self.observer.terminal();
                    (bytes, terminal)
                }
                Ok(Ok(None)) => (Vec::new(), true),
                _ => {
                    self.finish(Some("upstream-transport-error"));
                    let _ = send
                        .send(Err(io::Error::other("upstream_transport_failed")))
                        .await;
                    break;
                }
            };
            let safe = self.redactor.push(&bytes, terminal);
            if terminal {
                self.finish(None);
            }
            if !safe.is_empty() && send.send(Ok(Frame::data(Bytes::from(safe)))).await.is_err() {
                break;
            }
            if terminal {
                break;
            }
        }
    }

    fn finish(&mut self, failure: Option<&str>) {
        let mut receipt = self.observer.finish(failure);
        if let Some(id) = receipt["providerRequestId"].as_str() {
            receipt["providerRequestId"] = id.replace(&self.redactor.secret, "[redacted]").into();
        }
        if let Some(attempt) = self.role_attempt.take() {
            attempt.finish(&receipt);
        }
        if let Some(attempt) = self.attempt.take() {
            attempt.finish(receipt);
        }
        self.exchange.cancel();
    }
}

struct Redactor {
    secret: String,
    tail: Vec<u8>,
}

impl Redactor {
    fn push(&mut self, chunk: &[u8], end: bool) -> Vec<u8> {
        let mut pending = std::mem::take(&mut self.tail);
        pending.extend_from_slice(chunk);
        let mut rest = pending.as_slice();
        let secret = self.secret.as_bytes();
        let mut safe = Vec::new();
        for start in memchr::memmem::find_iter(&pending, secret) {
            let at = pending.len() - rest.len();
            safe.extend_from_slice(&rest[..start - at]);
            safe.extend_from_slice(b"[redacted]");
            rest = &pending[start + secret.len()..];
        }
        let send = if end {
            rest.len()
        } else {
            rest.len().saturating_sub(secret.len() - 1)
        };
        safe.extend_from_slice(&rest[..send]);
        self.tail.extend_from_slice(&rest[send..]);
        safe
    }
}

async fn read_body(mut body: Incoming) -> RelayResult<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| (400, "invalid_request_body"))?;
        if let Ok(data) = frame.into_data() {
            if bytes.len() + data.len() > LIMIT {
                return Err((413, "request_too_large"));
            }
            bytes.extend_from_slice(&data);
        }
    }
    Ok(bytes)
}

fn field(headers: &header::HeaderMap, key: header::HeaderName) -> Option<&str> {
    headers.get(key)?.to_str().ok()
}

fn media_type(value: &str) -> String {
    value
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn response(status: u16, content_type: &str, body: Body) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONNECTION, "close")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        .body(body)
        .unwrap()
}

fn error((status, code): (u16, &'static str)) -> Response<Body> {
    let body: Value =
        json!({"error":{"type":"formalization_relay_error","code":code,"message":code}});
    response(
        status,
        "application/json",
        Full::new(Bytes::from(body.to_string()))
            .map_err(|e| match e {})
            .boxed_unsync(),
    )
}
