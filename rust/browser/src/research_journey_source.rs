use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::{escape_html as escape, text},
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Function, JSON, encode_uri_component};
use serde::Deserialize;
use serde_json::Value;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, AbortSignal, Element, FocusOptions, HtmlElement, RequestInit, UrlSearchParams,
};

#[derive(Deserialize)]
#[serde(untagged)]
enum Selection {
    Direct { reference: SourceRef },
    Task(TaskSelection),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskSelection {
    run_id: String,
    project_id: Option<String>,
    task: Task,
    observation: Option<Observation>,
}

#[derive(Deserialize)]
struct Task {
    id: String,
    version: String,
    commit: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Observation {
    sequence: u64,
    state_digest: String,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct SourceRef {
    run_id: String,
    project_id: Option<String>,
    task_id: String,
    task_version: String,
    commit: String,
    source_digest: String,
    environment_digest: String,
    file: String,
}

fn endpoint(
    run: &str,
    project: Option<&str>,
    section: &str,
    fields: &[(&str, &str)],
) -> Result<String, JsValue> {
    let params = UrlSearchParams::new()?;
    if let Some(project) = project {
        params.set("project", project);
    }
    for (key, value) in fields {
        params.set(key, value);
    }
    Ok(format!(
        "/api/research/workspace/problem/{}/{section}?{}",
        String::from(encode_uri_component(run)),
        String::from(params.to_string())
    ))
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

struct Reader {
    root: Element,
    english: bool,
    transport: ResearchTransport,
    selection: Selection,
    prose: Rc<Prose>,
    request: RefCell<Option<AbortController>>,
}

impl Reader {
    fn label(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    async fn get(&self, url: String, signal: &AbortSignal) -> Result<Value, JsValue> {
        let options = RequestInit::new();
        options.set_signal(Some(signal));
        let value = self
            .transport
            .request(url, options.unchecked_into())
            .await?;
        let item = field(&value, "item");
        serde_json::from_str(&String::from(JSON::stringify(&item)?))
            .map_err(|error| error.to_string().into())
    }

    async fn locate(
        &self,
        selection: &TaskSelection,
        signal: &AbortSignal,
    ) -> Result<Option<SourceRef>, JsValue> {
        let run = &selection.run_id;
        let project = selection.project_id.as_deref();
        let data;
        let attempt = if let Some(observation) = &selection.observation {
            let sequence = observation.sequence.to_string();
            data = self
                .get(
                    endpoint(
                        run,
                        project,
                        "journey/evolution",
                        &[("at", &sequence), ("atState", &observation.state_digest)],
                    )?,
                    signal,
                )
                .await?;
            Some(&data["selected"]["attempt"]).filter(|attempt| attempt["id"] == *run)
        } else {
            data = self
                .get(endpoint(run, project, "journey", &[])?, signal)
                .await?;
            rows(&data["attempts"])
                .iter()
                .find(|attempt| attempt["id"] == *run)
        };
        let Some(source) = attempt
            .and_then(|attempt| {
                rows(&attempt["tasks"]).iter().find(|item| {
                    let task = &item["task"];
                    task["id"] == selection.task.id
                        && task["version"] == selection.task.version
                        && task["commit"].as_str() == selection.task.commit.as_deref()
                })
            })
            .and_then(|item| item.get("source"))
            .filter(|source| !source.is_null())
        else {
            return Ok(None);
        };
        serde_json::from_value(source.clone())
            .map(Some)
            .map_err(|error| error.to_string().into())
    }

    async fn read(&self, signal: &AbortSignal) -> Result<Option<Value>, JsValue> {
        let located;
        let reference = match &self.selection {
            Selection::Direct { reference } => reference,
            Selection::Task(selection) => {
                located = self.locate(selection, signal).await?;
                let Some(reference) = &located else {
                    return Ok(None);
                };
                if signal.aborted() {
                    return Ok(None);
                }
                self.status(Some(
                    self.label("正在读取所选版本…", "Loading the selected version…"),
                ))?;
                reference
            }
        };
        let value = self
            .get(
                endpoint(
                    &reference.run_id,
                    reference.project_id.as_deref(),
                    "journey/source",
                    &[
                        ("task", &reference.task_id),
                        ("taskVersion", &reference.task_version),
                        ("commit", &reference.commit),
                        ("sourceDigest", &reference.source_digest),
                        ("environmentDigest", &reference.environment_digest),
                        ("file", &reference.file),
                    ],
                )?,
                signal,
            )
            .await?;
        let actual: SourceRef =
            serde_json::from_value(value["ref"].clone()).map_err(|error| error.to_string())?;
        if actual != *reference || value["source"]["file"] != reference.file {
            return Err(self
                .label(
                    "返回的源码与所选版本不符。",
                    "The returned source does not match the selected version.",
                )
                .into());
        }
        Ok(Some(value))
    }

    fn status(&self, message: Option<&str>) -> Result<(), JsValue> {
        let node = element(&self.root, "[role=status]")?;
        node.set_text_content(message);
        node.toggle_attribute_with_force("hidden", message.is_none())?;
        Ok(())
    }

    fn set_error(&self, message: Option<&str>) -> Result<(), JsValue> {
        let alert = element(&self.root, "[role=alert]")?;
        alert.set_text_content(message);
        alert.toggle_attribute_with_force("hidden", message.is_none())?;
        element(&self.root, "[data-journey-retry]")?
            .toggle_attribute_with_force("hidden", message.is_none())?;
        Ok(())
    }

    fn load(self: &Rc<Self>) -> Result<(), JsValue> {
        let controller = AbortController::new()?;
        if let Some(previous) = self.request.replace(Some(controller.clone())) {
            previous.abort();
        }
        self.set_error(None)?;
        self.status(Some(match self.selection {
            Selection::Direct { .. } => {
                self.label("正在读取所选版本…", "Loading the selected version…")
            }
            Selection::Task(_) => self.label("正在定位所选版本…", "Locating the selected version…"),
        }))?;
        let signal = controller.signal();
        let weak = Rc::downgrade(self);
        let transport = self.transport.clone();
        let selection = self.clone();
        spawn_local(async move {
            let result = selection.read(&signal).await;
            drop(selection);
            let Some(reader) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            reader.request.take();
            let _ = match result.and_then(|value| {
                if let Some(value) = value {
                    reader.present(&value)?;
                    Ok(true)
                } else {
                    Ok(false)
                }
            }) {
                Ok(true) => Ok(()),
                Ok(false) => reader.status(Some(reader.label(
                    "这个版本没有可读取的固定源码。",
                    "This version has no readable frozen source.",
                ))),
                Err(error)
                    if transport.is_bound()
                        && matches!(
                            field(&error, "name").as_string().as_deref(),
                            Some("AbortError" | "ResearchSessionChangedError")
                        ) =>
                {
                    reader.load()
                }
                Err(error) => {
                    let _ = reader.status(None);
                    reader.set_error(Some(
                        &field(&error, "message")
                            .as_string()
                            .or_else(|| error.as_string())
                            .unwrap_or_else(|| {
                                reader
                                    .label(
                                        "请求失败，请重试。",
                                        "Request failed. Please try again.",
                                    )
                                    .to_owned()
                            }),
                    ))
                }
            };
        });
        Ok(())
    }

    fn present(&self, value: &Value) -> Result<(), JsValue> {
        self.status(None)?;
        let reference = &value["ref"];
        let source = &value["source"];
        let task = &value["task"];
        let mut html = String::from(r#"<dl class="journey-identity">"#);
        for (label, key) in [
            (self.label("任务版本", "Task version"), "taskVersion"),
            ("Commit", "commit"),
            (self.label("源码摘要", "Source digest"), "sourceDigest"),
            (
                self.label("环境摘要", "Environment digest"),
                "environmentDigest",
            ),
        ] {
            write!(
                html,
                "<dt>{label}</dt><dd><code>{}</code></dd>",
                escape(string(reference, key))
            )
            .unwrap();
        }
        html.push_str("</dl>");
        let premises = rows(&task["premises"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        let parts = [
            ("statement", "", string(task, "statement")),
            (
                "premises",
                self.label("这个版本的前提", "Premises in this version"),
                &premises,
            ),
            (
                "derivation",
                self.label("这个版本的推导", "Derivation in this version"),
                string(task, "derivation"),
            ),
        ];
        for (part, label, body) in parts {
            if !body.is_empty() {
                if label.is_empty() {
                    write!(html, r#"<div data-journey-source-part="{part}"></div>"#).unwrap();
                } else {
                    write!(html, r#"<section><h4>{label}</h4><div data-journey-source-part="{part}"></div></section>"#).unwrap();
                }
            }
        }
        write!(
            html,
            r#"<p>{}</p><pre tabindex="0" aria-label="{}"><code data-journey-source-main></code></pre>"#,
            escape(string(source, "file")),
            self.label("固定版本 Lean 源码", "Frozen Lean source")
        )
        .unwrap();
        let files = rows(&source["dependencySources"]);
        if !files.is_empty() {
            write!(
                html,
                "<details><summary>{}</summary>",
                self.label(
                    "同一快照的依赖文件",
                    "Dependency files from the same snapshot"
                )
            )
            .unwrap();
            for (index, file) in files.iter().enumerate() {
                write!(
                    html,
                    r#"<section><h4>{}</h4><pre tabindex="0"><code data-journey-source-dependency="{index}"></code></pre></section>"#,
                    escape(string(file, "file")),
                )
                .unwrap();
            }
            html.push_str("</details>");
        }
        let content = element(&self.root, "[data-journey-source-content]")?;
        content.set_inner_html(&html);
        element(&content, "[data-journey-source-main]")?
            .set_text_content(Some(string(source, "source")));
        for (index, file) in files.iter().enumerate() {
            element(
                &content,
                &format!("[data-journey-source-dependency='{index}']"),
            )?
            .set_text_content(Some(string(file, "source")));
        }
        for (part, _, body) in parts {
            if !body.is_empty() {
                self.prose.render_route(
                    &element(&content, &format!("[data-journey-source-part={part}]"))?,
                    body,
                    true,
                )?;
            }
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchJourneySourceReader {
    reader: Rc<Reader>,
    return_focus: Option<HtmlElement>,
    _click: Listener,
}

#[wasm_bindgen]
impl ResearchJourneySourceReader {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        selection: &str,
        close: Function,
    ) -> Result<Self, JsValue> {
        let selection = serde_json::from_str(selection).map_err(|error| error.to_string())?;
        let document = root.owner_document().ok_or("Missing source document")?;
        let window = document.default_view().ok_or("Missing source window")?;
        let prose = Prose::workbench(window, document.clone())?;
        let return_focus = document
            .active_element()
            .and_then(|node| node.dyn_into().ok());
        let reader = Rc::new(Reader {
            root,
            english,
            transport: transport.clone(),
            selection,
            prose,
            request: RefCell::default(),
        });
        reader.root.set_class_name("journey-source-reader");
        reader
            .root
            .set_attribute("data-journey-source-reader", "")?;
        reader.root.set_inner_html(&format!(
            r#"<header><h3 tabindex="-1">{}</h3><button class="button" type="button" data-journey-close>{}</button></header>
            <p class="research-error" role="alert" hidden></p><button type="button" class="button" data-journey-retry hidden>{}</button>
            <p role="status" hidden></p><div data-journey-source-content></div>"#,
            reader.label("固定版本源码", "Frozen source version"),
            reader.label("关闭源码", "Close source"),
            reader.label("重新读取", "Try again"),
        ));
        focus(&element(&reader.root, "h3")?.dyn_into()?);
        let weak = Rc::downgrade(&reader);
        let click = Listener::new(reader.root.clone().into(), "click", move |event| {
            let Some(button) = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| {
                    target
                        .closest("[data-journey-close], [data-journey-retry]")
                        .ok()
                        .flatten()
                })
            else {
                return;
            };
            if button.has_attribute("data-journey-close") {
                let _ = close.call0(&JsValue::UNDEFINED);
            } else if let Some(reader) = weak.upgrade() {
                let _ = reader.load();
            }
        })?;
        reader.load()?;
        Ok(Self {
            reader,
            return_focus,
            _click: click,
        })
    }
}

fn focus(node: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = node.focus_with_options(&options);
}

impl Drop for ResearchJourneySourceReader {
    fn drop(&mut self) {
        if let Some(request) = self.reader.request.take() {
            request.abort();
        }
        if let Some(trigger) = self
            .return_focus
            .as_ref()
            .filter(|node| node.is_connected())
        {
            focus(trigger);
        }
    }
}
