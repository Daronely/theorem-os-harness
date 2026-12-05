//! Admission, diagnostics and scheduling for editor checks. The Docker helper owns each container.
use super::{
    App, ErrBox, ReadError, Resp, api_json, field, identity, read_json, research_configuration,
};
use hyper::{Request, body::Incoming};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};
use theoremos_lean::{configuration::canonical_json, declarations, header, image::hash};
use theoremos_library::author::{LibraryPack, validate_pack};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::{Semaphore, watch},
};

const BAD_INPUT: ReadError = ReadError::Http(400, "请检查证明环境与 Lean 源码。");
const CONCURRENCY: usize = 2;
const MAX_WAITING: usize = 6;
const MAX_DIAGNOSTICS: usize = 40;
const MAX_CACHE: usize = 200;
const MAX_CHECKS_PER_MINUTE: usize = 20;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    source: String,
    #[serde(default = "default_environment")]
    environment: String,
    check_scope: Option<String>,
    native_team: Option<bool>,
    research_selection: Option<Value>,
}

fn default_environment() -> String {
    "mathlib".into()
}

impl Input {
    fn parse(body: Value) -> Result<Self, ReadError> {
        if body
            .as_object()
            .is_some_and(|object| object.values().any(Value::is_null))
        {
            return Err(BAD_INPUT);
        }
        let input: Self = serde_json::from_value(body).map_err(|_| BAD_INPUT)?;
        if input.source.is_empty()
            || input.source.len() > 128 * 1024
            || !matches!(input.environment.as_str(), "standard" | "mathlib")
            || input.check_scope.as_deref().is_some_and(|scope| {
                !(1..=128).contains(&scope.len())
                    || !scope
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            })
            || input
                .research_selection
                .as_ref()
                .is_some_and(|selection| !selection.is_object())
        {
            return Err(BAD_INPUT);
        }
        Ok(input)
    }

    fn response(
        &self,
        status: &str,
        targets: usize,
        sorries: usize,
        diagnostics: Vec<Value>,
    ) -> Value {
        json!({"status":status,"environment":self.environment,"targets":targets,"sorries":sorries,"diagnostics":diagnostics})
    }
}

