//! Persistent workbench conversations with independent provider requests.
mod context;
mod records;

use crate::{
    App, ErrBox, ReadError, Resp, api_json, field, identity,
    papers::{Choice, generation::responses::stream_chat},
    read_json,
};
use hyper::{Request, body::Incoming};
use records::{Records, Resources, interrupted, messages, messages_mut};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use theoremos_lean::declarations::whitespace;
use tokio::sync::{oneshot, watch};

const MISSING: ReadError = ReadError::Http(404, "对话不存在或不属于当前账号。");
const UNAVAILABLE: ReadError = ReadError::Http(503, "服务暂时不可用。");
const BUSY: &str = "上一个问题还在回答，请先等它结束或停止。";
const STOPPED: &str = "已停止回答。";
const RATE: &str = "提问太频繁，请过几分钟再问。";
const SAVE_ERROR: &str = "回答未能保存，请在服务恢复后重新发送这个问题。";

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
fn uuid() -> Result<String, ReadError> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned())
}

struct Active {
    conversation: String,
    reply: String,
    last_text: String,
    last_save: Option<Instant>,
    flush_scheduled: bool,
    cancel: oneshot::Sender<()>,
    finishing: watch::Receiver<bool>,
}

#[derive(Default)]
struct State {
    active: HashMap<String, Active>,
    finishing: HashMap<String, watch::Receiver<bool>>,
    transient: HashSet<String>,
    rates: HashMap<String, Vec<Instant>>,
    closed: bool,
}
impl State {
    fn charge(&mut self, owner: &str) -> bool {
        let now = Instant::now();
        self.rates.retain(|_, entries| {
            entries.retain(|at| now.duration_since(*at) < Duration::from_secs(600));
            !entries.is_empty()
        });
        let entries = self.rates.entry(owner.into()).or_default();
        if entries.len() >= 20 {
            return false;
        }
        entries.push(now);
        true
    }
}

pub(crate) struct Store {
    records: Records,
    state: Mutex<State>,
}

pub(crate) struct AnswerPermit {
    store: Arc<Store>,
    owner: String,
}

