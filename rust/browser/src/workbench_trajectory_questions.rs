use crate::{
    rich_prose::whitespace, workbench_trajectory_page::field,
    workbench_trajectory_poll::workbench_trajectory_version_key,
};
use js_sys::{Array, Function, JSON, Promise};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::AbortController;

const THREAD_LIMIT: usize = 20;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    input_tokens: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_tokens: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    total_tokens: Option<f64>,
}

#[derive(Deserialize, Serialize)]
struct Answer {
    answer: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<Usage>,
}

#[derive(Serialize)]
struct Turn {
    question: String,
    #[serde(flatten)]
    answer: Answer,
}

#[derive(Serialize)]
struct Exchange<'a> {
    question: &'a str,
    answer: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    task_id: String,
    commit: String,
    receipt_id: String,
    check_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    question: &'a str,
    turns: Vec<Exchange<'a>>,
}

struct Pending {
    question: String,
    controller: AbortController,
}

struct Thread {
    draft: String,
    turns: Vec<Turn>,
    pending: Option<Pending>,
    error: Option<String>,
}

#[derive(Serialize)]
struct View<'a> {
    draft: &'a str,
    turns: &'a [Turn],
    pending: Option<&'a str>,
    error: Option<&'a str>,
}

type ThreadRef = Rc<RefCell<Thread>>;
type RunThreads = VecDeque<(String, ThreadRef)>;

/// Explanation drafts and credentials are scoped to this workbench tab.
#[wasm_bindgen]
pub struct TrajectoryQuestions {
    runs: RefCell<HashMap<String, RunThreads>>,
    provider_keys: RefCell<HashMap<String, String>>,
    initial_question: String,
    missing_key: String,
    format_error: Function,
    follow_up_turns: usize,
}

#[wasm_bindgen]
impl TrajectoryQuestions {
    #[wasm_bindgen(constructor)]
    pub fn new(
        initial_question: String,
        missing_key: String,
        format_error: Function,
        follow_up_turns: usize,
    ) -> Self {
        Self {
            runs: RefCell::new(HashMap::new()),
            provider_keys: RefCell::new(HashMap::new()),
            initial_question,
            missing_key,
            format_error,
            follow_up_turns,
        }
    }

    pub fn forget_run(&self, run: &str) {
        self.runs.borrow_mut().remove(run);
    }

    pub fn snapshot(&self, run: &str, reference: &JsValue) -> Result<String, JsValue> {
        let thread = self.thread(run, reference)?;
        let thread = thread.borrow();
        serde_json::to_string(&View {
            draft: &thread.draft,
            turns: &thread.turns,
            pending: thread.pending.as_ref().map(|value| value.question.as_str()),
            error: thread.error.as_deref(),
        })
        .map_err(json_error)
    }

    pub fn set_draft(&self, run: &str, reference: &JsValue, draft: String) -> Result<(), JsValue> {
        let thread = self.thread(run, reference)?;
        let mut thread = thread.borrow_mut();
        if thread.pending.is_none() {
            thread.draft = draft;
        }
        Ok(())
    }

    pub fn provider_key(&self, provider: &str) -> Option<String> {
        self.provider_keys.borrow().get(provider).cloned()
    }

    pub fn set_provider_key(&self, provider: String, key: &str) {
        self.provider_keys
            .borrow_mut()
            .insert(provider, key.trim_matches(whitespace).to_owned());
    }