fn structure(source: &str) -> (usize, Vec<Value>) {
    let mut diagnostics = Vec::new();
    let mut add = |code, offset, name: Option<&str>| {
        if diagnostics.len() == MAX_DIAGNOSTICS {
            return;
        }
        let prefix = &source[..offset];
        let line = 1 + prefix.bytes().filter(|byte| *byte == b'\n').count();
        let column = prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count();
        let mut row = json!({"severity":"error","code":code,"line":line,"column":column});
        if let Some(name) = name {
            row["name"] = name.into();
        }
        diagnostics.push(row);
    };
    if let Some(offset) = source
        .bytes()
        .position(|b| matches!(b, 0..=8 | 11 | 12 | 14..=31 | 127))
    {
        add("lean_task_input_invalid", offset, None);
        return (0, diagnostics);
    }
    let headers = declarations::scan(source, declarations::Mode::Named);
    let names = declarations::qualified_names(source, &headers);
    let targets: HashSet<_> = headers
        .iter()
        .filter(|row| row.kind == "theorem")
        .map(|row| row.start)
        .collect();
    if let Some(row) = headers.get(2048) {
        add("lean_task_declarations_limit", row.start, None);
        return (targets.len(), diagnostics);
    }
    let mut seen = HashSet::new();
    let mut repeated = HashSet::new();
    let mut local_names = HashMap::<_, HashSet<_>>::new();
    let local_name = |index: usize| headers[index].name.rsplit('.').next().unwrap_or_default();
    for (index, (row, name)) in headers.iter().zip(&names).enumerate() {
        if !seen.insert(name) {
            add(
                "lean_task_declaration_names_ambiguous",
                row.start,
                Some(name),
            );
            repeated.insert(row.start);
        }
        local_names
            .entry(local_name(index))
            .or_default()
            .insert(name);
    }
    if targets.is_empty() {
        add("lean_task_targets_missing", 0, None);
    }
    let shared: HashSet<_> = headers
        .iter()
        .enumerate()
        .filter(|(i, row)| row.kind == "theorem" && local_names[local_name(*i)].len() > 1)
        .map(|(i, _)| local_name(i))
        .collect();
    for (index, (row, name)) in headers.iter().zip(&names).enumerate() {
        if shared.contains(local_name(index)) && !repeated.contains(&row.start) {
            add("lean_task_target_name_ambiguous", row.start, Some(name));
        }
    }
    static KEYWORD: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"theorem|lemma").unwrap());
    static NAME_CHAR: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[\p{L}\p{M}\p{N}_'.?!]$").unwrap());
    let name_char = |c: char| NAME_CHAR.is_match(c.encode_utf8(&mut [0; 4]));
    let masked = declarations::masked(source);
    for token in KEYWORD.find_iter(&masked) {
        if !masked[..token.start()]
            .chars()
            .next_back()
            .is_some_and(name_char)
            && !masked[token.end()..].chars().next().is_some_and(name_char)
            && !targets.contains(&token.start())
        {
            add("lean_task_declaration_invalid", token.start(), None);
        }
    }
    (targets.len(), diagnostics)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Output {
    pub output: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
}

pub(super) fn diagnostics(output: &str) -> (Vec<Value>, usize, usize) {
    let mut messages = Vec::new();
    let (mut sorries, mut errors) = (0, 0);
    let place = |value: &Value| {
        Some((
            value["line"]
                .as_u64()
                .filter(|n| (1..(1 << 53)).contains(n))?,
            value["column"].as_u64().filter(|n| *n < (1 << 53))?,
        ))
    };
    for line in output.lines() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let (Some(message), Some(severity @ ("error" | "warning")), Some((line, column))) = (
            row["data"].as_str(),
            row["severity"].as_str(),
            place(&row["pos"]),
        ) else {
            continue;
        };
        if row["isSilent"] == true {
            continue;
        }
        if severity == "warning"
            && (row["kind"] == "hasSorry"
                || matches!(
                    message,
                    "declaration uses \u{0060}sorry\u{0060}" | "declaration uses 'sorry'"
                ))
        {
            sorries += 1;
            continue;
        }
        if severity == "error" {
            errors += 1;
        }
        if messages.len() == MAX_DIAGNOSTICS {
            continue;
        }
        let mut units = 0;
        let end = message.char_indices().find_map(|(index, character)| {
            units += character.len_utf16();
            (units > 1500).then_some(index)
        });
        let message = end.map_or_else(|| message.to_owned(), |end| format!("{}…", &message[..end]));
        let mut packet = json!({"severity":severity,"line":line,"column":column,"message":message});
        if let Some((end_line, end_column)) = place(&row["endPos"]) {
            packet["endLine"] = end_line.into();
            packet["endColumn"] = end_column.into();
        }
        messages.push(((severity == "warning", line, column), packet));
    }
    messages.sort_by_key(|row| row.0);
    (
        messages.into_iter().map(|(_, row)| row).collect(),
        sorries,
        errors,
    )
}

fn result(input: &Input, targets: usize, output: Option<Output>) -> Value {
    let Some(output) = output else {
        return input.response("unavailable", targets, 0, vec![]);
    };
    let (messages, sorries, errors) = diagnostics(&output.output);
    let status = if output.timed_out {
        "timeout"
    } else if errors != 0 {
        "errors"
    } else if output.exit_code != Some(0) {
        "unavailable"
    } else if sorries != 0 {
        "ready"
    } else {
        "complete"
    };
    input.response(status, targets, sorries, messages)
}

