use super::{
    App, ErrBox, ReadError, Resp, api_json, field, formalization_queue::Queue, formalization_reads,
    identity::RequestScope, read_json,
};
use hyper::{Request, body::Incoming};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

type Result<T> = std::result::Result<T, ReadError>;
const BAD_INPUT: ReadError = ReadError::Http(400, "请检查原题、证明环境与 API Key。");

pub(super) enum Operation {
    Create,
    Confirm(String),
    Research(String),
    Cancel(String),
    Delete(String),
}

pub(super) fn route(method: &str, path: &str) -> Option<Operation> {
    if method == "POST" && path == "/api/formalizations" {
        return Some(Operation::Create);
    }
    let suffix = path.strip_prefix("/api/formalizations/")?;
    let (id, action) = suffix.split_once('/').unwrap_or((suffix, ""));
    if !formalization_reads::id(id) {
        return None;
    }
    match (method, action) {
        ("POST", "confirm") => Some(Operation::Confirm(id.into())),
        ("POST", "research") => Some(Operation::Research(id.into())),
        ("POST", "cancel") => Some(Operation::Cancel(id.into())),
        ("DELETE", "") => Some(Operation::Delete(id.into())),
        _ => None,
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub(super) struct Budget {
    pub(super) max_run_seconds: f64,
    pub(super) max_turns: f64,
    pub(super) max_total_tokens: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    pub(super) request_id: Option<String>,
    pub(super) original: String,
    pub(super) environment: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) research_effort: Option<String>,
    pub(super) auto_explain: Option<bool>,
    pub(super) explanation_language: Option<String>,
    #[serde(default)]
    pub(super) api_key: String,
    #[serde(default)]
    pub(super) solve: bool,
    #[serde(default)]
    pub(super) human_review: bool,
    pub(super) provider_id: Option<String>,
    pub(super) model: Option<String>,
    pub(super) max_run_seconds: Option<f64>,
    pub(super) max_total_tokens: Option<f64>,
    #[serde(default)]
    pub(super) research: Budget,
}

impl Input {
    fn parse(body: Value) -> Result<Self> {
        if body
            .as_object()
            .is_some_and(|object| object.values().any(Value::is_null))
        {
            return Err(BAD_INPUT);
        }
        let mut input: Self = serde_json::from_value(body).map_err(|_| BAD_INPUT)?;
        let range = |value: f64, min: u64, max: u64| {
            value == 0.0 || value.fract() == 0.0 && (min as f64..=max as f64).contains(&value)
        };
        let effort = |value: &str| matches!(value, "low" | "high" | "max");
        if let Some(model) = &mut input.model {
            *model = model
                .trim_matches(theoremos_lean::declarations::whitespace)
                .to_owned();
        }
        if !input.request_id.as_deref().is_none_or(|value| {
            (1..=128).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) || input.original.len() > 32_768
            || input
                .original
                .trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
            || !input
                .environment
                .as_deref()
                .is_none_or(|value| matches!(value, "standard" | "mathlib"))
            || !input.effort.as_deref().is_none_or(effort)
            || !input.research_effort.as_deref().is_none_or(effort)
            || !input
                .explanation_language
                .as_deref()
                .is_none_or(|value| matches!(value, "zh" | "en"))
            || !input
                .provider_id
                .as_deref()
                .is_none_or(|value| (1..=40).contains(&value.encode_utf16().count()))
            || !input.model.as_deref().is_none_or(|model| {
                (1..=128).contains(&model.len())
                    && model.as_bytes()[0].is_ascii_alphanumeric()
                    && model.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'/' | b'-')
                    })
            })
            || !input.api_key.is_empty()
                && (!(8..=4096).contains(&input.api_key.len())
                    || !input.api_key.bytes().all(|b| (0x21..=0x7e).contains(&b)))
            || !range(input.max_run_seconds.unwrap_or(0.0), 30, 1_800)
            || !range(input.max_total_tokens.unwrap_or(0.0), 10_000, 2_000_000)
            || !range(input.research.max_run_seconds, 30, 900)
            || !range(input.research.max_turns, 1, 20)
            || !range(input.research.max_total_tokens, 10_000, 100_000_000)
        {
            return Err(BAD_INPUT);
        }
        if input.human_review && !input.solve {
            return Err(ReadError::Http(400, "人工审核模式需要启用证明研究。"));
        }
        Ok(input)
    }
}