    /// Starts a question or cancels the one in flight. Returns true when the key input needs focus.
    pub fn submit(
        &self,
        run: &JsValue,
        reference: &JsValue,
        needs_key: bool,
        ask: &Function,
        changed: &Function,
    ) -> Result<bool, JsValue> {
        let run_id = string(run, "id")?;
        let thread_data = self.thread(&run_id, reference)?;
        let mut thread = thread_data.borrow_mut();
        if let Some(pending) = &thread.pending {
            let controller = pending.controller.clone();
            drop(thread);
            controller.abort();
            return Ok(false);
        }
        let question = thread.draft.trim_matches(whitespace).to_owned();
        let check = field(reference, "check")?;
        if question.is_empty() || check.is_undefined() || check.is_null() {
            return Ok(false);
        }
        let receipt_ids: Array = field(&check, "receiptIds")?.unchecked_into();
        let Some(receipt_id) = receipt_ids
            .get(0)
            .as_string()
            .filter(|value| !value.is_empty())
        else {
            return Ok(false);
        };
        let version = field(reference, "version")?;
        let api_key = if needs_key {
            let provider = string(run, "providerId")?;
            let key = self.provider_key(&provider).unwrap_or_default();
            if !(8..=4096).contains(&key.len())
                || !key.bytes().all(|byte| (b'!'..=b'~').contains(&byte))
            {
                thread.error = Some(self.missing_key.clone());
                drop(thread);
                notify(changed);
                return Ok(true);
            }
            Some(key)
        } else {
            None
        };
        let controller = AbortController::new()?;
        let signal = controller.signal();
        let request = Request {
            task_id: string(&version, "taskId")?,
            commit: string(&version, "commit")?,
            receipt_id,
            check_at: field(&check, "at")?.as_f64().unwrap_or_default(),
            task_version: field(&check, "taskVersion")?
                .as_string()
                .filter(|value| !value.is_empty()),
            api_key,
            question: &question,
            turns: thread.turns[thread.turns.len().saturating_sub(self.follow_up_turns)..]
                .iter()
                .map(|turn| Exchange {
                    question: &turn.question,
                    answer: &turn.answer.answer,
                })
                .collect(),
        };
        let body = JSON::parse(&serde_json::to_string(&request).map_err(json_error)?)?;
        thread.pending = Some(Pending {
            question: question.clone(),
            controller,
        });
        thread.error = None;
        thread.draft.clear();
        drop(thread);
        notify(changed);

        let response = ask.call3(&JsValue::UNDEFINED, run, &body, &signal);
        let changed = changed.clone();
        let format_error = self.format_error.clone();
        spawn_local(async move {
            let result = async {
                let value = Promise::resolve(&response?).await?;
                let encoded = JSON::stringify(&value)?;
                serde_json::from_str::<Answer>(&String::from(encoded)).map_err(json_error)
            }
            .await;
            let aborted = signal.aborted();
            let error = if !aborted {
                result.as_ref().err().and_then(|error| {
                    format_error
                        .call1(&JsValue::UNDEFINED, error)
                        .ok()
                        .and_then(|text| text.as_string())
                })
            } else {
                None
            };
            let mut thread = thread_data.borrow_mut();
            match result {
                Ok(answer) if !aborted => thread.turns.push(Turn { question, answer }),
                _ => {
                    thread.draft = question;
                    thread.error = error;
                }
            }
            thread.pending = None;
            drop(thread);
            notify(&changed);
        });
        Ok(false)
    }
}

impl TrajectoryQuestions {
    fn thread(&self, run: &str, reference: &JsValue) -> Result<ThreadRef, JsValue> {
        let key = workbench_trajectory_version_key(reference)?;
        let mut runs = self.runs.borrow_mut();
        let threads = runs.entry(run.to_owned()).or_default();
        if let Some((_, thread)) = threads.iter().find(|(id, _)| id == &key) {
            return Ok(thread.clone());
        }
        let thread = Rc::new(RefCell::new(Thread {
            draft: self.initial_question.clone(),
            turns: Vec::new(),
            pending: None,
            error: None,
        }));
        if threads.len() >= THREAD_LIMIT
            && let Some(index) = threads
                .iter()
                .position(|(_, item)| item.borrow().pending.is_none())
        {
            threads.remove(index);
        }
        threads.push_back((key, thread.clone()));
        Ok(thread)
    }
}

fn notify(callback: &Function) {
    let _ = callback.call0(&JsValue::UNDEFINED);
}

fn string(object: &JsValue, key: &str) -> Result<String, JsValue> {
    Ok(field(object, key)?.as_string().unwrap_or_default())
}

fn json_error(error: serde_json::Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}
