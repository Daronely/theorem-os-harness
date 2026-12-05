use crate::browser::Listener;
use js_sys::{Function, JSON, encode_uri_component};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Element, FocusOptions, HtmlDetailsElement, HtmlElement, KeyboardEvent, MouseEvent, Url,
    UrlSearchParams, Window,
};

const ADDRESS_FIELDS: &[&str] = &[
    "run",
    "tab",
    "project",
    "task",
    "taskVersion",
    "commit",
    "compare",
    "decision",
    "version",
    "feedback",
    "snapshot",
    "changeRecord",
    "map",
    "annotation",
    "accountDraft",
    "draftVersion",
    "at",
    "atState",
];
const SAVED_FIELDS: &[&str] = &[
    "task",
    "taskVersion",
    "commit",
    "compare",
    "decision",
    "version",
    "feedback",
];
const TASK_FIELDS: &[&str] = &[
    "task",
    "taskVersion",
    "commit",
    "decision",
    "annotation",
    "feedback",
];
const DRAFT_FIELDS: &[&str] = &["accountDraft", "draftVersion"];
const MOMENT_FIELDS: &[&str] = &["at", "atState"];
const SECTIONS: &[(&str, &str, &str)] = &[
    ("overview", "题目与结果", "Problem and result"),
    ("route", "解题过程", "Proof process"),
    ("discussion", "讨论", "Discussion"),
    ("compare", "历次尝试", "Attempts"),
    ("stages", "研究记录", "Research notes"),
    ("outcomes", "用量与成果", "Usage and outcomes"),
    ("brief", "预览与导出", "Preview and export"),
];
const PRIMARY_SECTIONS: usize = 3;

#[derive(Clone)]
struct Address(BTreeMap<String, String>);

fn valid_tab(tab: &str) -> &str {
    if SECTIONS.iter().any(|(id, ..)| *id == tab) {
        tab
    } else {
        "overview"
    }
}

impl Address {
    fn read(window: &Window) -> Result<Self, JsValue> {
        let location = window.location();
        let query = UrlSearchParams::new_with_str(&location.search()?)?;
        let mut address = Self(
            ADDRESS_FIELDS
                .iter()
                .map(|&key| (key.to_owned(), query.get(key).unwrap_or_default()))
                .collect(),
        );
        address.set("tab", valid_tab(address.get("tab")).to_owned());
        address.set(
            "map",
            if address.get("map") == "global" && !query.has("annotation") {
                "global"
            } else {
                "attempt"
            },
        );
        if !query.has("feedback")
            && let Some(id) = location.hash()?.strip_prefix("#feedback-")
        {
            address.set("feedback", id);
        }
        Ok(address)
    }

    fn get(&self, key: &str) -> &str {
        self.0.get(key).map(String::as_str).unwrap_or_default()
    }

    fn set(&mut self, key: &str, value: impl Into<String>) {
        self.0.insert(key.to_owned(), value.into());
    }

    fn clear(&mut self, fields: &[&str]) {
        for key in fields {
            self.set(key, "");
        }
    }

    fn href(&self, tab: &str, language: &str) -> Result<String, JsValue> {
        let query = UrlSearchParams::new()?;
        query.set("run", self.get("run"));
        query.set("tab", tab);
        query.set("lang", language);
        for &key in &ADDRESS_FIELDS[2..] {
            let value = self.get(key);
            if !value.is_empty() {
                query.set(key, value);
            }
        }
        let hash = match tab {
            "discussion" if !self.get("feedback").is_empty() => format!(
                "#feedback-{}",
                String::from(encode_uri_component(self.get("feedback")))
            ),
            "overview" if !self.get("changeRecord").is_empty() => "#research-changes".into(),
            _ => String::new(),
        };
        Ok(format!(
            "problem.html?{}{hash}",
            String::from(query.to_string())
        ))
    }

    fn js(&self) -> Result<JsValue, JsValue> {
        JSON::parse(&serde_json::to_string(&self.0).map_err(|error| error.to_string())?)
    }
}

fn json(value: &JsValue) -> Result<Value, JsValue> {
    serde_json::from_str(&String::from(JSON::stringify(value)?))
        .map_err(|error| error.to_string().into())
}

#[wasm_bindgen]
pub fn read_problem_address() -> Result<JsValue, JsValue> {
    Address::read(&web_sys::window().ok_or("Window unavailable")?)?.js()
}

struct State {
    window: Window,
    address: RefCell<Address>,
    language: String,
    change: Function,
    restored: Cell<bool>,
    sections: RefCell<Option<Element>>,
}

