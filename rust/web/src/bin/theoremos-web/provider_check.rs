//! Verify that a provider key can list the selected model.
use super::{ReadError, RequestScope, Sessions};
use crate::provider_config::valid_key;
use crate::{App, ErrBox, Resp, api_json, field, read_json};
use hyper::{Request, body::Incoming};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

const BAD_INPUT: ReadError = ReadError::Http(400, "请检查服务商、模型名与 API Key。");
const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");
const UNREACHABLE: ReadError = ReadError::Http(502, "暂时无法连接模型服务，请检查服务状态后重试。");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    #[serde(default)]
    api_key: String,
    model: String,
}

impl Input {
    fn parse(body: Value) -> Result<Self, ReadError> {
        let mut input: Self = serde_json::from_value(body).map_err(|_| BAD_INPUT)?;
        input.model = input
            .model
            .trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
            .into();
        let model = input.model.as_bytes();
        if !(1..=128).contains(&model.len())
            || !model[0].is_ascii_alphanumeric()
            || !model
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(b))
            || (!input.api_key.is_empty() && !valid_key(&input.api_key))
        {
            return Err(BAD_INPUT);
        }
        Ok(input)
    }
}

pub(crate) fn route(path: &str) -> Option<&str> {
    let id = path
        .strip_prefix("/api/providers/")?
        .strip_suffix("/check")?;
    ((1..=40).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    .then_some(id)
}

struct ProviderCheck {
    base_url: String,
    harness: String,
    api_key: String,
}

impl Sessions {
    fn provider_check(
        &self,
        root: &Path,
        session: &str,
        id: &str,
        input: &Input,
    ) -> Result<ProviderCheck, ReadError> {
        let session = self.active.get(session).ok_or(EXPIRED)?;
        let provider = self.provider_for(session, id).ok_or(BAD_INPUT)?;
        let base_url = provider["baseUrl"].as_str().ok_or(BAD_INPUT)?;
        let api_key = self.resolve_provider_key(root, session, &provider, &input.api_key)?;
        if !valid_key(&api_key) {
            return Err(BAD_INPUT);
        }
        Ok(ProviderCheck {
            base_url: base_url.into(),
            harness: provider["harness"].as_str().unwrap_or("codex").into(),
            api_key,
        })
    }
}

async fn query(provider: ProviderCheck, model: &str) -> Result<Value, ReadError> {
    if provider.harness == "cli" {
        return Ok(
            json!({"status":"unknown","message":"此服务通过配置的 CLI 调用；本次没有调用模型，连接将在执行时验证。"}),
        );
    }
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .ok()
        })
        .as_ref()
        .ok_or(UNREACHABLE)?;
    let anthropic = provider.harness == "claude-code";
    let (suffix, protocol) = if anthropic {
        ("/v1/models", "Messages API")
    } else {
        ("/models", "Responses API")
    };
    let base = provider
        .base_url
        .strip_suffix('/')
        .unwrap_or(&provider.base_url);
    let base = if anthropic {
        base.strip_suffix("/v1").unwrap_or(base)
    } else {
        base
    };
    let req = client
        .get(format!("{base}{suffix}"))
        .header("accept", "application/json");
    let req = if anthropic {
        req.header("x-api-key", provider.api_key)
            .header("anthropic-version", "2023-06-01")
    } else {
        req.bearer_auth(provider.api_key)
    };
    let mut response = req.send().await.map_err(|_| UNREACHABLE)?;
    match response.status().as_u16() {
        301 | 302 | 303 | 307 | 308 => return Err(UNREACHABLE),
        401 | 403 => {
            return Err(ReadError::Http(
                400,
                "模型服务拒绝了这个 API Key，请检查所属服务商与权限。",
            ));
        }
        429 => return Err(ReadError::Http(429, "模型服务暂时限流，请稍后再检查。")),
        200..=299 => (),
        _ => {
            return Ok(
                json!({"status":"unknown","message":format!("服务未提供可查询的模型列表；Key、模型与 {protocol} 兼容性将在发送时验证。") }),
            );
        }
    }
    let mut body = Vec::new();
    let listed = loop {
        match response.chunk().await {
            Ok(Some(chunk)) if body.len().saturating_add(chunk.len()) <= 4 * 1024 * 1024 => {
                body.extend(chunk)
            }
            Ok(None) => {
                break serde_json::from_slice::<Value>(&body)
                    .ok()
                    .is_some_and(|body| {
                        body["data"]
                            .as_array()
                            .is_some_and(|models| models.iter().any(|item| item["id"] == model))
                    });
            }
            _ => break false,
        }
    };
    Ok(if listed {
        json!({"status":"available","message":format!("Key 可访问模型列表，所选模型在列表中。本次没有调用模型；实际发送仍需服务支持 {protocol}。")})
    } else {
        json!({"status":"unknown","message":"模型列表中没有找到这个名称，请核对服务商的模型名；本次没有调用模型。"})
    })
}

