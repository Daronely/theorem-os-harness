use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::{escape_html as escape, text},
    research_check_reader::ResearchCheckReader,
    research_page::element,
    research_transport::ResearchTransport,
};
use js_sys::{Function, JSON};
use serde::Deserialize;
use serde_json::Value;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlDetailsElement, UrlSearchParams};

#[derive(Deserialize)]
struct Input {
    attempt: Attempt,
    selected: String,
    observation: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    id: String,
    project_id: Option<String>,
    tasks: Vec<JourneyTask>,
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct JourneyTask {
    task: Task,
    source: Option<Value>,
    source_status: String,
    dependents: Vec<String>,
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    version: String,
    title: String,
    objective: String,
    statement: Option<String>,
    derivation: Option<String>,
    depends_on: Vec<String>,
    premises: Vec<String>,
    finding: Option<String>,
    feedback: Option<String>,
    commit: Option<String>,
    checks: Vec<Check>,
}

#[derive(Clone, Deserialize, PartialEq)]
struct Check {
    id: String,
    passed: bool,
}

#[derive(PartialEq)]
struct Detail {
    run: String,
    project: Option<String>,
    observation: Option<Value>,
    item: JourneyTask,
    prerequisites: Vec<Connection>,
    dependents: Vec<Connection>,
}

#[derive(PartialEq)]
struct Connection {
    id: String,
    title: Option<String>,
}

impl Input {
    fn detail(self) -> Option<Detail> {
        let item = self
            .attempt
            .tasks
            .iter()
            .find(|item| item.task.id == self.selected)?;
        let related = |ids: &[String]| {
            ids.iter()
                .map(|id| Connection {
                    id: id.clone(),
                    title: self
                        .attempt
                        .tasks
                        .iter()
                        .find(|item| item.task.id == *id)
                        .map(|item| item.task.title.clone()),
                })
                .collect()
        };
        Some(Detail {
            prerequisites: related(&item.task.depends_on),
            dependents: related(&item.dependents),
            run: self.attempt.id,
            project: self.attempt.project_id,
            observation: self.observation,
            item: item.clone(),
        })
    }
}

impl Detail {
    fn participation_url(&self) -> Result<String, JsValue> {
        let task = &self.item.task;
        let params = UrlSearchParams::new()?;
        params.set("run", &self.run);
        if let Some(project) = &self.project {
            params.set("project", project);
        }
        params.set("tab", "route");
        params.set("task", &task.id);
        if self.observation.is_none() {
            params.set("taskVersion", &task.version);
            if let Some(commit) = &task.commit {
                params.set("commit", commit);
            }
        }
        Ok(format!("problem.html?{}", String::from(params.to_string())))
    }

    fn same_evidence(&self, previous: &Self) -> bool {
        self.run == previous.run
            && self.project == previous.project
            && self.item.task.id == previous.item.task.id
            && self.item.task.version == previous.item.task.version
            && self.item.task.commit == previous.item.task.commit
            && self.observation == previous.observation
    }
}

#[derive(Default)]
struct Markup<'a> {
    html: String,
    prose: Vec<(&'a str, bool)>,
}

impl<'a> Markup<'a> {
    fn prose(&mut self, tag: &str, source: &'a str, block: bool) {
        let index = self.prose.len();
        self.prose.push((source, block));
        write!(
            self.html,
            r#"<{tag} data-journey-task-prose="{index}"></{tag}>"#
        )
        .unwrap();
    }

    fn section(&mut self, label: &str, source: &'a str) {
        write!(self.html, "<section><h4>{label}</h4>").unwrap();
        self.prose("div", source, true);
        self.html.push_str("</section>");
    }

    fn connections(&mut self, label: &str, empty: &str, items: &'a [Connection], missing: &str) {
        write!(self.html, "<section><h4>{label}</h4>").unwrap();
        if items.is_empty() {
            write!(self.html, "<p>{empty}</p>").unwrap();
        }
        for item in items {
            let id = escape(&item.id);
            if let Some(title) = &item.title {
                write!(
                    self.html,
                    r#"<button type="button" class="text-button" data-journey-related-task="{id}">"#
                )
                .unwrap();
                self.prose("span", title, false);
                self.html.push_str(" →</button>");
            } else {
                write!(self.html, "<span>{id} · {missing}</span>").unwrap();
            }
        }
        self.html.push_str("</section>");
    }