impl State {
    fn publish(&self, address: Address) -> Result<(), JsValue> {
        let value = address.js()?;
        self.address.replace(address);
        self.refresh_sections()?;
        self.change.call1(&JsValue::UNDEFINED, &value)?;
        Ok(())
    }

    fn navigate(&self, address: Address, push: bool) -> Result<(), JsValue> {
        let href = address.href(address.get("tab"), &self.language)?;
        let history = self.window.history()?;
        if push {
            history.push_state_with_url(&JsValue::NULL, "", Some(&href))?;
        } else {
            history.replace_state_with_url(&JsValue::NULL, "", Some(&href))?;
        }
        self.publish(address)
    }

    fn close_records(&self) {
        let sections = self.sections.borrow();
        let Some(details) = sections
            .as_ref()
            .and_then(|root| root.query_selector("details").ok().flatten())
            .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
        else {
            return;
        };
        details.set_open(false);
        if let Ok(Some(summary)) = details.query_selector("summary")
            && let Ok(summary) = summary.dyn_into::<HtmlElement>()
        {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = summary.focus_with_options(&options);
        }
    }

    fn localize<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.language == "en" { en } else { zh }
    }

    fn refresh_sections(&self) -> Result<(), JsValue> {
        let sections = self.sections.borrow();
        let Some(root) = sections.as_ref() else {
            return Ok(());
        };
        let address = self.address.borrow();
        let current = address.get("tab");
        let mut record = None;
        for (index, &(tab, zh, en)) in SECTIONS.iter().enumerate() {
            let link =
                crate::research_page::element(root, &format!("[data-problem-section='{tab}']"))?;
            link.set_attribute("href", &address.href(tab, &self.language)?)?;
            if current == tab {
                link.set_attribute("aria-current", "page")?;
                if index >= PRIMARY_SECTIONS {
                    record = Some(self.localize(zh, en));
                }
            } else {
                link.remove_attribute("aria-current")?;
            }
        }
        let summary = crate::research_page::element(root, "summary")?;
        if record.is_some() {
            summary.set_attribute("data-current", "true")?;
        } else {
            summary.remove_attribute("data-current")?;
        }
        summary.set_text_content(Some(
            record.unwrap_or(self.localize("记录与导出", "Records and export")),
        ));
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ProblemNavigation {
    state: Rc<State>,
    _popstate: Listener,
    section_listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ProblemNavigation {
    #[wasm_bindgen(constructor)]
    pub fn new(language: String, change: Function) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Window unavailable")?;
        let state = Rc::new(State {
            address: RefCell::new(Address::read(&window)?),
            window: window.clone(),
            language,
            change,
            restored: Cell::new(false),
            sections: RefCell::new(None),
        });
        let popstate = {
            let state = state.clone();
            Listener::new(window.into(), "popstate", move |_| {
                if let Ok(address) = Address::read(&state.window) {
                    let _ = state.publish(address);
                }
            })?
        };
        Ok(Self {
            state,
            _popstate: popstate,
            section_listeners: Vec::new(),
        })
    }

    pub fn mount_sections(&mut self, root: Element) -> Result<(), JsValue> {
        self.unmount_sections();
        root.set_attribute(
            "aria-label",
            self.state.localize("题目内容", "Problem sections"),
        )?;
        let mut markup = String::new();
        for (index, &(tab, zh, en)) in SECTIONS.iter().enumerate() {
            if index == PRIMARY_SECTIONS {
                markup.push_str(r#"<details class="problem-records-menu" data-problem-records-menu><summary></summary><div>"#);
            }
            markup.push_str(&format!(
                r#"<a data-problem-section="{tab}">{}</a>"#,
                self.state.localize(zh, en)
            ));
        }
        markup.push_str("</div></details>");
        root.set_inner_html(&markup);
        let click = {
            let state = self.state.clone();
            Listener::new(root.clone().into(), "click", move |event| {
                let Some(mouse) = event.dyn_ref::<MouseEvent>() else {
                    return;
                };
                if mouse.button() != 0
                    || mouse.ctrl_key()
                    || mouse.meta_key()
                    || mouse.shift_key()
                    || mouse.alt_key()
                {
                    return;
                }
                let Some(link) = event
                    .target()
                    .and_then(|node| node.dyn_into::<Element>().ok())
                    .and_then(|node| node.closest("[data-problem-section]").ok().flatten())
                else {
                    return;
                };
                let Some(tab) = link.get_attribute("data-problem-section") else {
                    return;
                };
                event.prevent_default();
                let mut address = state.address.borrow().clone();
                address.set("tab", tab);
                let _ = state.navigate(address, true);
                if link.closest("details").ok().flatten().is_some() {
                    state.close_records();
                }
            })?
        };
        let details = crate::research_page::element(&root, "details")?;
        let escape = {
            let state = self.state.clone();
            Listener::new(details.into(), "keydown", move |event| {
                if event
                    .dyn_ref::<KeyboardEvent>()
                    .is_some_and(|key| key.key() == "Escape")
                {
                    event.prevent_default();
                    state.close_records();
                }
            })?
        };
        self.section_listeners = vec![click, escape];
        self.state.sections.replace(Some(root));
        self.state.refresh_sections()
    }

    pub fn unmount_sections(&mut self) {
        self.section_listeners.clear();
        self.state.sections.take();
    }

    pub fn update(&self, changes: JsValue, push: bool) -> Result<(), JsValue> {
        let patch = json(&changes)?;
        let mut address = self.state.address.borrow().clone();
        for &key in ADDRESS_FIELDS {
            if let Some(value) = patch[key].as_str() {
                address.set(key, value);
            }
        }
        self.state.navigate(address, push)
    }

    pub fn choose_attempt(&self, run: &str, project: Option<String>) -> Result<(), JsValue> {
        let mut address = self.state.address.borrow().clone();
        if project
            .as_deref()
            .is_some_and(|project| project != address.get("project"))
            || address.get("compare") == run
        {
            address.set("compare", "");
        }
        address.set("run", run);
        if let Some(project) = project {
            address.set("project", project);
        }
        address.clear(TASK_FIELDS);
        address.clear(DRAFT_FIELDS);
        address.clear(MOMENT_FIELDS);
        self.state.navigate(address, true)
    }

    pub fn choose_moment(&self, sequence: &str, digest: &str) -> Result<(), JsValue> {
        let mut address = self.state.address.borrow().clone();
        address.set("at", sequence);
        address.set("atState", digest);
        address.clear(TASK_FIELDS);
        self.state.navigate(address, true)
    }

    pub fn select_task(
        &self,
        id: &str,
        version: &str,
        commit: &str,
        run: Option<String>,
        project: Option<String>,
    ) -> Result<(), JsValue> {
        let mut address = self.state.address.borrow().clone();
        if let Some(run) = run {
            if run != address.get("run") {
                address.clear(MOMENT_FIELDS);
            }
            address.set("run", run);
        }
        if let Some(project) = project {
            if project != address.get("project") {
                address.set("compare", "");
            }
            address.set("project", project);
        }
        address.clear(TASK_FIELDS);
        address.clear(DRAFT_FIELDS);
        address.set("task", id);
        address.set("taskVersion", version);
        address.set("commit", commit);
        self.state.navigate(address, false)
    }

    pub fn restore(&self, owner: &str, ledger: JsValue) -> Result<(), JsValue> {
        if self.state.restored.replace(true) {
            return Ok(());
        }
        let mut address = self.state.address.borrow().clone();
        if !address.get("run").is_empty() {
            return Ok(());
        }
        let memory = self.state.window.local_storage().ok().flatten();
        let saved: Value = memory
            .and_then(|memory| {
                memory
                    .get_item(&format!("theoremos.problem-view.v1:{owner}"))
                    .ok()
                    .flatten()
            })
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let saved_id = format!("proof:{}", saved["run"].as_str().unwrap_or_default());
        let data = json(&ledger)?;
        let mut entries: Vec<_> = crate::research_problem_routes::array(&data["groups"])
            .iter()
            .flat_map(|group| crate::research_problem_routes::array(&group["entries"]))
            .filter(|entry| entry["stage"] == "proof")
            .collect();
        entries.sort_by_key(|entry| entry["startedAt"].as_str().unwrap_or_default());
        let Some(entry) = entries
            .iter()
            .find(|entry| entry["id"] == saved_id)
            .or_else(|| entries.last())
        else {
            return Ok(());
        };
        let Some(run) = entry["id"]
            .as_str()
            .and_then(|id| id.strip_prefix("proof:"))
        else {
            return Ok(());
        };
        let href = Url::new_with_base(
            entry["href"].as_str().unwrap_or_default(),
            &self.state.window.location().href()?,
        )?;
        for key in SAVED_FIELDS {
            address.set(key, saved[*key].as_str().unwrap_or_default());
        }
        address.set("run", run);
        address.set(
            "project",
            href.search_params().get("id").unwrap_or_default(),
        );
        address.set("tab", valid_tab(saved["tab"].as_str().unwrap_or_default()));
        self.state.navigate(address, false)
    }

    pub fn remember(&self, owner: &str) {
        if let Ok(Some(memory)) = self.state.window.local_storage()
            && let Ok(raw) = serde_json::to_string(&self.state.address.borrow().0)
        {
            let _ = memory.set_item(&format!("theoremos.problem-view.v1:{owner}"), &raw);
        }
    }
}
