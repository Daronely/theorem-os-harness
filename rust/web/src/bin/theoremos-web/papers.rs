//! Paper drafts and downloads for independently accepted runs.
pub(crate) mod generation;
pub(crate) mod pdf;
pub(crate) mod queue;

use crate::{
    App, ErrBox, ReadError, Resp, api_json, field, full, identity, proof_download,
    proof_explanations, read_json,
};
use chrono::{Datelike, Local, Timelike};
use hyper::{Request, Response, body::Incoming};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use theoremos_library::stored_zip;
use url::Url;

const BAD_INPUT: ReadError = ReadError::Http(400, "请检查论文初稿的目标定理、语言和 API Key。");
const BAD_TARGET: ReadError = ReadError::Http(400, "这次运行没有对应的已验收目标定理。");
const NO_PROOF: ReadError = ReadError::Http(409, "只有通过独立验收的运行可以生成论文初稿。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");
const MISSING: ReadError = ReadError::Http(404, "论文初稿还没有生成。");

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Overview,
    Download,
    Pdf,
}
pub(crate) fn route(path: &str) -> Option<(&str, Operation)> {
    let (id, suffix) = path.strip_prefix("/api/runs/")?.split_once('/')?;
    if !crate::explanation_queue::run_id(id) {
        return None;
    }
    let op = match suffix {
        "paper" => Operation::Overview,
        "paper/download" => Operation::Download,
        "paper/pdf" => Operation::Pdf,
        _ => return None,
    };
    Some((id, op))
}

fn english() -> String {
    "en".into()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    target: Option<String>,
    #[serde(default = "english")]
    language: String,
    provider_id: Option<String>,
    model: Option<String>,
    #[serde(default)]
    api_key: String,
}

impl Input {
    fn parse(value: Value) -> Result<Self, ReadError> {
        if value
            .as_object()
            .is_some_and(|obj| obj.values().any(Value::is_null))
        {
            return Err(BAD_INPUT);
        }
        let mut input: Self = serde_json::from_value(value).map_err(|_| BAD_INPUT)?;
        let valid_provider = |id: &str| (1..=40).contains(&id.encode_utf16().count());
        if let Some(model) = &mut input.model {
            *model = model
                .trim_matches(theoremos_lean::declarations::whitespace)
                .into();
        }
        if !matches!(input.language.as_str(), "en" | "zh")
            || input
                .target
                .as_ref()
                .is_some_and(|t| !(1..=512).contains(&t.encode_utf16().count()))
            || input
                .provider_id
                .as_deref()
                .is_some_and(|id| !valid_provider(id))
            || input.model.as_deref().is_some_and(|model| {
                !(1..=128).contains(&model.len())
                    || !model.as_bytes()[0].is_ascii_alphanumeric()
                    || !model
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
            })
            || (!input.api_key.is_empty()
                && (!(8..=4096).contains(&input.api_key.len())
                    || !input.api_key.bytes().all(|b| (0x21..=0x7e).contains(&b))))
        {
            return Err(BAD_INPUT);
        }
        Ok(input)
    }

    fn from_url(url: &Url) -> Result<Self, ReadError> {
        let mut value = json!({});
        for (key, item) in url.query_pairs() {
            if matches!(key.as_ref(), "target" | "language") && value.get(key.as_ref()).is_none() {
                value[key.as_ref()] = item.as_ref().into();
            }
        }
        Self::parse(value)
    }
}

fn proof(run: &Value) -> Result<&str, ReadError> {
    run["result"]["proof"]
        .as_str()
        .filter(|proof| {
            !proof.is_empty()
                && run["status"] == "completed"
                && run["result"]["status"] == "evaluated_passed"
        })
        .ok_or(NO_PROOF)
}

struct Paper {
    run: Value,
    targets: Vec<(String, String)>,
    selected: usize,
    job: Option<Value>,
}

impl Paper {
    fn load(app: &App, owner: &str, run: &str, input: &Input) -> Result<Self, ReadError> {
        let mut saved = proof_explanations::owned_run(&app.data, owner, run)?;
        let run_value = saved["run"].take();
        let proof = proof(&run_value)?;
        let targets = proof_download::target_outline(&run_value, proof).map_err(|_| UNAVAILABLE)?;
        let selected = match &input.target {
            Some(target) => targets
                .iter()
                .position(|(name, _)| name == target)
                .ok_or(BAD_TARGET)?,
            _ if !targets.is_empty() => 0,
            _ => return Err(BAD_TARGET),
        };
        let job = app
            .papers
            .get(owner, run, &targets[selected].0, &input.language, proof)?;
        Ok(Self {
            run: run_value,
            targets,
            selected,
            job,
        })
    }

