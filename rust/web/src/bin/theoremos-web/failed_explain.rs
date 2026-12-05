//! Answer a question about one recorded Lean check without mutating the run.
mod context;

use crate::{
    App, ErrBox, ReadError, Resp, api_json, field, identity,
    papers::generation::responses::explain_check, proof_explanations, read_json,
    trajectory::Selection,
};
use context::Input;
use hyper::{Request, body::Incoming};
use serde_json::json;
use std::sync::Arc;

const EXPIRED: ReadError = ReadError::Http(401, "会话已过期，请刷新页面。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");

pub(super) fn route(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/api/runs/")?.strip_suffix("/explain")?;
    crate::explanation_queue::run_id(id).then_some(id)
}

pub(super) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    run: String,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let (service, session_cookies, session_csrf) = (app.clone(), cookies.clone(), csrf.clone());
    let admitted = tokio::task::spawn_blocking(move || {
        service.sessions.lock().unwrap().begin_request(
            &service.data,
            &session_cookies,
            &session_csrf,
            service.secure,
            identity::RequestScope::CreateJob,
        )
    })
    .await?;
    let (reply, session) = match admitted {
        Ok(result) => result,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = match read_json(&mut req).await.and_then(Input::parse) {
        Ok(input) => input,
        Err(error) => return api_json(Err(error), accept),
    };
    let service = app.clone();
    let prepared = tokio::task::spawn_blocking(move || {
        let owner = reply.owner.as_deref().ok_or(UNAVAILABLE)?;
        let providers = {
            let sessions = service.sessions.lock().unwrap();
            if run == crate::run_reads::SAMPLE && sessions.sample().is_some() {
                return Err(ReadError::Http(
                    403,
                    "示例运行只读。新建研究后可以提交指导、编辑计划和归档。",
                ));
            }
            sessions.provider_choices(&service.data, &session, false)?
        };
        let mut saved = proof_explanations::owned_run(&service.data, owner, &run)?;
        let saved = saved["run"].take();
        let provider = providers
            .into_iter()
            .find(|p| saved["providerId"] == p.id)
            .ok_or(ReadError::Http(409, "这次运行的模型服务已不在配置中。"))?;
        let key = if input.api_key.is_empty() {
            provider.saved.or(provider.server)
        } else {
            Some(input.api_key.clone())
        }
        .ok_or(ReadError::Http(400, "请填写 API Key。"))?;
        let path = service
            .data
            .join("owners")
            .join(owner)
            .join("runs")
            .join(run);
        let detail = service.trajectories.explanation(
            &path,
            &Selection {
                task: input.task_id.clone(),
                commit: input.commit.clone(),
                version: input.task_version.clone(),
                receipt: input.receipt_id.clone(),
                at: input.check_at,
            },
        )?;
        let messages = context::prompt(&saved, &detail, &input)?;
        let model = saved["model"].as_str().ok_or(UNAVAILABLE)?.to_owned();
        Ok((session, provider.base_url, key, model, messages))
    })
    .await?;
    let (session, base_url, key, model, messages) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => return api_json(Err(error), accept),
    };
    let service = app.clone();
    let admitted = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (reply, current) = sessions.begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            identity::RequestScope::CreateJob,
        )?;
        if current != session {
            return Err(EXPIRED);
        }
        let permit = if reply.status == 200 {
            Some(
                service
                    .conversations
                    .reserve_answer(reply.owner.as_deref().ok_or(UNAVAILABLE)?)?,
            )
        } else {
            None
        };
        Ok((reply, permit))
    })
    .await?;
    let (mut reply, permit) = match admitted {
        Ok(admitted) => admitted,
        Err(error) => return api_json(Err(error), accept),
    };
    let Some(_permit) = permit else {
        return app.finish_reply(reply, accept).await;
    };
    // Dropping the request drops the provider stream and releases the owner's permit.
    match explain_check(&base_url, &key, &model, context::INSTRUCTIONS, messages).await {
        Ok(answer) => reply.body = answer,
        Err(error) => {
            reply.status = 502;
            reply.body = json!({"error":error});
        }
    }
    app.finish_reply(reply, accept).await
}
