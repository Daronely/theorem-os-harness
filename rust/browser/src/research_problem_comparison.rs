use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::escape_html as escape,
    research_inbox::stamp,
    research_page::{element, field},
    research_problem_routes::{array, compare, find_task, model, outcome, string},
    research_task_evidence::render_task_evidence,
    research_transport::ResearchTransport,
    solution_route_ui::SolutionRouteView,
};
use js_sys::{Function, JSON, encode_uri_component};
use serde_json::Value;
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlElement, HtmlSelectElement, RequestInit, UrlSearchParams, Window,
};

#[derive(PartialEq, Eq)]
struct EarlierAttempt {
    run: String,
    project: String,
}

impl EarlierAttempt {
    fn url(&self) -> Result<String, JsValue> {
        let run = String::from(encode_uri_component(&self.run));
        let mut path = format!("/api/research/workspace/brief/{run}");
        if !self.project.is_empty() {
            let query = UrlSearchParams::new()?;
            query.set("project", &self.project);
            path.push('?');
            path.push_str(&String::from(query.to_string()));
        }
        Ok(path)
    }
}

struct Comparison {
    root: Element,
    window: Window,
    english: bool,
    prose: Rc<Prose>,
    on_task: Function,
    transport: ResearchTransport,
    earlier_attempt: RefCell<Option<EarlierAttempt>>,
    current: RefCell<Value>,
    earlier: RefCell<Option<Value>>,
    request: RefCell<Option<AbortController>>,
    briefs: RefCell<Option<[Value; 2]>>,
    views: RefCell<Vec<SolutionRouteView>>,
    chosen: RefCell<String>,
    focus: RefCell<[String; 2]>,
    attempts: RefCell<Option<Value>>,
}

impl Comparison {
    fn text<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn cancel_read(&self) {
        if let Some(request) = self.request.take() {
            request.abort();
        }
    }

    fn set_error(&self, error: Option<&str>) -> Result<(), JsValue> {
        let alert = element(&self.root, "[role=alert]")?;
        alert.set_text_content(error);
        alert.toggle_attribute_with_force("hidden", error.is_none())?;
        Ok(())
    }

