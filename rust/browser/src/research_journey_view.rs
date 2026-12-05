use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::text,
    research_changes_since_read::read_item,
    research_journey_markup::{render_attempt_detail, render_attempt_picker},
    research_journey_model::{attempt_id, journey_model, source_id, task_id},
    research_journey_source::ResearchJourneySourceReader,
    research_journey_task_detail::ResearchJourneyTaskDetail,
    research_page::{element, field},
    research_problem_routes::{array, string},
    research_transport::ResearchTransport,
    solution_route_ui::SolutionRouteView,
};
use js_sys::{Date, Function, JSON, encode_uri_component};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, Event, UrlSearchParams, Window};

#[derive(Default)]
struct Data {
    records: Option<Value>,
    frozen: Value,
    focused: Value,
    expanded: HashSet<String>,
    selection: String,
}

struct Graph {
    model: Value,
    view: SolutionRouteView,
}

#[derive(Default)]
struct Display {
    graph: Option<Graph>,
    picker: Value,
    attempt: Value,
    lineage: Value,
    task: Option<ResearchJourneyTaskDetail>,
    source: Option<ResearchJourneySourceReader>,
}

struct View {
    root: Element,
    window: Window,
    english: bool,
    prose: Rc<Prose>,
    transport: ResearchTransport,
    translate: Function,
    run: String,
    url: String,
    data: RefCell<Data>,
    display: RefCell<Display>,
    request: RefCell<Option<AbortController>>,
    next_poll: Cell<f64>,
    timer: Cell<Option<i32>>,
    poll: Closure<dyn Fn()>,
    select_graph: Closure<dyn Fn(String)>,
    open_graph: Closure<dyn Fn(String)>,
    select_task: Closure<dyn Fn(String)>,
    open_source: Closure<dyn Fn(String)>,
    close_source: Closure<dyn Fn()>,
    on_attempt: Function,
    on_task: Function,
}

impl View {
    fn text(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn init(&self) {
        self.root.set_inner_html(&format!(
            r#"<div class="research-section-head"><div><h2>{}</h2></div></div>
            <div data-research-journey>
              <p class="research-error" role="alert" hidden></p>
              <button class="button" type="button" data-journey-refresh hidden>{}</button>
              <p role="status" data-journey-loading>{}</p>
              <div data-journey-content hidden>
                <div data-journey-picker></div>
                <div class="solution-route-host" data-journey-graph></div>
                <section data-journey-detail hidden></section>
                <section data-journey-source-host></section>
              </div>
            </div>"#,
            self.text("全局研究图", "Research journey"),
            self.text("重新读取", "Try again"),
            self.text(
                "正在读取历次尝试与续跑来源…",
                "Loading attempts and continuation sources…"
            ),
        ));
    }

    fn replace_selection(&self, incoming: &Value) -> Result<(), JsValue> {
        let mut data = self.data.borrow_mut();
        let scope_changed =
            data.frozen["moment"]["stateDigest"] != incoming["frozen"]["moment"]["stateDigest"];
        let focus_changed = data.focused != incoming["focused"];
        let record_changed = data.frozen != incoming["frozen"];
        if !record_changed && !focus_changed {
            return Ok(());
        }
        data.frozen = incoming["frozen"].clone();
        data.focused = incoming["focused"].clone();
        if scope_changed || (focus_changed && !data.focused.is_null()) {
            data.selection = if let Some(task) = data.focused["id"].as_str() {
                task_id(&self.run, task)
            } else {
                attempt_id(&self.run)
            };
            data.expanded.insert(self.run.clone());
        }
        drop(data);
        if scope_changed {
            self.hide_source()?;
        }
        self.render()
    }

    fn clear_poll(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule_poll(&self) -> Result<(), JsValue> {
        self.clear_poll();
        if self.request.borrow().is_none()
            && self.window.document().is_some_and(|doc| !doc.hidden())
        {
            let delay = (self.next_poll.get() - Date::now()).max(0.0).ceil() as i32;
            self.timer.set(Some(
                self.window
                    .set_timeout_with_callback_and_timeout_and_arguments_0(
                        self.poll.as_ref().unchecked_ref(),
                        delay,
                    )?,
            ));
        }
        Ok(())
    }

    fn refresh(self: &Rc<Self>) -> Result<(), JsValue> {
        self.clear_poll();
        let controller = AbortController::new()?;
        if let Some(previous) = self.request.replace(Some(controller.clone())) {
            previous.abort();
        }
        let signal = controller.signal();
        let transport = self.transport.clone();
        let url = self.url.clone();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let result = read_item::<Value>(&transport, url, &signal).await;
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.request.take();
            let retry_at = result
                .as_ref()
                .err()
                .and_then(|error| field(error, "retryAt").as_f64())
                .unwrap_or(0.0);
            view.next_poll.set((Date::now() + 15_000.0).max(retry_at));
            report(view.receive(result));
            report(view.schedule_poll());
        });
        Ok(())
    }