pub(super) fn modules(pack: Value) -> Result<Value, &'static str> {
    let pack: LibraryPack = serde_json::from_value(pack).map_err(|_| "web_check_pack_invalid")?;
    validate_pack(&pack).map_err(|_| "web_check_pack_invalid")?;
    if pack.requires.is_some_and(|items| !items.is_empty()) {
        return Err("web_check_pack_requirements_unavailable");
    }
    let names: HashMap<_, _> = pack
        .modules
        .iter()
        .enumerate()
        .map(|(index, row)| (row.file.trim_end_matches(".lean").replace('/', "."), index))
        .collect();
    let imports = pack
        .modules
        .iter()
        .map(|row| {
            header::header(&row.source).map(|h| {
                h.imports
                    .into_iter()
                    .filter_map(|i| names.get(&i.name).copied())
                    .collect::<Vec<_>>()
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "web_check_pack_invalid")?;
    fn visit<'a>(
        node: usize,
        edges: &[Vec<usize>],
        state: &mut [u8],
        order: &mut Vec<usize>,
    ) -> Result<(), &'a str> {
        match state[node] {
            1 => return Err("web_check_dependency_cycle"),
            2 => return Ok(()),
            _ => {}
        }
        state[node] = 1;
        for &dependency in &edges[node] {
            visit(dependency, edges, state, order)?;
        }
        state[node] = 2;
        order.push(node);
        Ok(())
    }
    let mut state = vec![0; imports.len()];
    let mut order = Vec::new();
    for node in 0..imports.len() {
        visit(node, &imports, &mut state, &mut order)?;
    }
    Ok(json!(
        order
            .into_iter()
            .map(|i| {
                let row = &pack.modules[i];
                json!({"file":row.file,"source":row.source})
            })
            .collect::<Vec<_>>()
    ))
}

async fn worker(
    helper: &Path,
    image: &str,
    input: &Input,
    pack: Option<Value>,
    cancel: &mut watch::Receiver<bool>,
) -> Option<Output> {
    let with_files = pack.is_some();
    let payload = match pack {
        Some(ordered) => {
            json!({"source":input.source,"sourceFile":"Submission.lean","modules":ordered})
                .to_string()
        }
        None => input.source.clone(),
    };
    check_lean(
        helper,
        image,
        &input.environment,
        payload,
        with_files,
        cancel,
    )
    .await
}

pub(super) async fn check_lean(
    helper: &Path,
    image: &str,
    environment: &str,
    payload: String,
    with_files: bool,
    cancel: &mut watch::Receiver<bool>,
) -> Option<Output> {
    let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid").ok()?;
    let request = json!({"id":id.trim(),"image":image,"environment":environment,"withFiles":with_files,"payload":payload});
    let mut child = Command::new(helper)
        .arg("precheck")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?);
    let exchange = async {
        stdin
            .write_all(format!("{request}\n").as_bytes())
            .await
            .ok()?;
        let mut response = None;
        loop {
            let mut line = Vec::new();
            let bytes = (&mut lines)
                .take(8 * 1024 * 1024)
                .read_until(b'\n', &mut line)
                .await
                .ok()?;
            if bytes == 0 {
                return response;
            }
            if line.last() != Some(&b'\n') {
                return None;
            }
            let packet: Value = serde_json::from_slice(&line).ok()?;
            match packet["kind"].as_str() {
                Some("created") => stdin.write_all(b"start\n").await.ok()?,
                Some("value") => response = serde_json::from_value(packet["value"].clone()).ok(),
                Some("failure") => return None,
                _ => {}
            }
        }
    };
    let response = tokio::select! {
        biased;
        _ = cancel.changed() => {
            let _ = stdin.write_all(b"cancel\n").await;
            None
        }
        output = exchange => output,
    };
    drop(stdin);
    let mut discard = tokio::io::sink();
    let (_, status) = tokio::join!(tokio::io::copy(&mut lines, &mut discard), child.wait());
    status.ok().filter(|status| status.success())?;
    response
}

type Scope = (String, String);
#[derive(Default)]
struct State {
    next: u64,
    scopes: HashMap<Scope, (u64, watch::Sender<bool>)>,
    waiting: BTreeMap<u64, String>,
    recent: HashMap<String, Vec<Instant>>,
    cache: VecDeque<(String, Value)>,
}