    fn load_earlier(self: &Rc<Self>) -> Result<(), JsValue> {
        let selected = self.earlier_attempt.borrow();
        let Some(attempt) = selected.as_ref() else {
            return Ok(());
        };
        let url = attempt.url()?;
        let run = attempt.run.clone();
        let controller = AbortController::new()?;
        let signal = controller.signal();
        self.request.replace(Some(controller));
        let options = RequestInit::new();
        options.set_signal(Some(&signal));
        let transport = self.transport.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = transport.request(url, options.unchecked_into()).await;
            let Some(state) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            state.request.take();
            let result = result.and_then(|data| {
                let payload = JSON::stringify(&data)?;
                let mut value: Value = serde_json::from_str(&String::from(payload))
                    .map_err(|error| JsValue::from_str(&error.to_string()))?;
                let earlier = value["item"].take();
                if earlier["selectedRunId"] != run {
                    return Err(state
                        .text(
                            "返回的证据与所选尝试不符。",
                            "The returned evidence does not match the selected attempt.",
                        )
                        .into());
                }
                Ok(earlier)
            });
            match result {
                Ok(earlier) => {
                    state.earlier.replace(Some(earlier));
                    let _ = state.present();
                }
                Err(error) => match field(&error, "name").as_string().as_deref() {
                    Some("AbortError") if state.transport.is_bound() => {
                        let _ = state.load_earlier();
                    }
                    Some("ResearchSessionChangedError") => (),
                    _ => {
                        let message = field(&error, "message")
                            .as_string()
                            .or_else(|| error.as_string())
                            .unwrap_or_else(|| {
                                state
                                    .text("请求失败，请重试。", "Request failed. Please try again.")
                                    .to_owned()
                            });
                        let _ = state.set_error(Some(&message));
                    }
                },
            }
        });
        Ok(())
    }

    fn present(self: &Rc<Self>) -> Result<(), JsValue> {
        let earlier = self.earlier.borrow();
        let current = self.current.borrow();
        let same = match (earlier.as_ref(), self.briefs.borrow().as_ref()) {
            (Some(earlier), Some([before, after])) => earlier == before && *current == *after,
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(());
        }
        let previous = self.briefs.replace(
            earlier
                .as_ref()
                .map(|value| [value.clone(), current.clone()]),
        );
        let results = element(&self.root, "[data-comparison-results]")?;
        results.toggle_attribute_with_force("hidden", earlier.is_none())?;
        if let Some(before) = earlier.as_ref() {
            self.changes(before, &current)?;
        }
        self.draw_graphs(previous)?;
        self.draw_task()
    }

    fn chosen_task(&self, before: &Value, after: &Value) -> String {
        let chosen = self.chosen.borrow();
        if !chosen.is_empty() {
            return chosen.clone();
        }
        compare(before, after)
            .and_then(|difference| {
                difference
                    .tasks
                    .into_iter()
                    .find(|task| task.kind != "unchanged")
                    .map(|task| task.id)
            })
            .or_else(|| {
                array(&after["tasks"])
                    .first()
                    .map(|task| string(&task["id"]))
            })
            .unwrap_or_default()
            .to_owned()
    }

    fn select_task(&self, task: &str, update_page: bool) -> Result<(), JsValue> {
        self.chosen.replace(task.to_owned());
        let focus = format!("task:{task}");
        self.focus.replace([focus.clone(), focus]);
        if update_page {
            self.on_task.call1(&JsValue::UNDEFINED, &task.into())?;
        }
        self.draw_task()
    }

    fn draw_task(&self) -> Result<(), JsValue> {
        let briefs = self.briefs.borrow();
        let Some([before, after]) = briefs.as_ref() else {
            return Ok(());
        };
        let task = self.chosen_task(before, after);
        let evidence = element(&self.root, "[data-problem-attempt-task-comparison]")?;
        evidence.toggle_attribute_with_force(
            "hidden",
            compare(before, after).is_none() || task.is_empty(),
        )?;
        for (index, (brief, view)) in [before, after]
            .into_iter()
            .zip(self.views.borrow().iter())
            .enumerate()
        {
            let selected = self.focus.borrow()[index].clone();
            let requested = if selected.is_empty() && !task.is_empty() {
                format!("task:{task}")
            } else {
                selected
            };
            let missing = !task.is_empty() && find_task(brief, &task).is_none();
            let route = element(&self.root, &format!("[data-comparison-side='{index}']"))?;
            element(&route, "[data-comparison-missing]")?
                .toggle_attribute_with_force("hidden", !missing)?;
            let valid = !requested.is_empty()
                && requested
                    .strip_prefix("task:")
                    .is_none_or(|id| find_task(brief, id).is_some());
            view.select_silently(if valid { &requested } else { "problem" });
            if !evidence.has_attribute("hidden") {
                render_task_evidence(
                    &element(&evidence, &format!("[data-comparison-evidence='{index}']"))?,
                    find_task(brief, &task),
                    array(&brief["tasks"]),
                    None,
                    &self.prose,
                    self.english,
                )?;
            }
        }
        let changes = self.root.query_selector_all("[data-comparison-task]")?;
        for index in 0..changes.length() {
            if let Some(button) = changes
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            {
                let active =
                    button.get_attribute("data-comparison-task").as_deref() == Some(task.as_str());
                button.set_attribute("aria-pressed", if active { "true" } else { "false" })?;
            }
        }
        Ok(())
    }

    fn changes(&self, before: &Value, after: &Value) -> Result<(), JsValue> {
        let changes = element(&self.root, ".problem-changes")?;
        let explanation = element(&self.root, "[data-comparison-description]")?;
        changes.set_text_content(None);
        let Some(difference) = compare(before, after) else {
            explanation.set_text_content(Some(self.text(
                "两次尝试的陈述、题意或环境不同，或缺少完整环境身份，以下分别展示，不计算进展增量。",
                "The statement, meaning or environment differs, or a complete environment identity is missing. The attempts are shown separately without progress deltas.",
            )));
            return Ok(());
        };
        explanation.set_text_content(Some(self.text(
            "标记说明任务、依赖和检查记录的变化，每条检查只属于各自保存的版本。",
            "Changes refer to recorded tasks, dependencies and checks. Each check belongs to its own saved version.",
        )));
        for task in difference.tasks {
            let labels: Vec<_> = task
                .changes
                .iter()
                .map(|change| match *change {
                    "statement" => self.text("陈述或前提", "Statement or premises"),
                    "dependencies" => self.text("依赖", "Dependencies"),
                    "derivation" => self.text("推导", "Derivation"),
                    "proof" => self.text("证明版本或状态", "Proof version or state"),
                    "checks" => self.text("检查证据", "Check evidence"),
                    _ => self.text("反馈与阻碍", "Feedback and blockers"),
                })
                .collect();
            let status = match task.kind {
                "added" => self.text("新增", "Added"),
                "removed" => self.text("撤回", "Removed"),
                "changed" => self.text("调整", "Changed"),
                _ => self.text("未变", "Unchanged"),
            };
            let document = changes.owner_document().ok_or("Missing document")?;
            let button = document.create_element("button")?;
            button.set_class_name("problem-change");
            button.set_attribute("type", "button")?;
            button.set_attribute("data-comparison-task", task.id)?;
            button.set_attribute("data-change", task.kind)?;
            button.set_inner_html(&format!(
                "<span>{status}</span><strong></strong><small>{}</small>",
                labels.join(" · ")
            ));
            if let Some(value) = find_task(after, task.id).or_else(|| find_task(before, task.id)) {
                self.prose.render_route(
                    &element(&button, "strong")?,
                    string(&value["title"]),
                    false,
                )?;
            }
            changes.append_child(&button)?;
        }
        for (from, to, kind) in difference.edges {
            let status = match kind {
                "added" => self.text("新增依赖", "Added dependency"),
                "removed" => self.text("撤回依赖", "Removed dependency"),
                _ => continue,
            };
            changes.insert_adjacent_html(
                "beforeend",
                &format!(
                    "<p>{status}: <code>{} → {}</code></p>",
                    escape(from),
                    escape(to)
                ),
            )?;
        }
        Ok(())
    }

    fn draw_graphs(self: &Rc<Self>, previous: Option<[Value; 2]>) -> Result<(), JsValue> {
        let briefs = self.briefs.borrow();
        let Some([before, after]) = briefs.as_ref() else {
            self.views.borrow_mut().clear();
            return Ok(());
        };
        let mut views = self.views.borrow_mut();
        let ids = |pair: &[Value; 2]| {
            pair.each_ref()
                .map(|brief| string(&brief["selectedRunId"]).to_owned())
        };
        if previous
            .as_ref()
            .is_none_or(|old| ids(old) != ids(briefs.as_ref().unwrap()))
            || views.len() != 2
        {
            views.clear();
            self.focus.replace(Default::default());
        }
        for (index, brief) in [before, after].into_iter().enumerate() {
            let route = element(&self.root, &format!("[data-comparison-side='{index}']"))?;
            let status = if brief["accepted"] == true {
                self.text("Lean 陈述证明通过", "Lean statement accepted")
            } else {
                outcome(string(&brief["status"]), self.english)
            };
            self.prose.render_route(
                &element(&route, "[data-comparison-title]")?,
                string(&brief["title"]),
                false,
            )?;
            element(&route, "[data-comparison-status]")?.set_text_content(Some(status));
            let id = format!(
                "problem-comparison:{}:{}:{}",
                string(&before["selectedRunId"]),
                string(&after["selectedRunId"]),
                string(&brief["selectedRunId"])
            );
            let route_model = model(id, brief, self.english).to_string();
            if let Some(view) = views.get(index) {
                view.update(&route_model)?;
            } else {
                let weak = Rc::downgrade(self);
                let select = Closure::<dyn Fn(String)>::new(move |selected: String| {
                    if let Some(state) = weak.upgrade() {
                        if let Some(task) = selected.strip_prefix("task:") {
                            let _ = state.select_task(task, false);
                        } else {
                            state.focus.borrow_mut()[index] = selected;
                        }
                    }
                });
                let weak = Rc::downgrade(self);
                let open = Closure::<dyn Fn(String)>::new(move |target: String| {
                    if let Some(state) = weak.upgrade()
                        && let Some(briefs) = state.briefs.borrow().as_ref()
                        && let Some(task) = find_task(&briefs[index], &target)
                        && let Some(href) = task["href"].as_str()
                    {
                        let _ = state.window.location().assign(href);
                    }
                });
                let prose = self.prose.clone();
                views.push(SolutionRouteView::with_rich_renderer(
                    element(&route, ".solution-route-host")?.dyn_into::<HtmlElement>()?,
                    &route_model,
                    false,
                    Some(select.into_js_value().unchecked_into()),
                    Some(open.into_js_value().unchecked_into()),
                    Some(Box::new(move |host, text, block| {
                        let _ = prose.render_route(host, text, block);
                    })),
                )?);
            }
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchProblemComparison {
    state: Rc<Comparison>,
    _listeners: Vec<Listener>,
}

impl Drop for ResearchProblemComparison {
    fn drop(&mut self) {
        self.state.cancel_read();
    }
}

#[wasm_bindgen]
impl ResearchProblemComparison {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        chosen: String,
        transport: &ResearchTransport,
        choose: Function,
        on_task: Function,
    ) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing window")?;
        let document = root.owner_document().ok_or("Missing document")?;
        let prose = Prose::workbench(window.clone(), document)?;
        let state = Rc::new(Comparison {
            root,
            window,
            english,
            prose,
            on_task,
            transport: transport.clone(),
            earlier_attempt: RefCell::default(),
            current: RefCell::default(),
            earlier: RefCell::default(),
            request: RefCell::default(),
            briefs: RefCell::default(),
            views: RefCell::default(),
            chosen: RefCell::new(chosen),
            focus: RefCell::default(),
            attempts: RefCell::default(),
        });
        let t = |zh, en| state.text(zh, en);
        state.root.set_inner_html(&format!(
            r#"<section class="research-panel"><div class="research-section-head"><div><h2>{}</h2></div></div>
<label class="research-field">{}<select data-problem-compare></select></label>
<p class="research-error" role="alert" hidden></p>
<p class="research-empty" data-comparison-empty hidden>{}</p>
<div data-comparison-results hidden><p data-comparison-description></p><div class="problem-changes"></div>
<div class="problem-evidence-comparison" data-problem-attempt-task-comparison hidden>
<section><h3>{}</h3><div data-comparison-evidence="0"></div></section>
<section><h3>{}</h3><div data-comparison-evidence="1"></div></section></div>
<div class="problem-comparison">{}</div></div></section>"#,
            t("比较两次研究的路线与证据", "Compare routes and evidence"),
            t("对照尝试", "Compare with"),
            t("同一道题有两次尝试后，可以并排比较路线。", "Two attempts of this problem are needed to compare routes."),
            t("对照尝试的这一步", "This step in the earlier attempt"),
            t("当前尝试的这一步", "This step in the current attempt"),
            [t("对照尝试", "Earlier attempt"), t("当前尝试", "Current attempt")]
                .into_iter().enumerate().map(|(index, title)| format!(
                    r#"<section data-comparison-side="{index}"><h3>{title}</h3><p><span data-comparison-title></span> · <span data-comparison-status></span></p><p role="status" data-comparison-missing hidden>{}</p><div class="solution-route-host"></div></section>"#,
                    t("这次尝试没有该节点，显示整道题。", "This attempt has no matching node. Showing the whole problem."),
                )).collect::<String>(),
        ));
        let select =
            element(&state.root, "[data-problem-compare]")?.dyn_into::<HtmlSelectElement>()?;
        let select_value = select.clone();
        let change = Listener::new(select.into(), "change", move |_| {
            let _ = choose.call1(&JsValue::UNDEFINED, &select_value.value().into());
        })?;
        let target = state.clone();
        let click = Listener::new(state.root.clone().into(), "click", move |event| {
            if let Some(task) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|el| el.closest("[data-comparison-task]").ok().flatten())
                .and_then(|button| button.get_attribute("data-comparison-task"))
            {
                let _ = target.select_task(&task, true);
            }
        })?;
        Ok(Self {
            state,
            _listeners: vec![change, click],
        })
    }

    pub fn update(&self, after: &str, requested: &str, project: &str) -> Result<(), JsValue> {
        let state = &self.state;
        let after: Value =
            serde_json::from_str(after).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let options = &after["attempts"];
        let run = string(&after["selectedRunId"]);
        let earlier = if requested.is_empty() {
            array(options)
                .iter()
                .rev()
                .find(|attempt| attempt["id"] != run)
                .map(|attempt| string(&attempt["id"]))
                .unwrap_or_default()
        } else {
            requested
        };
        let select =
            element(&state.root, "[data-problem-compare]")?.dyn_into::<HtmlSelectElement>()?;
        if state.attempts.borrow().as_ref() != Some(options) {
            let mut html = format!(
                r#"<option value="">{}</option>"#,
                state.text("选择一次尝试", "Choose an attempt")
            );
            for attempt in array(options).iter().filter(|attempt| attempt["id"] != run) {
                html.push_str(&format!(
                    r#"<option value="{}">{} · {}</option>"#,
                    escape(string(&attempt["id"])),
                    escape(string(&attempt["title"])),
                    escape(&stamp(state.english, string(&attempt["createdAt"]))),
                ));
            }
            select.set_inner_html(&html);
            state.attempts.replace(Some(options.clone()));
        }
        select.set_value(earlier);
        element(&state.root, "[data-comparison-empty]")?
            .toggle_attribute_with_force("hidden", !earlier.is_empty())?;
        let attempt = (!earlier.is_empty()).then(|| EarlierAttempt {
            run: earlier.to_owned(),
            project: project.to_owned(),
        });
        state.current.replace(after);
        if *state.earlier_attempt.borrow() != attempt {
            state.cancel_read();
            state.earlier.take();
            state.earlier_attempt.replace(attempt);
            state.set_error(None)?;
            state.present()?;
            state.load_earlier()
        } else {
            state.present()
        }
    }
}