    fn receive(&self, result: Result<Value, JsValue>) -> Result<(), JsValue> {
        element(&self.root, "[data-journey-loading]")?.set_attribute("hidden", "")?;
        let error = result.as_ref().err().map(|error| {
            field(error, "message")
                .as_string()
                .or_else(|| error.as_string())
                .unwrap_or_else(|| {
                    self.text("请求失败，请重试。", "Request failed. Please try again.")
                        .to_owned()
                })
        });
        let notice = element(&self.root, "[role=alert]")?;
        notice.set_text_content(error.as_deref());
        notice.toggle_attribute_with_force("hidden", error.is_none())?;
        element(&self.root, "[data-journey-refresh]")?
            .toggle_attribute_with_force("hidden", error.is_none())?;
        match result {
            Ok(journey) => {
                let mut state = self.data.borrow_mut();
                if state.records.as_ref() == Some(&journey) {
                    return Ok(());
                }
                state.records = Some(journey);
            }
            Err(error)
                if matches!(
                    field(&error, "status").as_f64(),
                    Some(401.0 | 403.0 | 404.0)
                ) =>
            {
                self.data.borrow_mut().records.take();
                self.hide_source()?;
            }
            Err(_) => return Ok(()),
        }
        self.render()
    }

    fn chosen<'a>(&self, journey: &'a Value, key: &str) -> Option<&'a Value> {
        let attempts = array(&journey["attempts"]);
        attempts
            .iter()
            .find(|attempt| {
                let run = string(&attempt["id"]);
                key == attempt_id(run)
                    || array(&attempt["tasks"])
                        .iter()
                        .any(|item| key == task_id(run, string(&item["task"]["id"])))
            })
            .or_else(|| attempts.iter().find(|attempt| attempt["id"] == self.run))
    }

    fn present_journey(&self) -> Option<Value> {
        let data = self.data.borrow();
        let mut journey = data.records.clone()?;
        if let Some(id) = data.frozen["attempt"]["id"].as_str()
            && let Some(attempts) = journey["attempts"].as_array_mut()
            && let Some(attempt) = attempts.iter_mut().find(|attempt| attempt["id"] == id)
        {
            *attempt = data.frozen["attempt"].clone();
        }
        Some(journey)
    }

    fn render(&self) -> Result<(), JsValue> {
        let content = element(&self.root, "[data-journey-content]")?;
        let Some(journey) = self.present_journey() else {
            content.set_attribute("hidden", "")?;
            self.display.replace(Display::default());
            return Ok(());
        };
        content.remove_attribute("hidden")?;
        let data = self.data.borrow();
        let key = &data.selection;
        let model = journey_model(
            &journey,
            &data.expanded.iter().map(String::as_str).collect(),
            self.english,
        );
        let chosen = self.chosen(&journey, key);
        let mut display = self.display.borrow_mut();
        let picker = element(&self.root, "[data-journey-picker]")?;
        let picker_value = json!([journey["attempts"], journey["lineage"]]);
        if display.picker != picker_value {
            render_attempt_picker(&picker, &journey, self.english, &self.prose)?;
            display.picker = picker_value;
        }
        set_pressed(
            &picker,
            "data-journey-attempt",
            chosen.map(|attempt| string(&attempt["id"])),
        )?;
        let graph_root = element(&self.root, "[data-journey-graph]")?;
        match &mut display.graph {
            Some(graph) if graph.model["id"] == model["id"] => {
                if graph.model != model {
                    graph.view.update(&model.to_string())?;
                    graph.model = model;
                }
            }
            _ => {
                display.graph.take();
                let prose = self.prose.clone();
                let view = SolutionRouteView::with_rich_renderer(
                    graph_root.dyn_into()?,
                    &model.to_string(),
                    false,
                    Some(function(&self.select_graph)),
                    Some(function(&self.open_graph)),
                    Some(Box::new(move |root, body, block| {
                        report(prose.render_route(root, body, block));
                    })),
                )?;
                display.graph = Some(Graph { model, view });
            }
        }
        if let Some(graph) = &display.graph {
            graph.view.select_silently(key);
        }
        let detail = element(&self.root, "[data-journey-detail]")?;
        if let Some(attempt) = chosen {
            detail.remove_attribute("hidden")?;
            let run = string(&attempt["id"]);
            let lineage = array(&journey["lineage"])
                .iter()
                .filter(|edge| edge["toRunId"] == run)
                .cloned()
                .collect::<Vec<_>>();
            let selected = array(&attempt["tasks"]).iter().find_map(|item| {
                let task = string(&item["task"]["id"]);
                (task_id(run, task) == *key).then_some(task)
            });
            if display.attempt != *attempt || display.lineage.as_array() != Some(&lineage) {
                let previous_host = detail.query_selector("[data-journey-task-host]")?;
                render_attempt_detail(&detail, attempt, &lineage, self.english, &self.prose)?;
                if let Some(previous) = previous_host {
                    let placeholder = element(&detail, "[data-journey-task-host]")?;
                    detail.replace_child(&previous, &placeholder)?;
                }
                display.attempt = attempt.clone();
                display.lineage = Value::Array(lineage);
            }
            set_pressed(&detail, "data-journey-task", selected)?;
            if selected.is_some() && display.task.is_none() {
                let root = element(&detail, "[data-journey-task-host]")?;
                let reader = ResearchJourneyTaskDetail::new(
                    root,
                    self.english,
                    &self.transport,
                    self.translate.clone(),
                    function(&self.select_task),
                    function(&self.open_source),
                )?;
                display.task = Some(reader);
            }
            if let Some(task) = &display.task {
                let observation = if data.frozen["attempt"]["id"] == run {
                    &data.frozen["moment"]
                } else {
                    &Value::Null
                };
                task.update(&json!({"attempt":attempt, "selected":selected.unwrap_or_default(), "observation": observation}).to_string())?;
            }
        } else {
            detail.set_attribute("hidden", "")?;
            detail.set_text_content(None);
            display.attempt = Value::Null;
            display.lineage = Value::Null;
            display.task.take();
        }
        Ok(())
    }

    fn choose(&self, key: &str, open: bool) -> Result<(), JsValue> {
        let Some(journey) = self.present_journey() else {
            return Ok(());
        };
        let mut callback = None;
        let mut packet = Value::Null;
        for attempt in array(&journey["attempts"]) {
            let run = string(&attempt["id"]);
            let task = (!open)
                .then(|| {
                    array(&attempt["tasks"]).iter().find_map(|item| {
                        let task = &item["task"];
                        (key == task_id(run, string(&task["id"]))).then_some(task)
                    })
                })
                .flatten();
            if task.is_some() || key == attempt_id(run) {
                self.data.borrow_mut().expanded.insert(run.to_owned());
                packet = json!({"runId":run, "href":attempt["href"]});
                if let Some(project) = attempt.get("projectId") {
                    packet["projectId"] = project.clone();
                }
                callback = if let Some(task) = task {
                    packet["task"] = task.clone();
                    Some(&self.on_task)
                } else {
                    Some(&self.on_attempt)
                };
                break;
            }
        }
        if open && callback.is_none() {
            let refs = array(&journey["attempts"])
                .iter()
                .flat_map(|attempt| array(&attempt["tasks"]))
                .chain(array(&journey["lineage"]))
                .filter_map(|item| item.get("source").filter(|source| !source.is_null()));
            if let Some(reference) = refs.into_iter().find(|source| key == source_id(source)) {
                return self.show_source(reference);
            }
            return Ok(());
        }
        self.data.borrow_mut().selection = key.to_owned();
        self.render()?;
        if let Some(callback) = callback {
            callback.call1(&JsValue::UNDEFINED, &JSON::parse(&packet.to_string())?)?;
        }
        Ok(())
    }

    fn show_source(&self, reference: &Value) -> Result<(), JsValue> {
        self.hide_source()?;
        let root = element(&self.root, "[data-journey-source-host]")?;
        let reader = ResearchJourneySourceReader::new(
            root,
            self.english,
            &self.transport,
            &json!({"reference":reference}).to_string(),
            function(&self.close_source),
        )?;
        self.display.borrow_mut().source = Some(reader);
        Ok(())
    }

    fn hide_source(&self) -> Result<(), JsValue> {
        self.display.borrow_mut().source.take();
        let root = element(&self.root, "[data-journey-source-host]")?;
        root.set_text_content(None);
        root.remove_attribute("class")?;
        root.remove_attribute("data-journey-source-reader")
    }

    fn click(self: &Rc<Self>, event: Event) -> Result<(), JsValue> {
        let Some(target) = event.target().and_then(|node| node.dyn_into::<Element>().ok())
            .and_then(|node| node.closest("[data-journey-attempt], [data-journey-task], [data-journey-source], [data-journey-expand-all], [data-journey-collapse-all], [data-journey-refresh]").ok().flatten()) else {
            return Ok(());
        };
        if target.has_attribute("data-journey-refresh") {
            self.refresh()
        } else if let Some(run) = target.get_attribute("data-journey-attempt") {
            self.choose(&attempt_id(&run), false)
        } else if let Some(task) = target.get_attribute("data-journey-task") {
            self.choose_task(&task)
        } else if let Some(source) = target.get_attribute("data-journey-source") {
            self.choose(&source, true)
        } else {
            let Some(journey) = self.present_journey() else {
                return Ok(());
            };
            let mut data = self.data.borrow_mut();
            if target.has_attribute("data-journey-expand-all") {
                data.expanded = array(&journey["attempts"])
                    .iter()
                    .map(|attempt| string(&attempt["id"]).to_owned())
                    .collect();
            } else {
                data.expanded.clear();
                data.selection = attempt_id(
                    self.chosen(&journey, &data.selection)
                        .map_or(&self.run, |attempt| string(&attempt["id"])),
                );
            }
            drop(data);
            self.render()
        }
    }

    fn choose_task(&self, id: &str) -> Result<(), JsValue> {
        let Some(journey) = self.present_journey() else {
            return Ok(());
        };
        let Some(attempt) = self.chosen(&journey, &self.data.borrow().selection) else {
            return Ok(());
        };
        self.choose(&task_id(string(&attempt["id"]), id), false)
    }
}

