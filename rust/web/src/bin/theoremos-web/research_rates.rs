//! Account-local model prices used to estimate research costs.
use crate::{
    App, ErrBox, ReadError, Resp, api_json, community_account::writable, field,
    identity::RequestScope, read_json, record_file,
};
use hyper::{Request, body::Incoming};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) fn file(data: &Path, owner: &str) -> PathBuf {
    data.join("owners").join(owner).join("usage-rates.json")
}

pub(super) fn rates(file: &Path) -> Result<Vec<Value>, ReadError> {
    let mut record = record_file::read_record(file)?.unwrap_or(Value::Null);
    if record.is_null() {
        return Ok(Vec::new());
    }
    record
        .as_array_mut()
        .map(std::mem::take)
        .ok_or_else(|| ReadError::Invalid("invalid research usage rates".to_owned()))
}

fn write(file: &Path, mut input: Value) -> Result<Value, ReadError> {
    let field_length = |key: &str, max: usize| {
        input[key]
            .as_str()
            .is_some_and(|value| (1..=max).contains(&value.encode_utf16().count()))
    };
    if input.as_object().is_none_or(|object| object.len() != 5)
        || !field_length("providerId", 128)
        || !field_length("model", 200)
        || !field_length("requestId", 200)
        || !matches!(input["currency"].as_str(), Some("CNY" | "USD"))
        || !input["perMillion"]
            .as_f64()
            .is_some_and(|amount| (0.0..=1_000_000.0).contains(&amount))
    {
        return Err(ReadError::Http(
            400,
            "请填写有效的模型、币种和每百万 Token 单价。",
        ));
    }
    input.as_object_mut().unwrap().remove("requestId");
    let mut rates = rates(file)?;
    rates.retain(|price| {
        price["providerId"] != input["providerId"] || price["model"] != input["model"]
    });
    if rates.len() >= 64 {
        return Err(ReadError::Http(409, "最多保存 64 项模型单价。"));
    }
    rates.push(input.clone());
    record_file::write_record(file, &rates)?;
    Ok(json!({"item":input}))
}

pub(super) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let read = req.method() == "GET";
    let scope = if read {
        RequestScope::ResearchRead
    } else {
        RequestScope::ResearchWrite
    };
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let state = app.clone();
    let original_cookie = cookies.clone();
    let admission = tokio::task::spawn_blocking(move || {
        state.sessions.lock().unwrap().begin_request(
            &state.data,
            &original_cookie,
            &csrf,
            state.secure,
            scope,
        )
    })
    .await?;
    let (mut reply, session) = match admission {
        Ok(admission) => admission,
        Err(ReadError::Http(401, _)) if read => {
            return api_json(Err(ReadError::Http(401, "请先登录。")), accept);
        }
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let file = file(&app.data, reply.owner.as_deref().unwrap());
    let result = if read {
        tokio::task::spawn_blocking(move || rates(&file).map(|items| json!({"items":items})))
            .await?
    } else {
        match read_json(&mut req).await {
            Ok(input) => {
                let state = app.clone();
                tokio::task::spawn_blocking(move || {
                    // Serialize the update with concurrent edits and account deletion.
                    let mut sessions = state.sessions.lock().unwrap();
                    if !sessions.admission_current(
                        &state.data,
                        &cookies,
                        &session,
                        chrono::Utc::now().timestamp_millis(),
                    )? {
                        return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
                    }
                    if !writable(&state.data)? {
                        return Err(ReadError::Http(503, "服务暂不接收研究修改，请稍后重试。"));
                    }
                    write(&file, input)
                })
                .await?
            }
            Err(error) => Err(error),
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
    app.finish_reply(reply, accept).await
}