pub(super) struct Admission<'a> {
    pub root: &'a std::path::Path,
    pub queue: &'a Arc<Queue>,
    pub owner: &'a str,
    pub session: &'a str,
    pub readiness: &'a Value,
    pub input: Input,
}

pub(super) async fn handle(
    app: &Arc<App>,
    queue: &Arc<Queue>,
    mut request: Request<Incoming>,
    operation: Operation,
    accept: &str,
) -> std::result::Result<Resp, ErrBox> {
    let cookies = request
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|h| h.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(request.headers(), "x-csrf-token").to_owned();
    let service = app.clone();
    let initial_cookies = cookies.clone();
    let gate = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &initial_cookies,
            &csrf,
            service.secure,
            RequestScope::ControlJob,
        )
    })
    .await?;
    let (mut reply, session) = match gate {
        Ok(gate) => gate,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let owner = reply.owner.clone().unwrap();
    let body = if matches!(
        operation,
        Operation::Create | Operation::Confirm(_) | Operation::Research(_)
    ) {
        match read_json(&mut request).await {
            Ok(body) => body,
            Err(error) => return api_json(Err(error), accept),
        }
    } else {
        Value::Null
    };
    if let Operation::Research(id) = operation {
        let key = match body.as_object() {
            Some(fields) if fields.is_empty() => Some(""),
            Some(fields) if fields.len() == 1 => body["apiKey"].as_str().filter(|key| {
                key.is_empty()
                    || (8..=4096).contains(&key.len())
                        && key.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
            }),
            _ => None,
        };
        let Some(key) = key else {
            return api_json(Err(ReadError::Http(400, "请检查 API Key。")), accept);
        };
        let pending = {
            let mut sessions = app.sessions.lock().unwrap();
            match sessions.current(&app.data, &cookies, &session) {
                Ok(true) => queue.retry(&owner, &id, &cookies, &session, key),
                Ok(false) => Err(ReadError::Http(401, "会话已过期，请刷新页面。")),
                Err(error) => Err(error),
            }
        };
        let result = match pending {
            Ok(pending) => pending.await?,
            Err(error) => Err(error),
        };
        match result {
            Ok((status, body)) => {
                reply.status = status;
                reply.body = body;
                return app.finish_reply(reply, accept).await;
            }
            Err(error) => return api_json(Err(error), accept),
        }
    }
    let readiness = if matches!(operation, Operation::Create) {
        app.readiness.probe(&app.worker_image).await
    } else {
        Value::Null
    };
    let service = app.clone();
    let queue = queue.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        if !sessions.current(&service.data, &cookies, &session)? {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        match operation {
            Operation::Create => sessions.admit_formalization(Admission {
                root: &service.data,
                queue: &queue,
                owner: &owner,
                session: &session,
                readiness: &readiness,
                input: Input::parse(body)?,
            }),
            Operation::Confirm(id) => {
                let expected = body["evidenceSha256"]
                    .as_str()
                    .filter(|hash| {
                        body.as_object().is_some_and(|obj| obj.len() == 1)
                            && hash.len() == 64
                            && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    })
                    .ok_or(ReadError::Http(400, "请提供当前核对版本。"))?;
                Ok((
                    200,
                    json!({"formalization":queue.confirm(&owner, &id, expected)?}),
                ))
            }
            Operation::Cancel(id) => Ok((200, json!({"formalization":queue.cancel(&owner, &id)?}))),
            Operation::Delete(id) => Ok((200, queue.delete(&owner, &id)?)),
            Operation::Research(_) => unreachable!(),
        }
    })
    .await?;
    match result {
        Ok((status, body)) => {
            reply.status = status;
            reply.body = body;
        }
        Err(ReadError::Http(code, message)) => {
            reply.status = code as u16;
            reply.body = json!({"error":message});
        }
        Err(error) => return api_json(Err(error), accept),
    }
    app.finish_reply(reply, accept).await
}
