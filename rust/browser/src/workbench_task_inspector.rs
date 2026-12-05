use crate::{browser::Listener, browser_translate::translated, markup_text::escape_html as escape};
use js_sys::Function;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, fmt::Write};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlElement, ResizeObserver};

mod observation;
use observation::Observation;
pub(super) use observation::{kind_label, state_label};

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
enum Inspector {
    Empty,
    #[serde(rename_all = "camelCase")]
    Missing {
        id: String,
        version: String,
        has_current: bool,
    },
    Task {
        task: Box<Task>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Task {
    id: String,
    version: String,
    kind_label: String,
    state: String,
    state_label: String,
    proof: String,
    objective: String,
    historical: bool,
    current_version: Option<String>,
    facts: Vec<Fact>,
    #[serde(rename = "type")]
    exact_type: String,
    details: Vec<Detail>,
    artifacts: Vec<Artifact>,
    has_checks: bool,
}

#[derive(Deserialize)]
struct Fact {
    name: String,
    value: String,
}

#[derive(Deserialize)]
struct Detail {
    title: String,
    value: Value,
    id: String,
}

#[derive(Deserialize)]
struct Artifact {
    kind: ArtifactKind,
    label: String,
    attributes: HashMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum ArtifactKind {
    Source,
    Check,
}

type Rows = Vec<(String, String)>;

impl Inspector {
    fn key(&self) -> (&str, &str, &str) {
        match self {
            Self::Empty => ("empty", "", ""),
            Self::Missing { id, version, .. } => ("missing", id, version),
            Self::Task { task } => ("task", &task.id, &task.version),
        }
    }

    fn rows(&self, translator: &Function) -> Rows {
        let label = |text: &str| escape(&translated(translator, text, &[]));
        let mut rows = Vec::new();
        let mut row = |key: &str, markup| rows.push((key.to_owned(), markup));
        match self {
            Self::Empty => row("empty", help(&label("选择一个任务查看合同与证据"))),
            Self::Missing {
                id,
                version,
                has_current,
            } => {
                row("heading", heading(id, version, id));
                row(
                    "notice",
                    format!(
                        "<p data-task-history-notice>{}</p>",
                        label("所选任务合同未保留，不能以当前同名任务替代。")
                    ),
                );
                row(
                    "version",
                    format!(
                        "<code data-inspected-task-version>{}</code>",
                        escape(version)
                    ),
                );
                if *has_current {
                    row("current", current_button(&label("查看当前版本")));
                }
            }
            Self::Task { task } => {
                let name = format!("{} · {}", task.id, task.kind_label);
                let status = if task.historical {
                    String::new()
                } else {
                    format!(
                        r#"<span class="collab-inspected-state">{}</span>"#,
                        escape(&task.state_label)
                    )
                };
                row(
                    "heading",
                    format!(
                        r#"<div class="collab-inspected-title" data-task-state="{}" data-task-proof="{}">{}{status}</div>"#,
                        escape(&task.state),
                        escape(&task.proof),
                        heading(&task.id, &task.version, &name)
                    ),
                );
                if task.historical {
                    let current = match task
                        .current_version
                        .as_deref()
                        .filter(|version| !version.is_empty())
                    {
                        Some(version) => {
                            row("current", current_button(&label("查看当前版本")));
                            translated(translator, "当前版本为 {0}", &[version])
                        }
                        None => translated(translator, "当前计划已无此任务", &[]),
                    };
                    let notice = escape(&translated(
                        translator,
                        "正在查看历史任务合同。{0}；旧合同未保存完整调度历史。",
                        &[&current],
                    ));
                    rows.insert(
                        1,
                        (
                            "notice".into(),
                            format!(
                                r#"<p class="collab-notice" data-task-history-notice>{notice}</p>"#,
                            ),
                        ),
                    );
                }
                task.append_rows(&mut rows, &label);
            }
        }
        rows
    }
}

impl Task {
    fn append_rows(&self, rows: &mut Rows, label: &impl Fn(&str) -> String) {
        let mut row = |key: &str, markup| rows.push((key.to_owned(), markup));
        row(
            "objective",
            format!(
                r#"<p class="collab-inspected-objective" data-clamped="true">{}</p>"#,
                escape(&self.objective)
            ),
        );
        row(
            "objective-toggle",
            format!(
                r#"<button type="button" class="text-button collab-objective-toggle" data-focus-key="task-objective-toggle" aria-expanded="false" hidden>{}</button>"#,
                label("展开完整目标")
            ),
        );
        row(
            "version",
            format!(
                r#"<div class="collab-inspected-version"><span>{}</span><code data-inspected-task-version>{}</code></div>"#,
                label(if self.historical {
                    "历史任务版本"
                } else {
                    "当前任务版本"
                }),
                escape(&self.version)
            ),
        );
        let mut facts = String::from(r#"<dl class="collab-facts">"#);
        for fact in &self.facts {
            write!(
                facts,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                escape(&fact.name),
                escape(&fact.value)
            )
            .unwrap();
        }
        facts.push_str("</dl>");
        row("facts", facts);
        row(
            "actions",
            format!(
                r#"<div class="collab-artifact-links"><button type="button" class="text-button" data-collab-deliveries-task>{}</button><button type="button" class="text-button" data-collab-changes-task>{}</button><button type="button" class="text-button" data-collab-reviews-task>{}</button></div>"#,
                label("查看此任务交付"),
                label("查看此任务变化"),
                label("查看此任务审阅")
            ),
        );
        row("type-heading", format!("<h5>{}</h5>", label("精确类型")));
        row("type", code(&self.exact_type));
        for detail in &self.details {
            let value = match &detail.value {
                Value::String(value) => value.clone(),
                value => serde_json::to_string_pretty(value)
                    .expect("inspector details serialize as JSON"),
            };
            row(
                &format!("detail:{}", detail.id),
                format!(
                    r#"<details class="collab-detail" data-detail-key="{}"><summary>{}</summary>{}</details>"#,
                    escape(&detail.id),
                    escape(&detail.title),
                    code(&value),
                ),
            );
        }
        row(
            "artifacts-heading",
            format!("<h5>{}</h5>", label("源码与检查回执")),
        );
        row(
            "artifacts-help",
            help(&label("每份产物固定到其任务版本、commit 和环境。")),
        );
        let mut artifacts = String::from(r#"<div class="collab-artifact-links">"#);
        for artifact in &self.artifacts {
            let kind = match artifact.kind {
                ArtifactKind::Source => "source",
                ArtifactKind::Check => "check",
            };
            write!(
                artifacts,
                r#"<button type="button" class="button collab-artifact-{kind}""#
            )
            .unwrap();
            for name in [
                "data-collab-source",
                "data-source-version",
                "data-source-snapshot",
                "data-collab-check",
                "data-check-identity",
                "data-focus-key",
            ] {
                if let Some(value) = artifact.attributes.get(name) {
                    write!(artifacts, r#" {name}="{}""#, escape(value)).unwrap();
                }
            }
            write!(artifacts, ">{}</button>", escape(&artifact.label)).unwrap();
        }
        artifacts.push_str("</div>");
        row("artifacts", artifacts);
        if !self.has_checks {
            row("no-checks", help(&label("尚无已归档检查回执")));
        }
    }
}

fn heading(id: &str, version: &str, label: &str) -> String {
    format!(
        r#"<h4 data-inspected-task-heading data-focus-key="inspected-{}-{}" tabindex="-1">{}</h4>"#,
        escape(id),
        escape(version),
        escape(label)
    )
}

fn code(value: &str) -> String {
    // Markup parsing drops the first newline immediately after a pre start tag.
    format!(
        r#"<pre class="collab-code" tabindex="0">
{}</pre>"#,
        escape(value)
    )
}

fn help(label: &str) -> String {
    format!(r#"<p class="collab-help">{label}</p>"#)
}

fn current_button(label: &str) -> String {
    format!(
        r#"<button type="button" class="button" data-task-current data-focus-key="task-current">{label}</button>"#
    )
}

fn measure_objective(root: &HtmlElement) {
    if let (Ok(Some(objective)), Ok(Some(toggle))) = (
        root.query_selector(".collab-inspected-objective[data-clamped]"),
        root.query_selector(".collab-objective-toggle"),
    ) {
        toggle
            .unchecked_ref::<HtmlElement>()
            .set_hidden(objective.scroll_height() <= objective.client_height() + 1);
    }
}

struct Row {
    markup: String,
    node: Element,
}

#[wasm_bindgen]
pub struct WorkbenchTaskInspector {
    root: HtmlElement,
    translator: Function,
    observation: Observation,
    key: Option<(String, String, String)>,
    rows: HashMap<String, Row>,
    resize_observer: ResizeObserver,
    _resize: Closure<dyn FnMut()>,
    _toggle: Listener,
}

#[wasm_bindgen]
impl WorkbenchTaskInspector {
    #[wasm_bindgen(constructor)]
    pub fn new(root: HtmlElement, translator: Function) -> Result<WorkbenchTaskInspector, JsValue> {
        let resize = Closure::<dyn FnMut()>::new({
            let root = root.clone();
            move || measure_objective(&root)
        });
        let resize_observer = ResizeObserver::new(resize.as_ref().unchecked_ref())?;
        let toggle = Listener::new(root.clone().into(), "click", {
            let root = root.clone();
            let translator = translator.clone();
            move |event| {
                if let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                    && target.class_list().contains("collab-objective-toggle")
                    && let Ok(Some(objective)) = root.query_selector(".collab-inspected-objective")
                {
                    let expanded = objective.has_attribute("data-clamped");
                    let _ = objective.toggle_attribute_with_force("data-clamped", !expanded);
                    let _ = target
                        .set_attribute("aria-expanded", if expanded { "true" } else { "false" });
                    target.set_text_content(Some(&translated(
                        &translator,
                        if expanded {
                            "收起目标"
                        } else {
                            "展开完整目标"
                        },
                        &[],
                    )));
                    measure_objective(&root);
                }
            }
        })?;
        root.set_text_content(None);
        root.remove_attribute("data-markup")?;
        Ok(Self {
            root,
            translator,
            observation: Observation::default(),
            key: None,
            rows: HashMap::new(),
            resize_observer,
            _resize: resize,
            _toggle: toggle,
        })
    }

    pub fn update(&mut self, props: &str) -> Result<(), JsValue> {
        let inspector: Inspector =
            serde_json::from_str(props).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.draw(inspector)
    }

    pub fn set_observation(&mut self, observation: &str) -> Result<(), JsValue> {
        self.observation = serde_json::from_str(observation)
            .map_err(|error| js_sys::Error::new(&error.to_string()))?;
        Ok(())
    }

    pub fn select_task(
        &mut self,
        task_id: &str,
        version: Option<String>,
        localize: &Function,
        english: bool,
    ) -> Result<(), JsValue> {
        self.draw(self.observation.select(
            task_id,
            version.as_deref(),
            &self.translator,
            localize,
            english,
        ))
    }
}

impl WorkbenchTaskInspector {
    fn draw(&mut self, inspector: Inspector) -> Result<(), JsValue> {
        let (mode, task, version) = inspector.key();
        let key = (mode.to_owned(), task.to_owned(), version.to_owned());
        let document = self
            .root
            .owner_document()
            .ok_or("Missing task inspector document")?;
        let focused = document
            .active_element()
            .filter(|element| self.root.contains(Some(element)));
        let focus_key = focused
            .as_ref()
            .and_then(|element| element.get_attribute("data-focus-key"));
        if self.key.as_ref() != Some(&key) {
            self.resize_observer.disconnect();
            self.root.set_text_content(None);
            self.rows.clear();
            self.key = Some(key);
        }

        let expanded = self
            .rows
            .get("objective")
            .is_some_and(|row| !row.node.has_attribute("data-clamped"));
        let mut previous = std::mem::take(&mut self.rows);
        let mut cursor = self.root.first_element_child();
        let scratch = document.create_element("div")?;
        for (id, markup) in inspector.rows(&self.translator) {
            let prior = previous.remove(&id);
            let row = if let Some(prior) = prior.as_ref().filter(|row| row.markup == markup) {
                Row {
                    markup,
                    node: prior.node.clone(),
                }
            } else {
                scratch.set_inner_html(&markup);
                let node = scratch
                    .first_element_child()
                    .ok_or("Missing task inspector row")?;
                if prior
                    .as_ref()
                    .is_some_and(|old| old.node.has_attribute("open"))
                {
                    node.set_attribute("open", "")?;
                }
                if id == "objective" {
                    if let Some(prior) = &prior {
                        self.resize_observer.unobserve(&prior.node);
                    }
                    if expanded {
                        node.remove_attribute("data-clamped")?;
                    }
                    self.resize_observer.observe(&node);
                }
                Row { markup, node }
            };
            if cursor.as_ref() != Some(&row.node) {
                self.root.insert_before(&row.node, cursor.as_deref())?;
            }
            if let Some(prior) = prior.filter(|prior| prior.node != row.node) {
                prior.node.remove();
            }
            cursor = row.node.next_element_sibling();
            self.rows.insert(id, row);
        }
        for row in previous.into_values() {
            row.node.remove();
        }
        measure_objective(&self.root);
        if let Some(key) = focus_key
            && focused.is_some_and(|element| !element.is_connected())
        {
            let nodes = self.root.query_selector_all("[data-focus-key]")?;
            for index in 0..nodes.length() {
                if let Some(node) = nodes
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlElement>().ok())
                    && node.get_attribute("data-focus-key").as_deref() == Some(&key)
                {
                    let options = FocusOptions::new();
                    options.set_prevent_scroll(true);
                    node.focus_with_options(&options)?;
                    break;
                }
            }
        }
        Ok(())
    }
}

impl Drop for WorkbenchTaskInspector {
    fn drop(&mut self) {
        self.resize_observer.disconnect();
    }
}
