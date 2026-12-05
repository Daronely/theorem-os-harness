//! Serve saved explanations after checking their evidence against the owned run.
use crate::{
    App, ErrBox, ReadError, Resp, api_json, explanation_queue, field, full, identity, read_json,
};
use hyper::{Request, Response, body::Incoming};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
    sync::{Arc, LazyLock},
};
use theoremos_lean::declarations::{Mode, qualified_names, scan};
use theoremos_library::{
    informalization::{evidence, report},
    lean_task::current_environment,
};
use url::Url;

const NO_PROOF: ReadError = ReadError::Http(409, "这次运行没有可讲解的候选证明。");
const BAD_TARGET: ReadError = ReadError::Http(400, "请检查讲解的目标定理与语言。");
const MISSING: ReadError = ReadError::Http(404, "这份讲解还没有生成。");
const MISSING_RUN: ReadError = ReadError::Http(404, "运行不存在或不属于当前会话。");
const CHANGED: ReadError = ReadError::Http(409, "已保存的讲解与这次运行的证明不一致。");
const MISMATCH: &str = "explanation_evidence_mismatch";
const INVALID: &str = "explanation_evidence_invalid";

#[derive(Default)]
pub struct ReadView {
    pub active: HashMap<String, Value>,
    pub generation: Option<Value>,
}

pub fn accepted(run: &Value) -> bool {
    run["status"] == "completed" && run["result"]["status"] == "evaluated_passed" && reviewed(run)
}

pub(super) fn reviewed(run: &Value) -> bool {
    let formalization = &run["formalization"];
    formalization.is_null()
        || (formalization["evidenceSha256"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
            && formalization["confirmedAt"]
                .as_str()
                .is_some_and(|value| !value.is_empty())
            && (formalization.get("confirmation").is_none()
                || matches!(
                    formalization["confirmation"].as_str(),
                    Some("manual" | "automatic")
                )))
}

pub fn gateway(provider: &Value) -> bool {
    provider["id"] == "sub2api"
        && provider.get("harness").is_none_or(|value| value == "codex")
        && provider["baseUrl"]
            .as_str()
            .and_then(|url| Url::parse(url).ok())
            .is_some_and(|url| url.scheme() == "http" && matches!(url.path(), "/v1" | "/v1/"))
}

pub fn effort(value: &Value) -> &'static str {
    match value.as_str() {
        Some("low") => "low",
        Some("medium" | "high") => "high",
        _ => "max",
    }
}

pub(super) fn targets(original: &str, proof: &str) -> (Vec<String>, usize) {
    let original: HashSet<_> = qualified_names(original, &scan(original, Mode::Named))
        .into_iter()
        .collect();
    let declarations = scan(proof, Mode::Named);
    let targets = declarations
        .iter()
        .zip(qualified_names(proof, &declarations))
        .filter(|(decl, name)| decl.kind == "theorem" && original.contains(name))
        .take(128)
        .map(|(_, name)| name)
        .collect();
    (targets, declarations.len())
}

fn selection(url: &Url, targets: &[String]) -> Result<(String, String), ReadError> {
    let param = |key| {
        url.query_pairs()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.into_owned())
    };
    let target = param("target").unwrap_or_default();
    let language = param("language")
        .filter(|value| matches!(value.as_str(), "zh" | "en"))
        .ok_or(BAD_TARGET)?;
    if !targets.contains(&target) {
        return Err(BAD_TARGET);
    }
    Ok((target, language))
}

pub(super) fn control_route<'a>(method: &str, path: &'a str) -> Option<&'a str> {
    let (id, op) = path.strip_prefix("/api/runs/")?.split_once('/')?;
    (explanation_queue::run_id(id)
        && matches!(
            (method, op),
            ("POST", "explanations/cancel") | ("DELETE", "explanations/item")
        ))
    .then_some(id)
}

pub(super) fn create_route(path: &str) -> Option<&str> {
    let id = path
        .strip_prefix("/api/runs/")?
        .strip_suffix("/explanations")?;
    explanation_queue::run_id(id).then_some(id)
}