    fn draft(&self) -> Result<(String, String), ReadError> {
        let draft = self
            .job
            .as_ref()
            .and_then(|job| job.get("draft"))
            .ok_or(MISSING)?;
        let contents = |file| draft[file].as_str().map(str::to_owned).ok_or(MISSING);
        Ok((contents("template")?, contents("main")?))
    }
}

pub(crate) struct Choice {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub saved: Option<String>,
    pub server: Option<String>,
}

impl Choice {
    fn model<'a>(&self, paper: &'a Paper) -> &'a str {
        if let Some(job) = &paper.job
            && job["providerId"] == self.id
            && let Some(model) = job["model"].as_str().filter(|model| !model.is_empty())
        {
            return model;
        }
        if paper.run["providerId"] == self.id {
            return paper.run["model"].as_str().unwrap_or_default();
        }
        match self.id.as_str() {
            "sub2api" => "deepseek-flash",
            "openai" => "gpt-6.1-sol",
            _ => "",
        }
    }
}

fn default_provider<'a>(paper: &Paper, providers: &'a [Choice]) -> Option<&'a Choice> {
    let job = paper
        .job
        .as_ref()
        .and_then(|job| job["providerId"].as_str());
    [job, paper.run["providerId"].as_str(), Some("sub2api")]
        .into_iter()
        .flatten()
        .find_map(|id| providers.iter().find(|choice| choice.id == id))
        .or_else(|| providers.first())
}

fn overview(paper: Paper, input: Input, providers: Vec<Choice>) -> Value {
    let mut value = json!({
        "title":paper.run["title"], "target":paper.targets[paper.selected].0,
        "targets":paper.targets.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "language":input.language,
        "providers":providers.iter().map(|choice| json!({
            "id":choice.id, "name":choice.name, "defaultModel":choice.model(&paper),
            "key":if choice.saved.is_some() {"saved"} else if choice.server.is_some() {"server"} else {"required"},
        })).collect::<Vec<_>>(),
    });
    if let Some(choice) = default_provider(&paper, &providers) {
        value["defaultProviderId"] = choice.id.as_str().into();
    }
    if let Some(job) = paper.job {
        value["job"] = job;
    }
    value
}

fn start(
    app: &App,
    owner: String,
    paper: Paper,
    input: Input,
    providers: Vec<Choice>,
    run: &str,
) -> Result<Value, ReadError> {
    let choice = match &input.provider_id {
        Some(id) => providers.iter().find(|choice| &choice.id == id),
        None => default_provider(&paper, &providers),
    }
    .ok_or(ReadError::Http(
        409,
        "请选择已配置且支持 Responses API 的模型服务商。",
    ))?;
    let model = input.model.unwrap_or_else(|| choice.model(&paper).into());
    if model.is_empty() {
        return Err(ReadError::Http(400, "请填写模型名称。"));
    }
    let api_key = if input.api_key.is_empty() {
        choice.saved.clone().or_else(|| choice.server.clone())
    } else {
        Some(input.api_key)
    }
    .ok_or(ReadError::Http(400, "请填写 API Key。"))?;
    let reuse = paper.run["providerId"] == choice.id
        && paper.run["model"] == model
        && paper
            .run
            .get("harness")
            .is_none_or(|value| value == "codex");
    let effort = if reuse {
        paper.run["effort"]
            .as_str()
            .filter(|value| *value != "none")
            .map(str::to_owned)
    } else {
        (choice.id == "sub2api").then(|| "high".into())
    };
    let (target, statement) = paper.targets.into_iter().nth(paper.selected).unwrap();
    let provider = generation::Provider {
        base_url: choice.base_url.clone(),
        api_key,
        model,
        effort,
    };
    let source = generation::Source {
        target,
        statement,
        proof: proof(&paper.run)?.into(),
        language: input.language,
    };
    app.papers.start(owner, run, &choice.id, source, provider)
}

fn attachment(
    run: &str,
    language: &str,
    ext: &str,
    media: &str,
    body: Vec<u8>,
) -> Result<Resp, ErrBox> {
    Ok(Response::builder()
        .header("content-type", media)
        .header("content-length", body.len())
        .header(
            "content-disposition",
            format!(
                "attachment; filename=\"paper-{}-{language}.{ext}\"",
                &run[..8]
            ),
        )
        .header("cache-control", "no-store")
        .body(full(body))?)
}