impl Drop for AnswerPermit {
    fn drop(&mut self) {
        self.store
            .state
            .lock()
            .unwrap()
            .transient
            .remove(&self.owner);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Association {
    formalization_id: Option<String>,
    run_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Title {
    title: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Question {
    text: String,
    request_id: Option<String>,
    #[serde(default)]
    api_key: String,
}
impl Question {
    fn parse(body: Value) -> Result<Self, ReadError> {
        const BAD: ReadError = ReadError::Http(400, "请检查问题内容与 API Key。");
        let mut question: Self = decode(body, BAD)?;
        question.text = question.text.trim_matches(whitespace).into();
        if !(1..=4000).contains(&question.text.encode_utf16().count())
            || question.request_id.as_deref().is_some_and(|id| {
                !(1..=128).contains(&id.len())
                    || !id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            })
            || (!question.api_key.is_empty()
                && (!(8..=4096).contains(&question.api_key.len())
                    || !question.api_key.bytes().all(|c| (0x21..=0x7e).contains(&c))))
        {
            return Err(BAD);
        }
        Ok(question)
    }

    fn replay(&self, row: &Value) -> Result<bool, ReadError> {
        let Some(id) = &self.request_id else {
            return Ok(false);
        };
        let found = messages(row).iter().find(|item| {
            item["role"] == "user" && item["kind"] == "text" && item["requestId"] == *id
        });
        match found {
            None => Ok(false),
            Some(item) if item["text"] == self.text => Ok(true),
            Some(_) => Err(ReadError::Http(
                409,
                "发送编号已用于另一条问题，请重新发送。",
            )),
        }
    }
}
fn decode<T: serde::de::DeserializeOwned>(body: Value, bad: ReadError) -> Result<T, ReadError> {
    if body
        .as_object()
        .is_some_and(|obj| obj.values().any(Value::is_null))
    {
        return Err(bad);
    }
    serde_json::from_value(body).map_err(|_| bad)
}

struct Credentials {
    base_url: String,
    key: String,
    model: String,
}
fn credentials(
    mut providers: Vec<Choice>,
    resources: &Resources,
    key: String,
) -> Result<Credentials, ReadError> {
    let run = resources.run.as_ref();
    let formalization = resources.formalization.as_ref();
    let provider_id = run
        .and_then(|r| r["providerId"].as_str())
        .or_else(|| formalization.and_then(|f| f["providerId"].as_str()))
        .unwrap_or("sub2api");
    let index = providers
        .iter()
        .position(|p| p.id == provider_id)
        .ok_or(ReadError::Http(
            400,
            "当前服务没有配置这个题目使用的模型服务。",
        ))?;
    let provider = providers.swap_remove(index);
    let model = run
        .and_then(|r| r["model"].as_str())
        .or_else(|| formalization.and_then(|f| f["model"].as_str()))
        .unwrap_or(if provider_id == "sub2api" {
            "deepseek-flash"
        } else {
            "gpt-6.1-sol"
        })
        .into();
    let key = if key.is_empty() {
        provider.saved.or(provider.server)
    } else {
        Some(key)
    }
    .ok_or(ReadError::Http(400, "请填写 API Key。"))?;
    Ok(Credentials {
        base_url: provider.base_url,
        key,
        model,
    })
}

impl Store {
    pub(crate) fn saved_links(&self, owner: &str) -> Result<Vec<Value>, ReadError> {
        self.records.saved_links(owner)
    }

    pub(crate) fn saved_conversations(&self, owner: &str) -> Result<Vec<Value>, ReadError> {
        self.records.saved_conversations(&identity::digest(owner))
    }

    pub(crate) fn new(data: PathBuf, recover: bool) -> Result<Arc<Self>, ReadError> {
        let records = Records(data);
        if recover {
            records.recover()?;
        }
        Ok(Arc::new(Self {
            records,
            state: Mutex::default(),
        }))
    }

    fn start(
        self: &Arc<Self>,
        state: &mut State,
        owner: String,
        mut row: Value,
        question: Question,
        credentials: Credentials,
        sessions: Arc<Mutex<identity::Sessions>>,
    ) -> Result<Value, ReadError> {
        if state.closed {
            return Err(UNAVAILABLE);
        }
        if state.active.contains_key(&owner) {
            return Err(ReadError::Http(409, BUSY));
        }
        if messages(&row).len() >= 202 {
            return Err(ReadError::Http(429, "这段对话已达到消息上限，请新建对话。"));
        }

        let id = row["id"].as_str().ok_or(MISSING)?.to_owned();
        let reply = uuid()?;
        let question_id = uuid()?;
        let at = now();
        let mut sent = json!({"id":question_id,"role":"user","kind":"text","text":question.text,"createdAt":at,"status":"complete"});
        if let Some(request) = question.request_id {
            sent["requestId"] = request.into();
        }
        let mut answer = json!({"id":reply,"role":"assistant","kind":"text","text":"","createdAt":at,"status":"pending","replyTo":question_id});
        let refusal = if state.transient.contains(&owner) {
            Some(BUSY)
        } else if !state.charge(&owner) {
            Some(RATE)
        } else {
            None
        };
        if let Some(reason) = refusal {
            answer["status"] = "error".into();
            answer["error"] = reason.into();
        }
        messages_mut(&mut row).extend([sent, answer]);
        row["updatedAt"] = at.into();
        self.records.save(&owner, &row)?;
        if refusal.is_some() {
            return Ok(row);
        }

        let (cancel, cancelled) = oneshot::channel();
        let (done, finishing) = watch::channel(false);
        state.finishing.retain(|_, signal| !*signal.borrow());
        let previous = state.finishing.remove(&owner);
        state.active.insert(
            owner.clone(),
            Active {
                conversation: id.clone(),
                reply: reply.clone(),
                last_text: String::new(),
                last_save: None,
                flush_scheduled: false,
                cancel,
                finishing,
            },
        );
        let store = self.clone();
        tokio::spawn(async move {
            let work = async {
                if let Some(mut previous) = previous {
                    let _ = previous.wait_for(|completed| *completed).await;
                }
                let input = {
                    let live = sessions.lock().unwrap().formalization_live(&owner);
                    let state = store.state.lock().unwrap();
                    let Some(active) = state.active.get(&owner) else {
                        return Err(STOPPED.into());
                    };
                    if active.reply != reply {
                        return Err(STOPPED.into());
                    }
                    // Reopen the owned evidence at dispatch time, after a replaced answer has released its connection.
                    let (current, resources) = store
                        .records
                        .read(&owner, &id, &live)
                        .map_err(|_| "回答暂时失败，请重新发送这个问题。")?;
                    context::input(
                        &current,
                        resources.run.as_ref(),
                        resources.formalization.as_ref(),
                    )
                };
                stream_chat(
                    &credentials.base_url,
                    &credentials.key,
                    &credentials.model,
                    &context::instructions(),
                    input,
                    |text| store.checkpoint(&owner, &reply, text),
                )
                .await
            };
            let result = tokio::select! {
                biased;
                _ = cancelled => None,
                result = work => Some(result),
            };
            if let Some(result) = result {
                store.finish(&owner, &reply, result);
            }
            done.send_replace(true);
        });
        Ok(row)
    }

    fn write_reply(
        &self,
        owner: &str,
        active: &Active,
        update: impl FnOnce(&mut Value),
    ) -> Result<(), ReadError> {
        let mut current = self.records.raw(owner, &active.conversation)?;
        let Some(saved) = messages_mut(&mut current)
            .iter_mut()
            .find(|message| message["id"] == active.reply && message["status"] == "pending")
        else {
            return Ok(());
        };
        update(saved);
        current["updatedAt"] = now().into();
        self.records.save(owner, &current)
    }

    fn checkpoint(self: &Arc<Self>, owner: &str, reply: &str, text: &str) {
        const INTERVAL: Duration = Duration::from_millis(250);
        let mut state = self.state.lock().unwrap();
        let Some(active) = state.active.get_mut(owner).filter(|row| row.reply == reply) else {
            return;
        };
        active.last_text = text.into();
        if active.flush_scheduled {
            return;
        }
        if let Some(delay) = active
            .last_save
            .and_then(|last| INTERVAL.checked_sub(last.elapsed()))
        {
            active.flush_scheduled = true;
            let (store, owner, reply) = (self.clone(), owner.to_owned(), reply.to_owned());
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                store.flush(&mut store.state.lock().unwrap(), &owner, &reply);
            });
            return;
        }
        self.flush(&mut state, owner, reply);
    }

    fn flush(&self, state: &mut State, owner: &str, reply: &str) {
        let Some(active) = state.active.get_mut(owner).filter(|row| row.reply == reply) else {
            return;
        };
        active.flush_scheduled = false;
        if self
            .write_reply(owner, active, |saved| {
                saved["text"] = active.last_text.as_str().into()
            })
            .is_ok()
        {
            active.last_save = Some(Instant::now());
        } else if let Some(active) = state.active.remove(owner) {
            let _ = self.write_reply(owner, &active, |saved| {
                saved["status"] = "error".into();
                saved["error"] = SAVE_ERROR.into();
            });
            let _ = active.cancel.send(());
            state.finishing.insert(owner.into(), active.finishing);
        }
    }

    fn finish(&self, owner: &str, reply: &str, answer: Result<(String, bool), String>) {
        let mut state = self.state.lock().unwrap();
        if state.active.get(owner).is_none_or(|row| row.reply != reply) {
            return;
        }
        let active = state.active.remove(owner).unwrap();
        let saved = self.write_reply(owner, &active, |reply| match answer {
            Ok((text, clipped)) => {
                reply["text"] = text.into();
                reply["status"] = "complete".into();
                if clipped {
                    reply["truncated"] = true.into();
                }
            }
            Err(error) => {
                reply["text"] = active.last_text.as_str().into();
                reply["status"] = "error".into();
                reply["error"] = error.into();
            }
        });
        if saved.is_err() {
            let _ = self.write_reply(owner, &active, |reply| {
                reply["status"] = "error".into();
                reply["error"] = SAVE_ERROR.into();
            });
        }
        state.finishing.insert(owner.into(), active.finishing);
    }

    fn cancel(&self, state: &mut State, owner: &str, id: Option<&str>, save: bool) {
        if state
            .active
            .get(owner)
            .is_none_or(|job| id.is_some_and(|id| job.conversation != id))
        {
            return;
        }
        let active = state.active.remove(owner).unwrap();
        if save {
            let _ = self.write_reply(owner, &active, |reply| {
                reply["text"] = active.last_text.as_str().into();
                interrupted(reply, STOPPED);
            });
        }
        let _ = active.cancel.send(());
        state.finishing.insert(owner.into(), active.finishing);
    }

    pub(crate) fn stop_owner(&self, owner: &str, save: bool) {
        self.cancel(&mut self.state.lock().unwrap(), owner, None, save);
    }

    pub(crate) fn reserve_answer(self: &Arc<Self>, owner: &str) -> Result<AnswerPermit, ReadError> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(UNAVAILABLE);
        }
        if state.active.contains_key(owner)
            || state.transient.contains(owner)
            || state
                .finishing
                .get(owner)
                .is_some_and(|status| !*status.borrow())
        {
            return Err(ReadError::Http(
                429,
                "上一个问题还在回答，请等它结束或先停止。",
            ));
        }
        if !state.charge(owner) {
            return Err(ReadError::Http(429, RATE));
        }
        state.transient.insert(owner.into());
        Ok(AnswerPermit {
            store: self.clone(),
            owner: owner.into(),
        })
    }