fn set_pressed(root: &Element, attr: &str, selected: Option<&str>) -> Result<(), JsValue> {
    let items = root.query_selector_all(&format!("[{attr}]"))?;
    for index in 0..items.length() {
        if let Some(button) = items
            .item(index)
            .and_then(|node| node.dyn_into::<Element>().ok())
        {
            let pressed = button.get_attribute(attr).as_deref() == selected;
            button.set_attribute("aria-pressed", if pressed { "true" } else { "false" })?;
        }
    }
    Ok(())
}

fn function<T: ?Sized>(closure: &Closure<T>) -> Function {
    closure.as_ref().unchecked_ref::<Function>().clone()
}

fn report(result: Result<(), JsValue>) {
    if let Err(error) = result {
        web_sys::console::error_1(&error);
    }
}

#[wasm_bindgen]
pub struct ResearchJourneyView {
    view: Rc<View>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl ResearchJourneyView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        run: &str,
        project: Option<String>,
        translate: Function,
        on_attempt: Function,
        on_task: Function,
    ) -> Result<Self, JsValue> {
        let document = root
            .owner_document()
            .ok_or("Missing research journey document")?;
        let window = document
            .default_view()
            .ok_or("Missing research journey window")?;
        let prose = Prose::workbench(window.clone(), document.clone())?;
        let url = format!(
            "/api/research/workspace/problem/{}/journey",
            String::from(encode_uri_component(run))
        );
        let url = if let Some(project) = project {
            let query = UrlSearchParams::new()?;
            query.set("project", &project);
            format!("{url}?{}", String::from(query.to_string()))
        } else {
            url
        };
        let view = Rc::new_cyclic(|weak: &std::rc::Weak<View>| {
            let poll = weak.clone();
            let select_graph = weak.clone();
            let open_graph = weak.clone();
            let select_task = weak.clone();
            let open_source = weak.clone();
            let close_source = weak.clone();
            View {
                root,
                window,
                english,
                transport: transport.clone(),
                prose,
                translate,
                url,
                run: run.to_owned(),
                data: RefCell::new(Data {
                    expanded: HashSet::from([run.to_owned()]),
                    selection: attempt_id(run),
                    ..Data::default()
                }),
                display: RefCell::default(),
                request: RefCell::default(),
                next_poll: Cell::default(),
                timer: Cell::default(),
                poll: Closure::new(move || {
                    if let Some(view) = poll.upgrade() {
                        view.timer.take();
                        if view.window.document().is_some_and(|doc| !doc.hidden()) {
                            report(view.refresh());
                        }
                    }
                }),
                select_graph: Closure::new(move |key: String| {
                    if let Some(view) = select_graph.upgrade() {
                        report(view.choose(&key, false));
                    }
                }),
                open_graph: Closure::new(move |key: String| {
                    if let Some(view) = open_graph.upgrade() {
                        report(view.choose(&key, true));
                    }
                }),
                select_task: Closure::new(move |id: String| {
                    if let Some(view) = select_task.upgrade() {
                        report(view.choose_task(&id));
                    }
                }),
                open_source: Closure::new(move |source: String| {
                    if let Some(view) = open_source.upgrade() {
                        match serde_json::from_str::<Value>(&source) {
                            Ok(source) => report(view.show_source(&source)),
                            Err(error) => report(Err(error.to_string().into())),
                        }
                    }
                }),
                close_source: Closure::new(move || {
                    if let Some(view) = close_source.upgrade() {
                        report(view.hide_source());
                    }
                }),
                on_attempt,
                on_task,
            }
        });
        view.init();
        let weak = Rc::downgrade(&view);
        let click = Listener::new(view.root.clone().into(), "click", move |event| {
            if let Some(view) = weak.upgrade() {
                report(view.click(event));
            }
        })?;
        let weak = Rc::downgrade(&view);
        let visible = Listener::new(document.into(), "visibilitychange", move |_| {
            if let Some(view) = weak.upgrade() {
                report(view.schedule_poll());
            }
        })?;
        view.refresh()?;
        Ok(Self {
            view,
            _listeners: [click, visible],
        })
    }

    pub fn update(&self, input: &str) -> Result<(), JsValue> {
        let value = serde_json::from_str(input).map_err(|error| error.to_string())?;
        self.view.replace_selection(&value)
    }
}

impl Drop for ResearchJourneyView {
    fn drop(&mut self) {
        self.view.clear_poll();
        if let Some(request) = self.view.request.take() {
            request.abort();
        }
        self.view.display.replace(Display::default());
        self.view.root.set_text_content(None);
    }
}
