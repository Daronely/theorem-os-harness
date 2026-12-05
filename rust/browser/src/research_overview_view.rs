use crate::{browser::Listener, research_overview_model::accepted_run};
use js_sys::{Array, Function, Intl, JsString, Object, Promise, Reflect};
use std::{cell::RefCell, collections::HashSet, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{AbortController, Window};

fn get(value: &JsValue, key: &str) -> JsValue {
    Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn text(value: &JsValue, key: &str) -> String {
    get(value, key).as_string().unwrap_or_default()
}

fn items(value: &JsValue, key: &str) -> Array {
    let field = get(value, key);
    if Array::is_array(&field) {
        Array::from(&field)
    } else {
        Array::new()
    }
}

fn active(item: JsValue) -> bool {
    matches!(text(&item, "status").as_str(), "running" | "queued")
}

#[wasm_bindgen]
pub fn filter_research_overview(
    cards: &Array,
    personal: &Array,
    query: &str,
    filter: &str,
    organization: &str,
    tag: &str,
    sort: &str,
) -> Result<Object, JsValue> {
    let ordering = Intl::Collator::new(&Array::new(), &Object::new()).compare();
    let compare = |left: &str, right: &str| {
        let result = ordering
            .call2(&JsValue::UNDEFINED, &left.into(), &right.into())
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or_default();
        (result as i32).cmp(&0)
    };
    let mut seen = HashSet::new();
    let mut tags: Vec<String> = personal
        .iter()
        .flat_map(|item| {
            items(&item, "tags")
                .iter()
                .filter_map(|tag| tag.as_string())
                .collect::<Vec<_>>()
        })
        .filter(|tag| seen.insert(tag.clone()))
        .collect();
    tags.sort_by(|a, b| compare(a, b));
    let normalized = String::from(JsString::from(query).trim().to_locale_lower_case(None));

    let mut visible = Vec::new();
    for card in cards.iter() {
        let project = get(&card, "project");
        let runs = items(&card, "runs");
        if !match filter {
            "all" => true,
            "waiting" => items(&card, "actions").length() > 0,
            "active" => {
                runs.iter().any(active) || items(&card, "formalizations").iter().any(active)
            }
            "passed" => runs.iter().any(|run| accepted_run(&run)),
            _ => false,
        } {
            continue;
        }
        let saved = personal.iter().find(|item| {
            let target = get(item, "target");
            let project_id = text(&target, "projectId");
            if !project.is_null_or_undefined() {
                project_id == text(&project, "id")
            } else {
                project_id.is_empty()
                    && runs
                        .iter()
                        .any(|run| text(&run, "id") == text(&target, "runId"))
            }
        });
        let saved = saved.unwrap_or(JsValue::UNDEFINED);
        let pinned = get(&saved, "pinned").as_bool().unwrap_or_default();
        let state = get(&saved, "status")
            .as_string()
            .unwrap_or_else(|| "active".into());
        let saved_tags = items(&saved, "tags");
        if !(organization == "all"
            || organization == "current" && state != "archived"
            || organization == "pinned" && pinned
            || organization == state)
            || !tag.is_empty()
                && !saved_tags
                    .iter()
                    .any(|value| value.as_string().as_deref() == Some(tag))
        {
            continue;
        }
        let title = text(&card, "title");
        if !normalized.is_empty() {
            let mut search = vec![
                title.clone(),
                text(&project, "description"),
                text(&saved, "nextNote"),
            ];
            search.extend(saved_tags.iter().filter_map(|tag| tag.as_string()));
            for run in runs.iter() {
                search.extend([
                    text(&run, "title"),
                    text(&run, "task"),
                    text(&run, "source"),
                ]);
            }
            search.extend(
                items(&card, "conversations")
                    .iter()
                    .map(|conversation| text(&conversation, "title")),
            );
            let haystack =
                String::from(JsString::from(search.join("\n")).to_locale_lower_case(None));
            if !haystack.contains(&normalized) {
                continue;
            }
        }
        let updated = text(&card, "updatedAt");
        let key = match sort {
            "title" => title,
            "organization" => get(&saved, "updatedAt").as_string().unwrap_or(updated),
            _ => updated,
        };
        visible.push((pinned, key, card, saved));
    }
    visible.sort_by(|(pinned_a, key_a, _, _), (pinned_b, key_b, _, _)| {
        pinned_b.cmp(pinned_a).then_with(|| {
            if matches!(sort, "title" | "oldest") {
                compare(key_a, key_b)
            } else {
                compare(key_b, key_a)
            }
        })
    });

    let rows = Array::new();
    for (_, _, card, saved) in visible {
        let row = Object::new();
        Reflect::set(&row, &"card".into(), &card)?;
        Reflect::set(&row, &"saved".into(), &saved)?;
        rows.push(&row);
    }
    let result = Object::new();
    let tags: Array = tags.into_iter().map(JsValue::from).collect();
    Reflect::set(&result, &"cards".into(), &rows)?;
    Reflect::set(&result, &"tags".into(), &tags)?;
    Reflect::set(
        &result,
        &"queryActive".into(),
        &(!normalized.is_empty()).into(),
    )?;
    Ok(result)
}

#[wasm_bindgen]
pub struct ResearchOverviewReader {
    state: Rc<RefCell<Reader>>,
    timer: Option<(i32, i32)>,
    tick: Closure<dyn FnMut()>,
    _listeners: Vec<Listener>,
}

struct Reader {
    window: Window,
    request: Function,
    receive: Function,
    overview: JsValue,
    personal: Array,
    overview_error: String,
    personal_error: String,
    loading: bool,
    pending: Option<AbortController>,
}

#[wasm_bindgen]
impl ResearchOverviewReader {
    #[wasm_bindgen(constructor)]
    pub fn new(request: Function, receive: Function) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing browser document")?;
        let state = Rc::new(RefCell::new(Reader {
            window: window.clone(),
            request,
            receive,
            overview: JsValue::UNDEFINED,
            personal: Array::new(),
            overview_error: String::new(),
            personal_error: String::new(),
            loading: true,
            pending: None,
        }));
        let refresh = {
            let state = state.clone();
            move || {
                let hidden = state
                    .borrow()
                    .window
                    .document()
                    .is_some_and(|document| document.hidden());
                if !hidden {
                    read(&state);
                }
            }
        };
        let tick = Closure::new(refresh.clone());
        let listeners = vec![
            Listener::new(window.into(), "focus", {
                let refresh = refresh.clone();
                move |_| refresh()
            })?,
            Listener::new(document.into(), "visibilitychange", move |_| refresh())?,
        ];
        read(&state);
        Ok(Self {
            state,
            timer: None,
            tick,
            _listeners: listeners,
        })
    }

    pub fn set_active(&mut self, runs: &Array, formalizations: &Array) -> Result<(), JsValue> {
        let delay = if runs.iter().chain(formalizations.iter()).any(active) {
            15_000
        } else {
            45_000
        };
        if self
            .timer
            .is_some_and(|(_, previous_delay)| previous_delay == delay)
        {
            return Ok(());
        }
        let window = self.state.borrow().window.clone();
        if let Some((timer, _)) = self.timer.take() {
            window.clear_interval_with_handle(timer);
        }
        let timer = window.set_interval_with_callback_and_timeout_and_arguments_0(
            self.tick.as_ref().unchecked_ref(),
            delay,
        )?;
        self.timer = Some((timer, delay));
        Ok(())
    }

    pub fn retry(&self) {
        read(&self.state);
    }

    pub fn saved(&self, item: JsValue) {
        let mut state = self.state.borrow_mut();
        let key = text(&item, "key");
        state.personal = state
            .personal
            .iter()
            .filter(|before| text(before, "key") != key)
            .chain([item])
            .collect();
        state.publish();
    }
}

impl Drop for ResearchOverviewReader {
    fn drop(&mut self) {
        let mut state = self.state.borrow_mut();
        if let Some(controller) = state.pending.take() {
            controller.abort();
        }
        if let Some((timer, _)) = self.timer {
            state.window.clear_interval_with_handle(timer);
        }
    }
}

impl Reader {
    fn publish(&self) {
        let _ = self.receive.call5(
            &JsValue::UNDEFINED,
            &self.overview,
            &self.personal,
            &self.loading.into(),
            &self.overview_error.clone().into(),
            &self.personal_error.clone().into(),
        );
    }
}

fn read(state: &Rc<RefCell<Reader>>) {
    let Ok(controller) = AbortController::new() else {
        return;
    };
    let signal = controller.signal();
    let mut current = state.borrow_mut();
    if let Some(previous) = current.pending.replace(controller) {
        previous.abort();
    }
    current.loading = true;
    current.overview_error.clear();
    current.publish();
    let request = current.request.clone();
    let weak = Rc::downgrade(state);
    drop(current);

    for (path, overview) in [
        ("/api/research/overview", true),
        ("/api/research/personal/problems", false),
    ] {
        let request = request.clone();
        let signal = signal.clone();
        let weak = weak.clone();
        spawn_local(async move {
            if signal.aborted() {
                return;
            }
            let response =
                match request.call2(&JsValue::UNDEFINED, &path.into(), &signal.clone().into()) {
                    Ok(promise) => JsFuture::from(Promise::resolve(&promise)).await,
                    Err(error) => Err(error),
                };
            if signal.aborted() {
                return;
            }
            let Some(state) = weak.upgrade() else { return };
            let mut state = state.borrow_mut();
            if overview {
                state.loading = false;
                match response {
                    Ok(reply) => state.overview = reply,
                    Err(error) => state.overview_error = error.as_string().unwrap_or_default(),
                }
            } else {
                match response {
                    Ok(reply) => {
                        state.personal = items(&reply, "items");
                        state.personal_error.clear();
                    }
                    Err(error) => state.personal_error = error.as_string().unwrap_or_default(),
                }
            }
            state.publish();
        });
    }
}