    pub(crate) fn counts(&self) -> Value {
        let state = self.state.lock().unwrap();
        json!({"running":state.active.len() + state.transient.len(),"queued":0})
    }

    pub(crate) async fn close(&self) {
        let waiting = {
            let mut state = self.state.lock().unwrap();
            state.closed = true;
            let owners: Vec<_> = state.active.keys().cloned().collect();
            for owner in owners {
                self.cancel(&mut state, &owner, None, true);
            }
            std::mem::take(&mut state.finishing)
        };
        for (_, mut done) in waiting {
            let _ = done.wait_for(|completed| *completed).await;
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Route<'a> {
    List,
    Item(&'a str, &'a str),
}
pub(crate) fn route(path: &str) -> Option<Route<'_>> {
    if path == "/api/conversations" {
        return Some(Route::List);
    }
    let (id, suffix) = path
        .strip_prefix("/api/conversations/")?
        .split_once('/')
        .unwrap_or_else(|| (&path["/api/conversations/".len()..], ""));
    (crate::explanation_queue::run_id(id)
        && matches!(
            suffix,
            "" | "messages" | "stop" | "guidance" | "guidance-withdraw"
        ))
    .then_some(Route::Item(id, suffix))
}

enum Action {
    List,
    Read(String),
    Create(Association),
    Rename(String, Title),
    Delete(String),
    Stop(String),
    Guidance(String),
    Message(String, Question),
}
enum Selection {
    Immediate(Action),
    Create,
    Rename(String),
    Message(String),
}
fn select(method: &str, route: Route<'_>) -> Option<Selection> {
    let action = match (method, route) {
        ("GET", Route::List) => Action::List,
        ("POST", Route::List) => return Some(Selection::Create),
        ("GET", Route::Item(id, "")) => Action::Read(id.into()),
        ("PATCH", Route::Item(id, "")) => return Some(Selection::Rename(id.into())),
        ("DELETE", Route::Item(id, "")) => Action::Delete(id.into()),
        ("POST", Route::Item(id, "stop")) => Action::Stop(id.into()),
        ("POST", Route::Item(id, "guidance" | "guidance-withdraw")) => Action::Guidance(id.into()),
        ("POST", Route::Item(id, "messages")) => return Some(Selection::Message(id.into())),
        _ => return None,
    };
    Some(Selection::Immediate(action))
}
impl Selection {
    async fn parse(self, req: &mut Request<Incoming>) -> Result<Action, ReadError> {
        match self {
            Self::Immediate(action) => Ok(action),
            Self::Create => {
                const BAD: ReadError = ReadError::Http(400, "请选择要讨论的题目。");
                let association: Association = decode(read_json(req).await?, BAD)?;
                let ids = [&association.run_id, &association.formalization_id];
                let uuid = |id: &str| {
                    let pattern = regex::Regex::new(r"(?i)^(?:[a-f0-9]{8}-[a-f0-9]{4}-[1-8][a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}|00000000-0000-0000-0000-000000000000|ffffffff-ffff-ffff-ffff-ffffffffffff)$").unwrap();
                    pattern.is_match(id)
                };
                if ids.iter().all(|id| id.is_none())
                    || ids
                        .into_iter()
                        .filter_map(|id| id.as_deref())
                        .any(|id| !uuid(id))
                {
                    return Err(BAD);
                }
                Ok(Action::Create(association))
            }
            Self::Rename(id) => Ok(Action::Rename(
                id,
                decode(
                    read_json(req).await?,
                    ReadError::Http(400, "请输入不超过 80 字的对话标题。"),
                )?,
            )),
            Self::Message(id) => Ok(Action::Message(id, Question::parse(read_json(req).await?)?)),
        }
    }
}

pub(crate) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
    route: Route<'_>,
    accept: &str,
) -> Result<Resp, ErrBox> {
    let Some(selection) = select(req.method().as_str(), route) else {
        return api_json(Err(ReadError::Http(405, "请求方法不受支持。")), accept);
    };
    let cookies = req
        .headers()
        .get_all("cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect::<Vec<_>>()
        .join(";");
    let csrf = field(req.headers(), "x-csrf-token").to_owned();
    let scope = if req.method() == "GET" {
        identity::RequestScope::OwnedRead
    } else {
        identity::RequestScope::ControlJob
    };
    let service = app.clone();
    let (reply, initial, cookies, csrf) = match tokio::task::spawn_blocking(move || {
        let (reply, session) = service.sessions.lock().unwrap().begin_request(
            &service.data,
            &cookies,
            &csrf,
            service.secure,
            scope,
        )?;
        Ok::<_, ReadError>((reply, session, cookies, csrf))
    })
    .await?
    {
        Ok(access) => access,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let action = match selection.parse(&mut req).await {
        Ok(action) => action,
        Err(error) => return api_json(Err(error), accept),
    };
    let service = app.clone();
    let outcome = tokio::task::spawn_blocking(move || {
        let mut sessions = service.sessions.lock().unwrap();
        let (mut reply, session) = sessions.begin_request(&service.data, &cookies, &csrf, service.secure, scope)?;
        if initial != session {
            return Err(ReadError::Http(401, "会话已过期，请刷新页面。"));
        }
        if reply.status != 200 { return Ok(reply); }
        let owner = reply.owner.clone().ok_or(UNAVAILABLE)?;
        let live = sessions.formalization_live(&owner);
        let store = &service.conversations;
        let records = &store.records;
        let mut state = store.state.lock().unwrap();
        let (status, value) = match action {
            Action::List => (200, json!({"conversations":records.list(&owner)?})),
            Action::Read(id) => (200, json!({"conversation":records.read(&owner, &id, &live)?.0})),
            Action::Create(input) => (201, json!({"conversation":records.create(&owner, input.run_id.as_deref(), input.formalization_id.as_deref(), &live)?})),
            Action::Rename(id, input) => (200, json!({"conversation":records.rename(&owner, &id, &input.title, &live)?})),
            Action::Delete(id) => {
                records.raw(&owner, &id)?;
                let result = records.delete(&owner, &id);
                store.cancel(&mut state, &owner, Some(&id), false);
                result?;
                (200, json!({"deleted":true}))
            }
            Action::Stop(id) => {
                store.cancel(&mut state, &owner, Some(&id), true);
                let mut row = records.read(&owner, &id, &live)?.0;
                for message in messages_mut(&mut row) {
                    if message["kind"] == "text" && message["status"] == "pending" { interrupted(message, STOPPED); }
                }
                row["updatedAt"] = now().into();
                records.save(&owner, &row)?;
                (200, json!({"conversation":row}))
            }
            Action::Guidance(id) => {
                records.raw(&owner, &id)?;
                (409, json!({"error":"旧协作任务请使用对应的历史版本继续。新建多人研究使用 Codex 原生团队。","code":"math_legacy_collaboration_retired"}))
            }
            Action::Message(id, question) => {
                let (row, resources) = records.read(&owner, &id, &live)?;
                if question.replay(&row)? {
                    (202, json!({"conversation":row}))
                } else {
                    let providers = sessions.provider_choices(&service.data, &session, false)?;
                    let provider = credentials(providers, &resources, question.api_key.clone())?;
                    let (admitted, _) = sessions.begin_request(&service.data, &cookies, &csrf, service.secure, identity::RequestScope::CreateJob)?;
                    if admitted.status != 200 { return Ok(admitted); }
                    (202, json!({"conversation":store.start(&mut state, owner, row, question, provider, service.sessions.clone())?}))
                }
            }
        };
        reply.status = status;
        reply.body = value;
        Ok(reply)
    }).await?;
    match outcome {
        Ok(reply) => app.finish_reply(reply, accept).await,
        Err(error) => api_json(Err(error), accept),
    }
}