    fn show(self, root: &Element, renderer: &Rc<Prose>) -> Result<(), JsValue> {
        root.set_inner_html(&self.html);
        for (index, (source, block)) in self.prose.into_iter().enumerate() {
            renderer.render_route(
                &element(root, &format!("[data-journey-task-prose='{index}']"))?,
                source,
                block,
            )?;
        }
        Ok(())
    }
}

struct OpenCheck {
    id: String,
    details: HtmlDetailsElement,
    _reader: ResearchCheckReader,
}

struct State {
    root: Element,
    english: bool,
    transport: ResearchTransport,
    prose: Rc<Prose>,
    translate: Function,
    select: Function,
    open_source: Function,
    detail: RefCell<Option<Detail>>,
    open_check: RefCell<Option<OpenCheck>>,
}

impl State {
    fn render(&self, detail: &Detail) -> Result<(), JsValue> {
        let label = |zh, en| text(self.english, zh, en);
        let task = &detail.item.task;
        let mut markup = Markup::default();
        markup.prose("h3", &task.title, false);
        markup.prose(
            "div",
            task.statement.as_deref().unwrap_or(&task.objective),
            true,
        );
        markup.html.push_str(r#"<div class="journey-connections">"#);
        let missing = label("这个版本中未保存", "Not saved in this version");
        markup.connections(
            label("从哪里来", "Prerequisites"),
            label(
                "从原题与所列前提出发",
                "Starts from the problem and the premises below",
            ),
            &detail.prerequisites,
            missing,
        );
        markup.connections(
            label("接到哪一步", "Used by"),
            label(
                "当前计划未记录后续依赖",
                "No later dependency is recorded in this plan",
            ),
            &detail.dependents,
            missing,
        );
        markup.html.push_str("</div>");
        if !task.premises.is_empty() {
            write!(
                markup.html,
                "<section><h4>{}</h4>",
                label("所用前提", "Premises")
            )
            .unwrap();
            for premise in &task.premises {
                markup.prose("div", premise, true);
            }
            markup.html.push_str("</section>");
        }
        markup.section(
            label("这一步怎样推出", "Derivation"),
            task.derivation.as_deref().unwrap_or_else(|| {
                label(
                    "这个任务版本未保存逐步推导。",
                    "No step-by-step derivation was saved for this task version.",
                )
            }),
        );
        if let Some(finding) = task.finding.as_deref().filter(|value| !value.is_empty()) {
            markup.section(label("得到的结论", "Finding"), finding);
        }
        if let Some(feedback) = task.feedback.as_deref().filter(|value| !value.is_empty()) {
            markup.section(label("反馈与阻碍", "Feedback and blockers"), feedback);
        }
        write!(
            markup.html,
            "<section><h4>{}</h4>",
            label("这一版本的检查", "Checks for this version")
        )
        .unwrap();
        if task.checks.is_empty() {
            write!(
                markup.html,
                "<p>{}</p>",
                label(
                    "没有匹配此任务、源码和环境的检查回执。",
                    "No check receipt matches this task, source and environment."
                )
            )
            .unwrap();
        }
        for check in &task.checks {
            let id = escape(&check.id);
            let status = if check.passed {
                label("检查通过", "Check passed")
            } else {
                label("检查未通过", "Check failed")
            };
            write!(
                markup.html,
                r#"<details data-journey-check="{id}"><summary>{status} · {id}</summary></details>"#
            )
            .unwrap();
        }
        let participate = if detail.observation.is_some() {
            label("回到当前记录参与研究", "Participate in the current record")
        } else {
            label("进入这一步参与研究", "Participate in this step")
        };
        write!(markup.html, r#"</section><div class="research-actions"><a class="button button-primary" data-journey-participate href="{}">{participate} →</a>"#,
            escape(&detail.participation_url()?)).unwrap();
        if detail.item.source.is_some() {
            write!(
                markup.html,
                r#"<button class="button" type="button" data-journey-open-source>{} →</button>"#,
                label("查看这一版本源码", "Read this source version")
            )
            .unwrap();
        } else {
            let notice = if detail.item.source_status == "ambiguous" {
                label(
                    "保存了多个源码身份，无法唯一定位。",
                    "Multiple source identities were saved; this version cannot be uniquely located.",
                )
            } else {
                label(
                    "这个任务版本没有可读取的源码记录。",
                    "This task version has no readable source record.",
                )
            };
            write!(markup.html, r#"<p class="research-status">{notice}</p>"#).unwrap();
        }
        markup.html.push_str("</div>");
        self.root
            .set_attribute("data-journey-task-detail", &task.id)?;
        self.root
            .set_attribute("data-task-version", &task.version)?;
        self.root.remove_attribute("hidden")?;
        markup.show(&self.root, &self.prose)
    }

    fn clear_check(&self) {
        if let Some(opened) = self.open_check.take() {
            opened.details.set_open(false);
            if let Ok(Some(reader)) = opened.details.query_selector("[data-research-check]") {
                reader.remove();
            }
        }
    }

    fn toggle_check(&self, details: HtmlDetailsElement) -> Result<(), JsValue> {
        let Some(id) = details.get_attribute("data-journey-check") else {
            return Ok(());
        };
        if !self.root.contains(Some(details.as_ref())) {
            return Ok(());
        }
        let active = self
            .open_check
            .borrow()
            .as_ref()
            .is_some_and(|open| open.details == details);
        if !details.open() {
            if active {
                self.clear_check();
            }
            return Ok(());
        }
        if active {
            return Ok(());
        }
        self.clear_check();
        let data = self.detail.borrow();
        let Some(detail) = data.as_ref() else {
            return Ok(());
        };
        let observation = detail
            .observation
            .as_ref()
            .map(|value| JSON::parse(&value.to_string()))
            .transpose()?
            .unwrap_or(JsValue::UNDEFINED);
        let root = self
            .root
            .owner_document()
            .ok_or("Missing task detail document")?
            .create_element("section")?;
        root.set_class_name("research-check-reader");
        root.set_attribute("data-research-check", &id)?;
        details.append_child(&root)?;
        let reader = ResearchCheckReader::new(
            root,
            self.english,
            &self.transport,
            &detail.run,
            detail.project.clone(),
            &id,
            &observation,
            self.translate.clone(),
            None,
        )?;
        self.open_check.replace(Some(OpenCheck {
            id,
            details,
            _reader: reader,
        }));
        Ok(())
    }

    fn click(&self, target: &Element) -> Result<(), JsValue> {
        if let Some(id) = target
            .closest("[data-journey-related-task]")?
            .and_then(|button| button.get_attribute("data-journey-related-task"))
        {
            self.select.call1(&JsValue::UNDEFINED, &id.into())?;
        } else if target.closest("[data-journey-open-source]")?.is_some() {
            let source = self
                .detail
                .borrow()
                .as_ref()
                .and_then(|detail| detail.item.source.as_ref().map(Value::to_string));
            if let Some(source) = source {
                self.open_source
                    .call1(&JsValue::UNDEFINED, &source.into())?;
            }
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchJourneyTaskDetail {
    state: Rc<State>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchJourneyTaskDetail {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        translate: Function,
        select: Function,
        open_source: Function,
    ) -> Result<Self, JsValue> {
        let document = root
            .owner_document()
            .ok_or("Missing task detail document")?;
        let window = document
            .default_view()
            .ok_or("Missing task detail window")?;
        let state = Rc::new(State {
            root,
            english,
            transport: transport.clone(),
            prose: Prose::workbench(window, document)?,
            translate,
            select,
            open_source,
            detail: RefCell::default(),
            open_check: RefCell::default(),
        });
        let weak = Rc::downgrade(&state);
        let click = Listener::new(state.root.clone().into(), "click", move |event| {
            if let Some(state) = weak.upgrade()
                && let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                && let Err(error) = state.click(&target)
            {
                web_sys::console::error_1(&error);
            }
        })?;
        let weak = Rc::downgrade(&state);
        let toggle =
            Listener::with_capture(state.root.clone().into(), "toggle", true, move |event| {
                if let Some(state) = weak.upgrade()
                    && let Some(details) = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlDetailsElement>().ok())
                    && let Err(error) = state.toggle_check(details)
                {
                    web_sys::console::error_1(&error);
                }
            })?;
        Ok(Self {
            state,
            _listeners: vec![click, toggle],
        })
    }

    pub fn update(&self, payload: &str) -> Result<(), JsValue> {
        let input: Input = serde_json::from_str(payload).map_err(|error| error.to_string())?;
        let detail = input.detail();
        let state = &self.state;
        let previous = state.detail.borrow();
        if detail == *previous {
            return Ok(());
        }
        let reopened = previous
            .as_ref()
            .zip(detail.as_ref())
            .filter(|(before, after)| after.same_evidence(before))
            .and_then(|_| {
                state
                    .open_check
                    .borrow()
                    .as_ref()
                    .map(|opened| opened.id.clone())
            });
        drop(previous);
        state.clear_check();
        if let Some(detail) = &detail {
            state.render(detail)?;
        } else {
            state.root.set_text_content(None);
            state.root.set_attribute("hidden", "")?;
            state.root.remove_attribute("data-journey-task-detail")?;
            state.root.remove_attribute("data-task-version")?;
        }
        state.detail.replace(detail);
        if let Some(id) = reopened {
            let candidates = state.root.query_selector_all("[data-journey-check]")?;
            for index in 0..candidates.length() {
                let Some(element) = candidates
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlDetailsElement>().ok())
                else {
                    continue;
                };
                if element.get_attribute("data-journey-check").as_deref() == Some(&id) {
                    element.set_open(true);
                    break;
                }
            }
        }
        Ok(())
    }
}
