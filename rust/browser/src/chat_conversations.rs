use js_sys::{
    Array, Error, Function, JSON, JsString, Object, Promise, Reflect, encode_uri_component,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::AbortSignal;

const RECENT: usize = 8;
const RESPONSE_TIMEOUT: u32 = 6000;

fn field(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn put(object: &Object, key: &str, value: &JsValue) -> Result<(), JsValue> {
    Reflect::set(object.as_ref(), &key.into(), value).map(|_| ())
}

fn snapshot(conversation: &JsValue, etag: &JsValue) -> Result<Object, JsValue> {
    let snapshot = Object::new();
    put(&snapshot, "conversation", conversation)?;
    put(&snapshot, "etag", etag)?;
    Ok(snapshot)
}

#[wasm_bindgen]
pub struct ChatConversations {
    request: Function,
    missing_response: String,
    recent: RefCell<VecDeque<(String, Object)>>,
}

#[wasm_bindgen]
impl ChatConversations {
    #[wasm_bindgen(constructor)]
    pub fn new(request: Function, missing_response: String) -> Self {
        Self {
            request,
            missing_response,
            recent: RefCell::new(VecDeque::new()),
        }
    }

    pub fn get(&self, id: &str) -> Option<Object> {
        self.recent
            .borrow()
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, snapshot)| snapshot.clone())
    }

    pub fn remember(&self, conversation: &Object, etag: Option<String>) -> Result<(), JsValue> {
        let id = field(conversation.as_ref(), "id")
            .as_string()
            .ok_or_else(|| self.missing_response())?;
        let etag = etag.map(JsValue::from).unwrap_or(JsValue::NULL);
        let value = snapshot(conversation.as_ref(), &etag)?;
        let mut recent = self.recent.borrow_mut();
        recent.retain(|(key, _)| *key != id);
        recent.push_back((id, value));
        if recent.len() > RECENT {
            recent.pop_front();
        }
        Ok(())
    }

    pub fn forget(&self, id: &str) {
        self.recent.borrow_mut().retain(|(key, _)| key != id);
    }

    pub fn clear(&self) {
        self.recent.borrow_mut().clear();
    }

    pub async fn read(&self, id: String, signal: AbortSignal) -> Result<Object, JsValue> {
        let previous = self.get(&id);
        let etag = previous
            .as_ref()
            .map(|value| field(value.as_ref(), "etag"))
            .unwrap_or(JsValue::NULL);
        let options = Object::new();
        put(&options, "signal", signal.as_ref())?;
        put(&options, "firstResponseTimeoutMs", &RESPONSE_TIMEOUT.into())?;
        if etag.is_truthy() {
            let headers = Object::new();
            put(&headers, "If-None-Match", &etag)?;
            put(&options, "headers", headers.as_ref())?;
        }
        let received_tag = Rc::new(Cell::new(JsValue::NULL));
        let reply_tag = received_tag.clone();
        let on_tag = Closure::<dyn Fn(JsValue)>::new(move |value| reply_tag.set(value));
        let url = format!(
            "/api/conversations/{}",
            String::from(encode_uri_component(&id))
        );
        let promise = self.request.call3(
            &JsValue::UNDEFINED,
            &url.into(),
            options.as_ref(),
            on_tag.as_ref(),
        )?;
        let reply = JsFuture::from(Promise::resolve(&promise)).await?;
        let conversation = field(&reply, "conversation");
        if conversation.is_truthy() {
            return snapshot(&conversation, &received_tag.take());
        }
        // A conditional reply can reuse only the same snapshot used to start the request.
        if reply.is_undefined()
            && etag.is_truthy()
            && let Some(previous) = previous
            && self.get(&id).as_ref() == Some(&previous)
        {
            return Ok(previous);
        }
        Err(self.missing_response())
    }

    pub async fn send(
        &self,
        id: String,
        message: Object,
        key: JsString,
    ) -> Result<JsValue, JsValue> {
        let body = Object::new();
        put(&body, "text", &field(message.as_ref(), "text"))?;
        put(&body, "apiKey", key.as_ref())?;
        put(&body, "requestId", &field(message.as_ref(), "requestId"))?;
        let options = Object::new();
        put(&options, "method", &"POST".into())?;
        put(&options, "body", JSON::stringify(body.as_ref())?.as_ref())?;
        let url = format!(
            "/api/conversations/{}/messages",
            String::from(encode_uri_component(&id))
        );
        let promise = self
            .request
            .call2(&JsValue::UNDEFINED, &url.into(), options.as_ref())?;
        let reply = JsFuture::from(Promise::resolve(&promise)).await?;
        let conversation = field(&reply, "conversation");
        if conversation.is_truthy() {
            Ok(conversation)
        } else {
            Err(self.missing_response())
        }
    }

    pub async fn read_task(
        &self,
        links: Object,
        signal: AbortSignal,
        synchronized_runs: Function,
        current: Function,
    ) -> Result<Option<Object>, JsValue> {
        let options = Object::new();
        put(&options, "signal", signal.as_ref())?;
        let run_id = field(links.as_ref(), "runId").as_string();
        let formalization_id = field(links.as_ref(), "formalizationId").as_string();
        let formalization = match formalization_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => self.task_request("formalizations", id, &options),
            None => Promise::resolve(&JsValue::UNDEFINED),
        };
        let run = match run_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => self.task_run(id, &options, &synchronized_runs),
            None => Promise::resolve(&JsValue::UNDEFINED),
        };
        let (formalization, run) = Promise::all_settled_tuple((formalization, run))
            .await?
            .into_tuple();
        let current = || -> Result<bool, JsValue> {
            Ok(!signal.aborted() && current.call0(&JsValue::UNDEFINED)?.is_truthy())
        };
        if !current()? {
            return Ok(None);
        }
        for settled in [&formalization, &run] {
            if settled.is_rejected() {
                let error = settled.get_reason().unwrap_or(JsValue::UNDEFINED);
                if field(&error, "status").as_f64() != Some(404.0) {
                    return Err(error);
                }
            }
        }

        let mut formalization = formalization
            .get_value()
            .map(|reply| field(&reply, "formalization"))
            .unwrap_or(JsValue::UNDEFINED);
        let mut candidate = field(&formalization, "runId").as_string();
        if !field(links.as_ref(), "followFormalization").is_truthy()
            && run_id.as_deref().is_some_and(|id| !id.is_empty())
            && candidate != run_id
        {
            formalization = JsValue::UNDEFINED;
            candidate = None;
        }
        // The compiled revision can move the task before the conversation sees the new candidate.
        let run = match candidate.as_deref().or(run_id.as_deref()) {
            Some(id) if !id.is_empty() && Some(id) != run_id.as_deref() => {
                let reply = self.task_run(id, &options, &synchronized_runs).await?;
                if !current()? {
                    return Ok(None);
                }
                field(&reply, "run")
            }
            Some(id) if !id.is_empty() && run.is_rejected() => {
                return Err(run.get_reason().unwrap_or(JsValue::UNDEFINED));
            }
            _ => run
                .get_value()
                .map(|reply| field(&reply, "run"))
                .unwrap_or(JsValue::UNDEFINED),
        };
        let task = Object::new();
        put(&task, "formalization", &formalization)?;
        put(&task, "run", &run)?;
        Ok(Some(task))
    }
}

