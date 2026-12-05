use crate::browser::Listener;
use js_sys::{Function, JSON, Reflect};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc};
use wasm_bindgen::prelude::*;
use web_sys::{Url, UrlSearchParams, Window};

const ACCOUNT_DRAFT: [&str; 2] = ["accountDraft", "draftVersion"];
const PROBLEM_ORIGIN: [&str; 7] = [
    "archiveProblem",
    "archiveSource",
    "archiveReading",
    "archiveFocus",
    "researchProject",
    "statementVersion",
    "statementSource",
];
const LIBRARY_REFERENCE: [(&str, &str); 3] = [
    ("libraryModule", "file"),
    ("libraryCatalog", "catalogDigest"),
    ("libraryDeclaration", "declaration"),
];

fn identifier(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn draft_id(id: &str) -> bool {
    identifier(id) && id.as_bytes()[0].is_ascii_alphanumeric()
}

fn run_id(id: &str) -> bool {
    (1..=36).contains(&id.len())
        && id
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
}

fn sample(query: &UrlSearchParams) -> bool {
    query.to_string() == "sample="
}

fn js(value: impl Serialize) -> Result<JsValue, JsValue> {
    JSON::parse(&serde_json::to_string(&value).map_err(|error| error.to_string())?)
}

fn read<T: for<'de> Deserialize<'de>>(value: &JsValue) -> Result<T, JsValue> {
    serde_json::from_str(&String::from(JSON::stringify(value)?))
        .map_err(|error| error.to_string().into())
}

#[derive(Serialize)]
struct DraftTarget {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitialTarget {
    run: Option<String>,
    remember_run: bool,
    sample: bool,
    formalization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_draft: Option<DraftTarget>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryState {
    composing: bool,
    selected_id: String,
    runs: Vec<String>,
    sample_available: bool,
    sample_selected: bool,
}

#[derive(Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "camelCase")]
enum HistoryTarget {
    Chat(String),
    EditProblem(String),
    Run(String),
    Sample,
    Home,
    RefreshDetail,
}

fn history_target(query: &UrlSearchParams, state: &HistoryState) -> Option<HistoryTarget> {
    query.delete("lang");
    if let Some(chat) = query.get("chat").filter(|id| !id.is_empty()) {
        return Some(HistoryTarget::Chat(chat));
    }
    if let Some(edit) = query.get("editProblem").filter(|id| identifier(id)) {
        return Some(HistoryTarget::EditProblem(edit));
    }
    if let Some(run) = query
        .get("run")
        .filter(|id| run_id(id) && state.runs.contains(id))
    {
        return (state.composing || state.selected_id != run).then_some(HistoryTarget::Run(run));
    }
    if sample(query) && state.sample_available {
        return (!state.sample_selected).then_some(HistoryTarget::Sample);
    }
    if query.to_string().length() == 0 {
        Some(HistoryTarget::Home)
    } else {
        Some(HistoryTarget::RefreshDetail)
    }
}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum ArtifactTarget {
    Message {
        id: String,
    },
    FrozenTask {
        run: String,
        task_id: String,
        version: String,
        commit: String,
    },
    Task {
        task_id: String,
    },
    OutdatedTask,
    Source,
    Roadmap,
}

struct Address {
    window: Window,
    initial: UrlSearchParams,
    has_account_draft: Cell<bool>,
    push_next: Cell<bool>,
}

impl Address {
    fn query(&self) -> Result<UrlSearchParams, JsValue> {
        UrlSearchParams::new_with_str(&self.window.location().search()?)
    }

    fn account_draft(&self) -> Option<DraftTarget> {
        self.has_account_draft.get().then(|| DraftTarget {
            id: self.initial.get(ACCOUNT_DRAFT[0]).unwrap_or_default(),
            version: self.initial.get(ACCOUNT_DRAFT[1]).filter(|id| draft_id(id)),
        })
    }

    fn update(
        &self,
        query: UrlSearchParams,
        push: bool,
        keep_hash: bool,
        classic_origin: Option<String>,
    ) -> Result<(), JsValue> {
        let existing = self.query()?;
        let empty = query.to_string().length() == 0;
        if let Some(language) = existing
            .get("lang")
            .filter(|lang| matches!(lang.as_str(), "zh" | "en"))
        {
            query.set("lang", &language);
        }
        if empty && let Some(draft) = self.account_draft() {
            query.set(ACCOUNT_DRAFT[0], &draft.id);
            if let Some(version) = draft.version {
                query.set(ACCOUNT_DRAFT[1], &version);
            }
        }
        let classic = existing
            .get("fromClassic")
            .filter(|id| draft_id(id))
            .or(classic_origin);
        if let Some(classic) = classic
            && !["run", "chat", "editProblem"]
                .iter()
                .any(|key| query.has(key))
        {
            query.set("fromClassic", &classic);
        }
        let encoded = String::from(query.to_string());
        let query = if encoded.is_empty() {
            String::new()
        } else {
            format!("?{encoded}")
        };
        let location = self.window.location();
        if location.search()? == query {
            return Ok(());
        }
        let hash = if keep_hash {
            location.hash()?
        } else {
            String::new()
        };
        let target = format!("{}{query}{hash}", location.pathname()?);
        let history = self.window.history()?;
        if push {
            history.push_state_with_url(&JsValue::NULL, "", Some(&target))
        } else {
            history.replace_state_with_url(&JsValue::NULL, "", Some(&target))
        }
    }

    fn clear(&self, keys: &[&str]) -> Result<(), JsValue> {
        let address = Url::new(&self.window.location().href()?)?;
        let parameters = address.search_params();
        if keys.iter().any(|key| parameters.has(key)) {
            for key in keys {
                parameters.delete(key);
            }
            self.window.history()?.replace_state_with_url(
                &JsValue::NULL,
                "",
                Some(&address.href()),
            )?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct WorkbenchNavigation {
    address: Rc<Address>,
    _history: Listener,
}

#[wasm_bindgen]
impl WorkbenchNavigation {
    #[wasm_bindgen(constructor)]
    pub fn new(search: &str, history_state: Function, apply: Function) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Window unavailable")?;
        let initial = UrlSearchParams::new_with_str(search)?;
        let address = Rc::new(Address {
            window: window.clone(),
            has_account_draft: Cell::new(
                initial
                    .get(ACCOUNT_DRAFT[0])
                    .is_some_and(|id| draft_id(&id)),
            ),
            initial,
            push_next: Cell::new(false),
        });
        let current = Rc::clone(&address);
        let history = Listener::new(window.into(), "popstate", move |_| {
            let result = (|| -> Result<(), JsValue> {
                let state = history_state.call0(&JsValue::UNDEFINED)?;
                if !state.is_null()
                    && !state.is_undefined()
                    && let Some(target) = history_target(&current.query()?, &read(&state)?)
                {
                    apply.call1(&JsValue::UNDEFINED, &js(target)?)?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                wasm_bindgen::throw_val(error);
            }
        })?;
        Ok(Self {
            address,
            _history: history,
        })
    }

    pub fn initial_target(&self) -> Result<JsValue, JsValue> {
        let query = UrlSearchParams::new_with_str(&String::from(self.address.initial.to_string()))?;
        query.delete("lang");
        let run = query.get("run");
        js(InitialTarget {
            remember_run: run.as_deref().is_some_and(run_id),
            run,
            sample: sample(&query),
            formalization: query.get("formalization"),
            account_draft: self.address.account_draft(),
        })
    }

    pub fn at_home(&self) -> Result<bool, JsValue> {
        let query = self.address.query()?;
        query.delete("lang");
        Ok(query.to_string().length() == 0)
    }

    pub fn set_next_push(&self, push: bool) {
        self.address.push_next.set(push);
    }

    pub fn clear_problem_draft(&self, replace: bool) -> Result<(), JsValue> {
        self.address.has_account_draft.set(false);
        if replace {
            self.address.clear(&ACCOUNT_DRAFT)?;
        }
        Ok(())
    }

    pub fn clear_problem_origin(&self) -> Result<(), JsValue> {
        self.address.clear(&PROBLEM_ORIGIN)
    }

    pub fn sync_run(
        &self,
        run: Option<String>,
        sample: bool,
        retain: bool,
        chat_ready: bool,
        classic_origin: Option<String>,
    ) -> Result<(), JsValue> {
        let push = self.address.push_next.replace(false);
        if retain {
            return Ok(());
        }
        let existing = self.address.query()?;
        if !chat_ready
            && (existing.has("chat")
                || existing
                    .get("editProblem")
                    .is_some_and(|id| identifier(&id)))
        {
            return Ok(());
        }
        let query = UrlSearchParams::new()?;
        if sample {
            query.set("sample", "");
        } else if let Some(run) = run {
            query.set("run", &run);
        }
        self.address.update(query, push, true, classic_origin)
    }

    pub fn navigate_chat(
        &self,
        chat: &str,
        edited_problem: Option<String>,
        reference: JsValue,
        retain_problem_origin: bool,
        push: bool,
        classic_origin: Option<String>,
    ) -> Result<(), JsValue> {
        let query = UrlSearchParams::new()?;
        if !chat.is_empty() {
            query.set("chat", chat);
        }
        if let Some(edit) = edited_problem.filter(|id| !id.is_empty()) {
            query.set("editProblem", &edit);
        }
        if !reference.is_null()
            && !reference.is_undefined()
            && Reflect::get(&reference, &"chat".into())? == chat
        {
            for (key, field) in LIBRARY_REFERENCE {
                if let Some(value) = Reflect::get(&reference, &field.into())?.as_string() {
                    query.set(key, &value);
                }
            }
            if let Some(edit) = Reflect::get(&reference, &"editedProblem".into())?
                .as_string()
                .filter(|id| !id.is_empty())
            {
                query.set("editProblem", &edit);
            }
        }
        if retain_problem_origin {
            let existing = self.address.query()?;
            for key in PROBLEM_ORIGIN {
                if let Some(value) = existing.get(key) {
                    query.set(key, &value);
                }
            }
        }
        self.address.update(query, push, false, classic_origin)
    }

    pub fn initial_artifacts(
        &self,
        chat: Option<String>,
        run: JsValue,
    ) -> Result<JsValue, JsValue> {
        let query = &self.address.initial;
        let mut actions = Vec::new();
        if ["message", "view", "task"].iter().any(|key| query.has(key)) {
            if let Some(chat) = chat.filter(|chat| !chat.is_empty())
                && query.get("chat").as_deref() == Some(&chat)
                && let Some(id) = query.get("message").filter(|id| !id.is_empty())
            {
                actions.push(ArtifactTarget::Message { id });
            }
            if !run.is_null()
                && !run.is_undefined()
                && let Some(id) = Reflect::get(&run, &"id".into())?.as_string()
                && query.get("run").as_deref() == Some(&id)
            {
                let task_id = query.get("task").filter(|task| !task.is_empty());
                let version = query
                    .get("taskVersion")
                    .filter(|version| !version.is_empty());
                let commit = query.get("commit").filter(|commit| !commit.is_empty());
                let target = match (task_id, version, commit) {
                    (Some(task_id), Some(version), Some(commit)) => ArtifactTarget::FrozenTask {
                        run: id,
                        task_id,
                        version,
                        commit,
                    },
                    (Some(task_id), version, _) => {
                        let matches = version.is_none_or(|version| {
                            let observation = crate::research_page::field(&run, "observation");
                            let inspection =
                                crate::research_page::field(&observation, "inspection");
                            let tasks = crate::research_page::field(&inspection, "tasks");
                            js_sys::Array::is_array(&tasks)
                                && js_sys::Array::from(&tasks).iter().any(|task| {
                                    crate::research_page::field(&task, "id") == task_id.as_str()
                                        && crate::research_page::field(&task, "version")
                                            == version.as_str()
                                })
                        });
                        if matches {
                            ArtifactTarget::Task { task_id }
                        } else {
                            ArtifactTarget::OutdatedTask
                        }
                    }
                    (None, _, _) if query.get("view").as_deref() == Some("source") => {
                        ArtifactTarget::Source
                    }
                    _ => ArtifactTarget::Roadmap,
                };
                actions.push(target);
            }
        }
        js(actions)
    }
}