pub(super) fn owned_run(root: &Path, owner: &str, id: &str) -> Result<Value, ReadError> {
    identity::record(
        &root
            .join("owners")
            .join(owner)
            .join("runs")
            .join(id)
            .join("run.json"),
    )?
    .filter(|record| {
        record["owner"]
            .as_str()
            .is_some_and(|saved| identity::digest(saved) == owner)
            && record["run"]["id"] == id
    })
    .ok_or(MISSING_RUN)
}

pub(super) fn proof(run: &Value) -> Result<&str, ReadError> {
    run["result"]["proof"]
        .as_str()
        .filter(|proof| !proof.is_empty())
        .ok_or(NO_PROOF)
}

pub(super) async fn create(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    id: String,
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
    let service = app.clone();
    let gate = tokio::task::spawn_blocking(move || {
        let (reply, session) = service.sessions.lock().unwrap().begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            identity::RequestScope::CreateJob,
        )?;
        Ok::<_, ReadError>((reply, session, cookies, csrf))
    })
    .await?;
    let (reply, session, cookies, csrf) = match gate {
        Ok(result) => result,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let input = match read_json(&mut req)
        .await
        .and_then(identity::ExplanationInput::parse)
    {
        Ok(input) => input,
        Err(error) => return finish_creation(app, reply, Err(error), accept).await,
    };
    let service = app.clone();
    let initial = tokio::task::spawn_blocking(move || {
        let sessions = service.sessions.lock().unwrap();
        let result = sessions
            .admit_explanation(
                &service.data,
                &session,
                reply.owner.as_deref().unwrap(),
                &id,
                &input,
                false,
            )
            .and_then(|_| sessions.explanation_image());
        (reply, session, id, input, result)
    })
    .await?;
    let (reply, session, id, input, image) = initial;
    let image = match image {
        Ok(image) => image,
        Err(error) => return finish_creation(app, reply, Err(error), accept).await,
    };
    if app.readiness.probe(&image).await["ready"] != true {
        return finish_creation(
            app,
            reply,
            Err(ReadError::Http(
                503,
                "运行环境尚未就绪，请先构建 worker 镜像。",
            )),
            accept,
        )
        .await;
    }
    let service = app.clone();
    let admitted = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (verified, current) = sessions.begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            identity::RequestScope::CreateJob,
        )?;
        if current != session {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        if verified.status != 200 {
            return Ok((verified, None));
        }
        let outcome = sessions.admit_explanation(
            &service.data,
            &session,
            verified.owner.as_deref().unwrap(),
            &id,
            &input,
            true,
        );
        Ok((verified, Some(outcome)))
    })
    .await?;
    match admitted {
        Ok((reply, Some(outcome))) => finish_creation(app, reply, outcome, accept).await,
        Ok((reply, None)) => app.finish_reply(reply, accept).await,
        Err(error) => finish_creation(app, reply, Err(error), accept).await,
    }
}

async fn finish_creation(
    app: &App,
    mut reply: identity::Reply,
    outcome: Result<(u16, Value), ReadError>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    match outcome {
        Ok((status, body)) => {
            reply.status = status;
            reply.body = body;
        }
        Err(ReadError::Http(status, message)) => {
            reply.status = status as u16;
            reply.body = json!({"error":message});
        }
        Err(error) => return api_json(Err(error), accept),
    }
    app.finish_reply(reply, accept).await
}