impl ChatConversations {
    fn task_request(&self, collection: &str, id: &str, options: &Object) -> Promise {
        let url = format!(
            "/api/{collection}/{}",
            String::from(encode_uri_component(id))
        );
        match self
            .request
            .call2(&JsValue::UNDEFINED, &url.into(), options.as_ref())
        {
            Ok(reply) => Promise::resolve(&reply),
            Err(error) => Promise::reject(&error),
        }
    }

    fn task_run(&self, id: &str, options: &Object, synchronized_runs: &Function) -> Promise {
        // The workbench's live connection already keeps this list current.
        let runs = match synchronized_runs.call0(&JsValue::UNDEFINED) {
            Ok(runs) => runs.dyn_into::<Array>().ok(),
            Err(error) => return Promise::reject(&error),
        };
        if let Some(run) = runs.and_then(|runs| runs.iter().find(|run| field(run, "id") == id)) {
            let reply = Object::new();
            return match put(&reply, "run", &run) {
                Ok(()) => Promise::resolve::<JsValue>(reply.as_ref()),
                Err(error) => Promise::reject(&error),
            };
        }
        self.task_request("runs", id, options)
    }

    fn missing_response(&self) -> JsValue {
        let error: Object = Error::new(&self.missing_response).into();
        let _ = put(&error, "status", &0.into());
        error.into()
    }
}

#[wasm_bindgen]
pub fn same_chat_task_links(left: &JsValue, right: &JsValue) -> bool {
    ["runId", "formalizationId", "followFormalization"]
        .iter()
        .all(|key| field(left, key) == field(right, key))
}

#[wasm_bindgen]
pub fn prepare_chat_message(text: JsString) -> Result<JsValue, JsValue> {
    let crypto = web_sys::window()
        .ok_or("Missing browser window")?
        .crypto()?;
    let message = Object::new();
    put(&message, "requestId", &crypto.random_uuid().into())?;
    put(&message, "text", text.as_ref())?;
    Ok(message.into())
}

#[wasm_bindgen]
pub fn chat_message_received(conversation: &JsValue, attempt: &JsValue) -> bool {
    let request_id = field(attempt, "requestId");
    !request_id.is_undefined()
        && field(conversation, "messages")
            .dyn_into::<Array>()
            .ok()
            .is_some_and(|messages| {
                messages.iter().any(|message| {
                    field(&message, "role") == "user"
                        && field(&message, "kind") == "text"
                        && field(&message, "requestId") == request_id
                })
            })
}

#[wasm_bindgen]
pub fn chat_send_refused(error: &JsValue, pending: &JsValue, attempt: &JsValue) -> bool {
    let request_id = field(attempt, "requestId");
    !request_id.is_undefined()
        && field(pending, "requestId") == request_id
        && field(error, "status")
            .as_f64()
            .is_some_and(|status| (400.0..500.0).contains(&status))
}

#[wasm_bindgen]
pub fn chat_read_retry_at(error: &JsValue, now: f64, previous: f64) -> f64 {
    let retry_at = field(error, "retryAt").as_f64().unwrap_or_default();
    if retry_at > now {
        return retry_at;
    }
    let transient = field(error, "status")
        .as_f64()
        .is_some_and(|status| status == 0.0 || (500.0..600.0).contains(&status));
    if transient && previous == 0.0 {
        now + 1200.0
    } else {
        0.0
    }
}