pub(super) struct Queue {
    helper: PathBuf,
    image: String,
    slots: Arc<Semaphore>,
    state: Mutex<State>,
}

struct Ticket {
    queue: Arc<Queue>,
    scope: Scope,
    id: u64,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        let mut state = self.queue.state.lock().unwrap();
        state.waiting.remove(&self.id);
        if state
            .scopes
            .get(&self.scope)
            .is_some_and(|(id, _)| *id == self.id)
        {
            state.scopes.remove(&self.scope);
        }
    }
}

struct Cancel(watch::Sender<bool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

impl Queue {
    pub(super) fn new(helper: PathBuf, image: String) -> Arc<Self> {
        Arc::new(Self {
            helper,
            image,
            slots: Arc::new(Semaphore::new(CONCURRENCY)),
            state: Mutex::default(),
        })
    }

    pub(super) fn counts(&self) -> Value {
        let state = self.state.lock().unwrap();
        let mut result = json!({"running":CONCURRENCY-self.slots.available_permits(),"queued":state.waiting.len()});
        if let Some((_, at)) = state.waiting.first_key_value() {
            result["oldestQueuedAt"] = at.as_str().into();
        }
        result
    }

    async fn check(
        self: &Arc<Self>,
        owner: String,
        input: Input,
        pack: Option<Value>,
    ) -> Result<Value, ReadError> {
        let scope = (
            owner.clone(),
            input.check_scope.clone().unwrap_or_else(|| "legacy".into()),
        );
        let (targets, structural) = structure(&input.source);
        let key = hash(format!(
            "{}\0{}\0{}",
            input.environment,
            input.source,
            pack.as_ref().map(canonical_json).unwrap_or_default()
        ));
        let (send, mut cancel) = watch::channel(false);
        let (ticket, permit) = {
            let mut state = self.state.lock().unwrap();
            if let Some((_, previous)) = state.scopes.get(&scope) {
                previous.send_replace(true);
            }
            if !structural.is_empty() {
                return Ok(input.response("invalid", targets, 0, structural));
            }
            if let Some(index) = state
                .cache
                .iter()
                .position(|(candidate, _)| candidate == &key)
            {
                let row = state.cache.remove(index).unwrap();
                let mut result = row.1.clone();
                state.cache.push_back(row);
                result["cached"] = true.into();
                return Ok(result);
            }
            let now = Instant::now();
            state.recent.retain(|_, times| {
                times.retain(|time| now.duration_since(*time) < Duration::from_secs(60));
                !times.is_empty()
            });
            let recent = state.recent.entry(owner).or_default();
            if recent.len() == MAX_CHECKS_PER_MINUTE {
                return Ok(input.response("busy", targets, 0, vec![]));
            }
            recent.push(now);
            let permit = self.slots.clone().try_acquire_owned().ok();
            if permit.is_none() && state.waiting.len() == MAX_WAITING {
                return Ok(input.response("busy", targets, 0, vec![]));
            }
            let id = state.next;
            state.next += 1;
            if permit.is_none() {
                state.waiting.insert(
                    id,
                    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                );
            }
            state.scopes.insert(scope.clone(), (id, send.clone()));
            (
                Ticket {
                    queue: self.clone(),
                    scope,
                    id,
                },
                permit,
            )
        };
        let queue = self.clone();
        let _cancel_on_disconnect = Cancel(send);
        tokio::spawn(async move {
            let _ticket = ticket;
            let _permit = match permit {
                Some(permit) => permit,
                None => {
                    let permit = tokio::select! {
                        biased;
                        _ = cancel.changed() => return Ok(None),
                        permit = queue.slots.clone().acquire_owned() => permit.map_err(|_| ReadError::Http(503, "当前服务不提供提交前检查。"))?,
                    };
                    queue.state.lock().unwrap().waiting.remove(&_ticket.id);
                    permit
                }
            };
            let output = if *cancel.borrow() { None } else { worker(&queue.helper, &queue.image, &input, pack, &mut cancel).await };
            if *cancel.borrow() {
                return Ok(None);
            }
            let result = result(&input, targets, output);
            if matches!(result["status"].as_str(), Some("errors" | "ready" | "complete")) {
                let mut state = queue.state.lock().unwrap();
                state.cache.retain(|(other, _)| other != &key);
                state.cache.push_back((key, result.clone()));
                if state.cache.len() > MAX_CACHE {
                    state.cache.pop_front();
                }
            }
            Ok::<_, ReadError>(Some(result))
        }).await.map_err(|_| ReadError::Http(503, "当前服务不提供提交前检查。"))??
            .ok_or(ReadError::Http(409, "检查已被更新的版本取代。"))
    }
}

async fn gate(
    app: &Arc<App>,
    cookies: &str,
    csrf: &str,
) -> Result<(identity::Reply, String), ReadError> {
    let (app, cookies, csrf) = (app.clone(), cookies.to_owned(), csrf.to_owned());
    tokio::task::spawn_blocking(move || {
        let mut sessions = app.sessions.lock().unwrap();
        let result = sessions.begin_request(
            &app.data,
            &cookies,
            &csrf,
            app.secure,
            identity::RequestScope::CreateJob,
        )?;
        if result.0.status == 200 && !sessions.has_checker() {
            return Err(ReadError::Http(503, "当前服务不提供提交前检查。"));
        }
        Ok(result)
    })
    .await
    .map_err(|_| ReadError::Http(503, "服务暂时不可用。"))?
}

pub(super) async fn handle(
    app: &Arc<App>,
    mut req: Request<Incoming>,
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
    match gate(app, &cookies, &csrf).await {
        Ok((reply, _)) if reply.status != 200 => return app.finish_reply(reply, accept).await,
        Err(error) => return api_json(Err(error), accept),
        _ => {}
    }
    let input = match read_json(&mut req).await.and_then(Input::parse) {
        Ok(value) => value,
        Err(error) => return api_json(Err(error), accept),
    };
    let (mut reply, session) = match gate(app, &cookies, &csrf).await {
        Ok(gate) => gate,
        Err(error) => return api_json(Err(error), accept),
    };
    if reply.status != 200 {
        return app.finish_reply(reply, accept).await;
    }
    let pack = if let Some(selection) = input.research_selection.clone() {
        let service = app.clone();
        let source = input.source.clone();
        let environment = input.environment.clone();
        let native_team = input.native_team.unwrap_or(false);
        let configuration = tokio::task::spawn_blocking(move || {
            let owner = service
                .sessions
                .lock()
                .unwrap()
                .proof_owner(&session)
                .ok_or(ReadError::Http(401, "会话已过期，请刷新页面。"))?;
            research_configuration::for_source(
                &service.data,
                &owner,
                &selection,
                &environment,
                native_team,
                &source,
                "",
            )
        })
        .await?;
        let mut configuration = match configuration {
            Ok(configuration) => configuration,
            Err(error) => return api_json(Err(error), accept),
        };
        let Ok(pack) = configuration
            .as_object_mut()
            .unwrap()
            .shift_remove("libraryPack")
            .map(modules)
            .transpose()
        else {
            reply.body = json!({"precheck":result(&input, structure(&input.source).0, None)});
            return app.finish_reply(reply, accept).await;
        };
        let (current, _) = match gate(app, &cookies, &csrf).await {
            Ok(gate) => gate,
            Err(error) => return api_json(Err(error), accept),
        };
        if current.status != 200 {
            return app.finish_reply(current, accept).await;
        }
        pack
    } else {
        None
    };
    let owner = reply.owner.clone().ok_or("missing precheck owner")?;
    match app.prechecks.check(owner, input, pack).await {
        Ok(value) => reply.body = json!({"precheck":value}),
        Err(error) => return api_json(Err(error), accept),
    }
    app.finish_reply(reply, accept).await
}