pub(super) async fn control(
    app: &Arc<App>,
    req: &Request<Incoming>,
    url: Url,
    id: String,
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
    let delete = req.method() == "DELETE";
    let service = app.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (mut reply, _) = sessions.begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            identity::RequestScope::ControlJob,
        )?;
        if reply.status != 200 {
            return Ok(reply);
        }
        let queue = sessions.explanations.clone();
        let sample = (id == crate::run_reads::SAMPLE)
            .then(|| sessions.sample().cloned())
            .flatten();
        drop(sessions);
        let change = || {
            let owner = reply.owner.as_deref().unwrap();
            let is_sample = sample.is_some();
            let saved = match sample {
                Some(sample) => sample,
                None => owned_run(&service.data, owner, &id)?,
            };
            let run = &saved["run"];
            let proof = proof(run)?;
            let (targets, _) = targets(run["source"].as_str().unwrap_or_default(), proof);
            let (target, language) = selection(&url, &targets)?;
            if is_sample {
                return Err(MISSING);
            }
            let queue = queue.ok_or(ReadError::Http(503, "服务暂时不可用。"))?;
            Ok(queue.control(
                delete,
                saved["owner"].as_str().unwrap().to_owned(),
                id,
                target,
                language,
            ))
        };
        match change() {
            Ok((status, body)) => {
                reply.status = status;
                reply.body = body;
            }
            Err(ReadError::Http(status, error)) => {
                reply.status = status as u16;
                reply.body = json!({"error":error});
            }
            Err(error) => return Err(error),
        }
        Ok(reply)
    })
    .await?;
    match reply {
        Ok(reply) => app.finish_reply(reply, accept).await,
        Err(error) => api_json(Err(error), accept),
    }
}

pub(super) fn summary(mut record: Value) -> Value {
    if let Some(fields) = record.as_object_mut() {
        fields.shift_remove("document");
    }
    record
}

pub(super) fn list(
    dir: &Path,
    mut active: HashMap<String, Value>,
) -> Result<Vec<Value>, ReadError> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => Some(entries),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    for entry in entries.into_iter().flatten() {
        let entry = entry?;
        let name = entry.file_name();
        let Some(key) = name.to_str().filter(|key| {
            key.len() == 64 && key.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
        }) else {
            continue;
        };
        if !active.contains_key(key)
            && let Some(saved) = identity::record(&entry.path().join("record.json"))?
        {
            active.insert(key.to_owned(), saved);
        }
    }
    let mut items = active.into_iter().collect::<Vec<_>>();
    items.sort_by(|(left_key, left), (right_key, right)| {
        left["createdAt"]
            .as_str()
            .cmp(&right["createdAt"].as_str())
            .then_with(|| left_key.cmp(right_key))
    });
    Ok(items
        .into_iter()
        .map(|(_, record)| summary(record))
        .collect())
}

fn matches_source(proof: &str, units: &Value) -> bool {
    let proof = proof.replace("\r\n", "\n");
    let mut offset = 0;
    let lines = proof
        .split('\n')
        .map(|line| {
            let start = offset;
            offset += line.len() + 1;
            (start, line)
        })
        .collect::<Vec<_>>();
    let position = |line: &Value, column: &Value| -> Option<usize> {
        let (start, text) = lines.get(usize::try_from(line.as_u64()?).ok()?.checked_sub(1)?)?;
        let column = usize::try_from(column.as_u64()?).ok()?;
        let byte = text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(text.len()))
            .nth(column)?;
        Some(start + byte)
    };
    units.as_array().is_some_and(|units| {
        units.iter().all(|unit| {
            if unit["file"] != "Submission.lean" || unit["module"] != "Submission" {
                return false;
            }
            let range = &unit["range"];
            let start = position(&range["line"], &range["column"]);
            let end = position(&range["endLine"], &range["endColumn"]);
            start
                .zip(end)
                .and_then(|(start, end)| proof.get(start..end))
                .is_some_and(|slice| {
                    unit["source"]
                        .as_str()
                        .is_some_and(|source| source.replace("\r\n", "\n") == slice)
                })
        })
    })
}

pub(super) fn verify(
    saved: &Value,
    proof: &str,
    target: &str,
    language: &str,
    run: &Value,
) -> Result<(Value, String), &'static str> {
    let (evidence, markdown) = evidence::verify(saved).map_err(|_| INVALID)?;
    let environment = run["environment"]
        .as_str()
        .and_then(current_environment)
        .ok_or(MISMATCH)?;
    let Some(sources) = evidence["sources"].as_array() else {
        return Err(MISMATCH);
    };
    let [source] = sources.as_slice() else {
        return Err(MISMATCH);
    };
    if evidence["target"] != target
        || evidence["language"] != language
        || source["file"] != "Submission.lean"
        || source["module"] != "Submission"
        || source["sha256"] != identity::digest(proof)
        || evidence["toolchain"] != environment["toolchain"]
        || evidence["mathlibRevision"] != environment["mathlibRevision"]
        || !matches_source(proof, &evidence["outline"]["units"])
    {
        return Err(MISMATCH);
    }
    Ok((evidence, markdown))
}