fn zip(template: &str, main: &str) -> Vec<u8> {
    let now = Local::now();
    let day = ((now.year().saturating_sub(1980).max(0) as u16) << 9)
        | (now.month() as u16) << 5
        | now.day() as u16;
    let time = (now.hour() as u16) << 11 | (now.minute() as u16) << 5 | (now.second() as u16 / 2);
    stored_zip::write(
        &[
            ("template.tex", template.as_bytes()),
            ("main.tex", main.as_bytes()),
        ],
        day,
        time,
    )
}

async fn create(
    app: &Arc<App>,
    req: &mut Request<Incoming>,
    run: String,
    accept: &str,
    cookies: String,
) -> Result<Resp, ErrBox> {
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let admit = |app: Arc<App>, cookies: String, csrf: String| {
        tokio::task::spawn_blocking(move || {
            app.sessions.lock().unwrap().begin_request(
                &app.data,
                &cookies,
                &csrf,
                app.secure,
                identity::RequestScope::CreateJob,
            )
        })
    };
    let (reply, session) = match admit(app.clone(), cookies.clone(), csrf.clone()).await? {
        Ok(result) => result,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = match read_json(req).await.and_then(Input::parse) {
        Ok(input) => input,
        Err(error) => return api_json(Err(error), accept),
    };
    let service = app.clone();
    let result = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (mut reply, current) = sessions.begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            identity::RequestScope::CreateJob,
        )?;
        if session != current {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        if reply.status == 200 {
            if run == crate::run_reads::SAMPLE && sessions.sample().is_some() {
                return Err(ReadError::Http(
                    403,
                    "示例运行只读。新建研究后可以提交指导、编辑计划和归档。",
                ));
            }
            let owner = reply.owner.clone().ok_or(UNAVAILABLE)?;
            let paper = Paper::load(&service, &owner, &run, &input)?;
            let providers = sessions.provider_choices(&service.data, &current, true)?;
            reply.body = json!({"job":start(&service, owner, paper, input, providers, &run)?});
            reply.status = 202;
        }
        Ok(reply)
    })
    .await?;
    match result {
        Ok(reply) => app.finish_reply(reply, accept).await,
        Err(error) => api_json(Err(error), accept),
    }
}

pub(crate) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    url: &Url,
    run: String,
    op: Operation,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    if req.method() == "POST" && matches!(op, Operation::Overview) {
        return create(app, &mut req, run, accept, cookies).await;
    }
    if req.method() != "GET" {
        return api_json(Err(ReadError::Http(405, "请求方法不受支持。")), accept);
    }
    let target = url.clone();
    let service = app.clone();
    let (reply, view) = match tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (reply, session) = sessions.begin_request(
            &service.data,
            &cookies,
            "",
            service.secure,
            identity::RequestScope::OwnedRead,
        )?;
        if reply.status != 200 {
            return Ok((reply, None));
        }
        let input = Input::from_url(&target)?;
        let paper = Paper::load(
            &service,
            reply.owner.as_deref().ok_or(UNAVAILABLE)?,
            &run,
            &input,
        )?;
        let providers = if matches!(op, Operation::Overview) {
            sessions.provider_choices(&service.data, &session, true)?
        } else {
            Vec::new()
        };
        Ok((reply, Some((input, paper, providers))))
    })
    .await?
    {
        Ok(result) => result,
        Err(error) => return api_json(Err(error), accept),
    };
    let Some((input, paper, providers)) = view else {
        return app.finish_reply(reply, accept).await;
    };
    let mut response = match op {
        Operation::Overview => api_json(Ok(overview(paper, input, providers)), accept)?,
        Operation::Download | Operation::Pdf => {
            let (template, main) = match paper.draft() {
                Ok(contents) => contents,
                Err(error) => return api_json(Err(error), accept),
            };
            let run = paper.run["id"].as_str().ok_or("missing paper run")?;
            if matches!(op, Operation::Pdf) {
                match app.paper_pdf.compile(&template, &main).await {
                    Ok(pdf) => attachment(run, &input.language, "pdf", "application/pdf", pdf)?,
                    Err(error) => error.response(),
                }
            } else {
                attachment(
                    run,
                    &input.language,
                    "zip",
                    "application/zip",
                    zip(&template, &main),
                )?
            }
        }
    };
    for cookie in reply.cookies {
        response.headers_mut().append("set-cookie", cookie.parse()?);
    }
    if let Some(owner) = reply.owner {
        response
            .headers_mut()
            .insert("x-theoremos-owner", owner.parse()?);
    }
    Ok(response)
}