pub(crate) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    id: &str,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let service = app.clone();
    let first = cookies.clone();
    let first_csrf = csrf.clone();
    let gate = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &first,
            &first_csrf,
            service.secure,
            RequestScope::ModulePlan,
        )
    })
    .await?;
    let (mut reply, session) = match gate {
        Ok(result) => result,
        Err(e) => return api_json(Err(e), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let body = match read_json(&mut req).await.and_then(Input::parse) {
        Ok(body) => body,
        Err(ReadError::Http(status, error)) => {
            reply.status = status as u16;
            reply.body = json!({"error":error});
            return app.finish_reply(reply, accept).await;
        }
        Err(e) => return api_json(Err(e), accept),
    };
    let service = app.clone();
    let id = id.to_owned();
    let result = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.admission_current(
            &service.data,
            &cookies,
            &session,
            chrono::Utc::now().timestamp_millis(),
        )? {
            return Err(EXPIRED);
        }
        let config = sessions.provider_check(&service.data, &session, &id, &body)?;
        let (gate, _) = sessions.begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            RequestScope::CreateJob,
        )?;
        Ok((gate, config, body.model))
    })
    .await?;
    let (gate, config, model) = match result {
        Ok(result) => result,
        Err(ReadError::Http(status, error)) => {
            reply.status = status as u16;
            reply.body = json!({"error":error});
            return app.finish_reply(reply, accept).await;
        }
        Err(e) => return api_json(Err(e), accept),
    };
    if gate.status != 200 {
        return app.finish_reply(gate, accept).await;
    }
    match query(config, &model).await {
        Ok(body) => reply.body = body,
        Err(ReadError::Http(status, error)) => {
            reply.status = status as u16;
            reply.body = json!({"error":error});
        }
        Err(e) => return api_json(Err(e), accept),
    }
    app.finish_reply(reply, accept).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::{Response, service::service_fn};
    use hyper_util::rt::TokioIo;
    use std::convert::Infallible;
    use tokio::net::TcpListener;

    async fn fixture(harness: &str, status: u16) -> (ProviderCheck, tokio::task::JoinHandle<()>) {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}/vendor/v1/", socket.local_addr().unwrap());
        let claude = harness == "claude-code";
        let listener = tokio::spawn(async move {
            let (stream, _) = socket.accept().await.unwrap();
            let service = service_fn(move |req: Request<Incoming>| async move {
                assert_eq!(req.method(), "GET");
                assert_eq!(req.uri().path(), "/vendor/v1/models");
                assert_eq!(req.headers()["accept"], "application/json");
                if claude {
                    assert_eq!(req.headers()["x-api-key"], "synthetic-key");
                    assert_eq!(req.headers()["anthropic-version"], "2023-06-01");
                    assert!(!req.headers().contains_key("authorization"));
                } else {
                    assert_eq!(req.headers()["authorization"], "Bearer synthetic-key");
                    assert!(!req.headers().contains_key("x-api-key"));
                }
                Ok::<_, Infallible>(
                    Response::builder()
                        .status(status)
                        .header("location", "/must-not-follow")
                        .header("connection", "close")
                        .body(crate::full(if status == 200 {
                            r#"{"data":[{"id":"test/model-1"}]}"#
                        } else {
                            "private upstream body"
                        }))
                        .unwrap(),
                )
            });
            hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .await
                .unwrap();
        });
        (
            ProviderCheck {
                base_url,
                harness: harness.into(),
                api_key: "synthetic-key".into(),
            },
            listener,
        )
    }

    #[tokio::test]
    async fn provider_check_lists_models_with_harness_specific_credentials() {
        for harness in ["codex", "claude-code"] {
            let (provider, handle) = fixture(harness, 200).await;
            let body = query(provider, "test/model-1").await.unwrap();
            assert_eq!(body["status"], "available");
            handle.await.unwrap();
        }
        let (provider, handle) = fixture("codex", 200).await;
        assert_eq!(
            query(provider, "missing").await.unwrap()["status"],
            "unknown"
        );
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn provider_check_handles_redirects_and_upstream_errors_locally() {
        for (upstream, expected) in [(302, 502), (401, 400), (403, 400), (429, 429)] {
            let (provider, handle) = fixture("codex", upstream).await;
            let error = query(provider, "test/model-1").await.unwrap_err();
            assert!(
                matches!(error, ReadError::Http(code, message) if code == expected && !message.contains("private upstream body"))
            );
            handle.await.unwrap();
        }
        let (provider, handle) = fixture("codex", 404).await;
        let body = query(provider, "test/model-1").await.unwrap();
        assert_eq!(body["status"], "unknown");
        assert!(!body.to_string().contains("private upstream body"));
        handle.await.unwrap();
    }
}