fn filename(run_id: &str, target: &str, language: &str) -> String {
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new("[^A-Za-z0-9_.-]+").unwrap());
    let name = SPECIAL.replace_all(target, "_");
    let name = name.trim_matches(['.', '_']);
    let name = if name.is_empty() {
        "theorem"
    } else {
        &name[..name.len().min(80)]
    };
    format!("theoremos-{}-{name}-{language}.md", &run_id[..8])
}

pub fn response(
    run: &Value,
    dir: &Path,
    url: &Url,
    op: &str,
    sample: bool,
    accept: &str,
    mut view: ReadView,
) -> Result<Resp, ErrBox> {
    let send = |result| api_json(result, accept);
    let proof = match proof(run) {
        Ok(proof) => proof,
        Err(error) => return send(Err(error)),
    };
    let (targets, declarations) = targets(run["source"].as_str().unwrap_or_default(), proof);
    let dir = dir.join("explanations");
    if op == "explanations" {
        let explanations = if sample {
            Vec::new()
        } else {
            match list(&dir, view.active) {
                Ok(items) => items,
                Err(error) => return send(Err(error)),
            }
        };
        let mut source = json!({"proof":proof});
        for key in [
            "id",
            "title",
            "environment",
            "providerId",
            "model",
            "effort",
        ] {
            if let Some(value) = run.get(key) {
                source[key] = value.clone();
            }
        }
        let targets: Vec<_> = targets
            .into_iter()
            .map(|name| json!({"name":name,"declarations":declarations}))
            .collect();
        return send(Ok(
            json!({"run":source,"targets":targets,"explanations":explanations,"generation":view.generation}),
        ));
    }
    let (target, language) = match selection(url, &targets) {
        Ok(pair) => pair,
        Err(error) => return send(Err(error)),
    };
    if sample {
        return send(Err(MISSING));
    }
    let key = identity::digest(&format!("{language}\n{target}"));
    if op == "explanations/item"
        && let Some(current) = view.active.remove(&key)
    {
        return send(Ok(json!({"explanation":summary(current)})));
    }
    let dir = dir.join(key);
    let stored = match identity::record(&dir.join("record.json")) {
        Ok(Some(stored)) => stored,
        Ok(None) => return send(Err(MISSING)),
        Err(error) => return send(Err(error)),
    };
    let approved = stored["status"] == "approved";
    if op == "explanations/item" {
        let mut stored = summary(stored);
        if approved {
            let result = match identity::record(&dir.join("evidence.json")) {
                Ok(Some(value)) => verify(&value, proof, &target, &language, run),
                Ok(None) => Err(INVALID),
                Err(_) => Err("explanation_failed"),
            };
            match result.map_err(str::to_owned).and_then(|(evidence, _)| {
                report::document(
                    &evidence,
                    &json!({"file":"Submission.lean","text":proof}),
                    None,
                )
            }) {
                Ok(document) => stored["document"] = document,
                Err(reason) => stored["reason"] = reason.into(),
            }
        }
        return send(Ok(json!({"explanation":stored})));
    }
    if !approved {
        return send(Err(MISSING));
    }
    let saved = match identity::record(&dir.join("evidence.json")) {
        Ok(Some(saved)) => saved,
        Ok(None) => return send(Err(MISSING)),
        Err(error) => return send(Err(error)),
    };
    let Ok((_, markdown)) = verify(&saved, proof, &target, &language, run) else {
        return send(Err(CHANGED));
    };
    let file = filename(run["id"].as_str().unwrap(), &target, &language);
    Ok(Response::builder()
        .header("content-type", "text/markdown; charset=utf-8")
        .header("content-length", markdown.len().to_string())
        .header(
            "content-disposition",
            format!("attachment; filename=\"{file}\""),
        )
        .header("cache-control", "no-store")
        .body(full(markdown))?)
}
