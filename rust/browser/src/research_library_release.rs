use crate::{
    browser::Listener,
    browser_prose::Prose,
    markup_text::{escape_html as escape, text},
    research_chrome::workbench_context,
    research_page::element,
    research_problem_routes::{array, string},
    research_transport::ResearchTransport,
    workbench_messages::localize,
};
use js_sys::{JSON, Reflect, encode_uri_component};
use serde_json::Value;
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{AbortController, Element, HtmlDetailsElement, RequestInit, UrlSearchParams};

fn decode(value: &JsValue) -> Result<Value, JsValue> {
    serde_json::from_str(&String::from(JSON::stringify(value)?))
        .map_err(|cause| js_sys::Error::new(&cause.to_string()).into())
}

fn encode(value: &str) -> String {
    String::from(encode_uri_component(value))
}

fn fact(markup: &mut String, label: &str, escaped_value: &str) {
    write!(
        markup,
        "<div><dt>{label}</dt><dd>{escaped_value}</dd></div>"
    )
    .unwrap();
}

fn tags<'a>(markup: &mut String, tags: impl IntoIterator<Item = &'a str>) {
    markup.push_str(r#"<div class="research-chips">"#);
    for tag in tags {
        write!(
            markup,
            r#"<span class="research-chip">{}</span>"#,
            escape(tag)
        )
        .unwrap();
    }
    markup.push_str("</div>");
}

#[derive(Default)]
struct Markup<'a> {
    html: String,
    prose: Vec<&'a str>,
}

impl<'a> Markup<'a> {
    fn prose(&mut self, value: &'a Value) {
        let index = self.prose.len();
        self.prose.push(string(value));
        write!(
            self.html,
            r#"<div data-release-prose="{index}" style="display:contents"></div>"#,
        )
        .unwrap();
    }

    fn mount(self, root: &Element, prose: &Rc<Prose>) -> Result<(), JsValue> {
        root.set_inner_html(&self.html);
        for (index, value) in self.prose.into_iter().enumerate() {
            let host = element(root, &format!(r#"[data-release-prose="{index}"]"#))?;
            prose.render_route(&host, value, true)?;
        }
        Ok(())
    }
}

pub(crate) fn render_library_preview(
    root: &Element,
    prose: &Rc<Prose>,
    english: bool,
    item: &JsValue,
) -> Result<(), JsValue> {
    let preview = decode(item)?;
    let label = |zh, en| text(english, zh, en);
    let mut markup = Markup::default();
    write!(
        markup.html,
        r#"<section class="research-draft-preview" aria-label="{}"><h3>{}</h3>"#,
        label("发布内容预览", "Release preview"),
        escape(string(&preview["name"])),
    )
    .unwrap();
    let math = &preview["mathematics"];
    if math.is_object() {
        write!(
            markup.html,
            r#"<p class="research-status">{}{}</p>"#,
            label("证明环境：", "Environment: "),
            escape(string(&math["environment"])),
        )
        .unwrap();
        let usage = &preview["mathematicsUsage"];
        math_usage(&mut markup, english, usage);
        let examples = array(&usage["examples"]);
        if !examples.is_empty() {
            write!(
                markup.html,
                r#"<section data-math-examples-preview><h3>{}</h3>"#,
                label(
                    "调用示例 · 发布时检查",
                    "Invocation examples · checked on publication"
                ),
            )
            .unwrap();
            for example in examples {
                write!(
                    markup.html,
                    r#"<details open><summary>{}</summary><p><code>{}</code></p><pre class="research-block-code">{}</pre>"#,
                    escape(string(&example["title"])),
                    escape(string(&example["declaration"])),
                    escape(string(&example["type"])),
                )
                .unwrap();
                if !string(&example["argumentNotes"]).is_empty() {
                    markup.prose(&example["argumentNotes"]);
                }
                write!(
                    markup.html,
                    r#"<pre class="research-block-code">{}</pre></details>"#,
                    escape(string(&example["proof"])),
                )
                .unwrap();
            }
            markup.html.push_str("</section>");
        }
        for declaration in array(&math["declarations"]) {
            write!(
                markup.html,
                r#"<div><h3>{}</h3><pre class="research-block-code">{}</pre></div>"#,
                escape(string(&declaration["name"])),
                escape(string(&declaration["type"])),
            )
            .unwrap();
        }
        for module in array(&math["pack"]["modules"]) {
            write!(
                markup.html,
                r#"<details open><summary>{}</summary><pre class="research-block-code">{}</pre></details>"#,
                escape(string(&module["file"])),
                escape(string(&module["source"])),
            )
            .unwrap();
        }
        let receipts = array(&math["sourceReceiptRefs"]);
        if !receipts.is_empty() {
            write!(
                markup.html,
                "<h3>{}</h3>",
                label("来源检查回执", "Source check receipts"),
            )
            .unwrap();
            tags(&mut markup.html, receipts.iter().map(string));
        }
        write!(
            markup.html,
            r#"<p class="research-field-note">{}</p>"#,
            label(
                "以上包含打包的依赖源码；发布时会进行独立检查。",
                "This preview includes packaged dependencies. Publishing runs independent checks.",
            ),
        )
        .unwrap();
    } else if let Some(content) = preview.get("content") {
        write!(
            markup.html,
            r#"<pre class="research-block-code">{}</pre>"#,
            escape(&serde_json::to_string_pretty(content).expect("valid preview JSON")),
        )
        .unwrap();
    }
    markup.html.push_str("</section>");
    markup.mount(root, prose)
}

fn math_usage<'a>(markup: &mut Markup<'a>, english: bool, usage: &'a Value) {
    if string(&usage["conditions"]).is_empty() && string(&usage["result"]).is_empty() {
        return;
    }
    markup
        .html
        .push_str(r#"<section class="research-math-usage" data-math-usage>"#);
    for (key, heading) in [
        ("conditions", text(english, "适用条件", "When this applies")),
        (
            "result",
            text(english, "能够得到什么", "What this establishes"),
        ),
    ] {
        if !string(&usage[key]).is_empty() {
            write!(markup.html, "<h3>{heading}</h3>").unwrap();
            markup.prose(&usage[key]);
        }
    }
    markup.html.push_str("</section>");
}

struct Panel {
    root: Element,
    search: UrlSearchParams,
    english: bool,
    prose: Rc<Prose>,
    transport: ResearchTransport,
    endpoint: String,
    release: Value,
    source_read: RefCell<Option<AbortController>>,
    uses_read: RefCell<Option<AbortController>>,
}

#[derive(Clone, Copy)]
enum Resource {
    Source,
    Uses,
}

impl Panel {
    fn label(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn render(&self) -> Result<(), JsValue> {
        let mut markup = Markup::default();
        let math = &self.release["mathematics"];
        let content = &self.release["content"];
        if self.release["type"] == "mathematics" && math.is_object() {
            self.mathematics(&mut markup, math);
        } else if content.get("instructions").is_some() {
            self.skill(&mut markup, content)?;
        } else if content.get("modulePlan").is_some() {
            self.agent(&mut markup, content)?;
        } else {
            write!(
                markup.html,
                r#"<p class="research-empty">{}</p>"#,
                self.label(
                    "此版本尚无可展示的检查产物。",
                    "No check artifacts to display for this version."
                ),
            )
            .unwrap();
        }
        markup.mount(&self.root, &self.prose)
    }

    fn mathematics<'a>(&self, markup: &mut Markup<'a>, math: &'a Value) {
        math_usage(markup, self.english, &math["usage"]);
        let html = &mut markup.html;
        if math["source"]["kind"] == "run" {
            html.push_str(r#"<div data-release-source style="display:contents">"#);
            self.source(html, &Value::Null);
            html.push_str(
                r#"</div><div data-release-source-error style="display:contents"></div>"#,
            );
        }
        write!(
            html,
            "<h3>{}</h3>",
            self.label("数学声明", "Mathematical declarations")
        )
        .unwrap();
        for declaration in array(&math["declarations"]) {
            write!(
                html,
                r#"<article class="research-event"><span class="research-item-title">{}</span><pre class="research-block-code">{}</pre><span class="research-item-meta">{}</span></article>"#,
                escape(string(&declaration["name"])),
                escape(string(&declaration["type"])),
                escape(string(&declaration["file"])),
            )
            .unwrap();
        }
        html.push_str(r#"<dl class="research-facts">"#);
        for (key, label) in [
            ("environment", self.label("环境", "Environment")),
            (
                "environmentDigest",
                self.label("环境摘要", "Environment digest"),
            ),
            ("packDigest", self.label("库摘要", "Pack digest")),
        ] {
            fact(html, label, &escape(string(&math[key])));
        }
        html.push_str("</dl>");
        let receipts = array(&math["sourceReceiptRefs"]);
        if !receipts.is_empty() {
            write!(
                html,
                "<h3>{}</h3>",
                self.label("来源检查回执", "Source check receipts")
            )
            .unwrap();
            tags(html, receipts.iter().map(string));
        }
        write!(
            html,
            r#"<h3>{}</h3><div class="research-actions">"#,
            self.label("检查证据", "Check evidence")
        )
        .unwrap();
        for receipt in array(&math["receiptRefs"]).iter().map(string) {
            write!(
                html,
                r#"<a class="research-inline-link" href="{}/checks/{}" target="_blank" rel="noopener noreferrer">{}</a>"#,
                escape(&self.endpoint), escape(&encode(receipt)), escape(receipt),
            )
            .unwrap();
        }
        write!(
            html,
            "</div><details><summary>{}</summary>",
            self.label("查看完整源码与来源", "View complete source and provenance"),
        )
        .unwrap();
        for module in array(&math["pack"]["modules"]) {
            write!(
                html,
                r#"<div><h3>{}</h3><pre class="research-block-code">{}</pre><pre class="research-block-code">{}</pre></div>"#,
                escape(string(&module["file"])),
                escape(string(&module["source"])),
                escape(&serde_json::to_string_pretty(&module["origin"]).unwrap()),
            )
            .unwrap();
        }
        write!(
            html,
            r#"</details><p class="research-field-note">{}</p><details data-release-uses><summary>{}</summary><div data-release-uses-result style="display:contents"></div></details>"#,
            self.label("此版本已通过发布检查。在新题目中使用时会重新检查；完整原题仍需独立验收。",
                       "This version passed publication checks. Reuse checks it again; the complete new problem still requires independent acceptance."),
            self.label("查看已检查的实际引用", "View checked uses"),
        )
        .unwrap();
    }

    fn source(&self, html: &mut String, provenance: &Value) {
        let source = &self.release["mathematics"]["source"];
        let scope = match string(&source["scope"]) {
            "original-proof" => self.label("完整原题的最终验收证明。", "The final accepted proof of the original problem."),
            "checked-task" => self.label("这个任务版本的已检查成果。完整原题的验收状态另行记录。", "The checked result of this task version. Original-problem acceptance is recorded separately."),
            _ => self.label("发布时固定的运行源码。检查记录见下方。", "The source fixed at publication. Check records appear below."),
        };
        let scope_attr = source["scope"].as_str().map_or_else(String::new, |scope| {
            format!(r#" data-library-prefill="{}""#, escape(scope))
        });
        write!(html, r#"<section{scope_attr} class="research-source-evidence"><p class="research-status">{scope}</p><dl class="research-facts">"#).unwrap();
        let kind = string(&provenance["kind"]);
        let run = if let Some(href) = provenance["href"].as_str() {
            let label = match kind {
                "public-result" => self.label("查看公开的原题证明", "View the public proof"),
                "project" => self.label("在项目中核对来源", "Review the source in its project"),
                _ => self.label("核对自己的来源研究", "Review my source research"),
            };
            format!(
                r#"<a data-library-source-link href="{}">{label}</a>"#,
                escape(href)
            )
        } else {
            format!("<code>{}</code>", escape(string(&source["runId"])))
        };
        fact(html, self.label("来源运行", "Source run"), &run);
        for (key, label) in [
            ("taskId", self.label("任务", "Task")),
            ("taskVersion", self.label("任务版本", "Task version")),
            ("commit", self.label("源码提交", "Source commit")),
        ] {
            let value = string(&source[key]);
            if !value.is_empty() {
                fact(html, label, &escape(value));
            }
        }
        html.push_str("</dl>");
        if kind == "published" {
            write!(
                html, "<p data-library-source-private>{}</p>",
                self.label("原运行未向你开放。你仍可核对下方已发布的固定源码、声明与检查记录。",
                           "The original run is not available to you. Its published source, declarations and check records remain available below."),
            )
            .unwrap();
        }
        html.push_str("</section>");
    }

    fn skill<'a>(&self, markup: &mut Markup<'a>, skill: &'a Value) -> Result<(), JsValue> {
        write!(
            markup.html,
            r#"<h3>{}</h3><div class="research-description">"#,
            self.label("适用情境与要求", "When to use and instructions")
        )
        .unwrap();
        markup.prose(&skill["instructions"]);
        write!(
            markup.html,
            "</div><h3>{}</h3>",
            self.label("执行步骤", "Steps")
        )
        .unwrap();
        let steps = array(&skill["steps"]);
        if steps.is_empty() {
            write!(
                markup.html,
                r#"<p class="research-empty">{}</p>"#,
                self.label("未单列执行步骤。", "No separate steps listed.")
            )
            .unwrap();
        } else {
            markup.html.push_str("<ol>");
            for step in steps {
                markup.html.push_str("<li>");
                markup.prose(step);
                markup.html.push_str("</li>");
            }
            markup.html.push_str("</ol>");
        }
        markup.html.push_str(r#"<div class="research-split">"#);
        for (key, label) in [
            ("inputs", self.label("输入", "Inputs")),
            ("outputs", self.label("产物", "Outputs")),
        ] {
            write!(markup.html, "<div><h3>{label}</h3>").unwrap();
            tags(&mut markup.html, array(&skill[key]).iter().map(string));
            markup.html.push_str("</div>");
        }
        write!(
            markup.html,
            "</div><h3>{}</h3>",
            self.label("适用组件与角色", "Components and roles")
        )
        .unwrap();
        tags(
            &mut markup.html,
            array(&skill["slots"])
                .iter()
                .chain(array(&skill["roles"]))
                .chain([&skill["mode"]])
                .map(string),
        );
        self.dependencies(&mut markup.html, array(&self.release["dependencies"]))?;
        let examples = array(&skill["examples"]);
        if !examples.is_empty() {
            write!(markup.html, "<h3>{}</h3>", self.label("示例", "Examples")).unwrap();
            for example in examples {
                markup
                    .html
                    .push_str(r#"<div class="research-description">"#);
                markup.prose(example);
                markup.html.push_str("</div>");
            }
        }
        Ok(())
    }

    fn agent<'a>(&self, markup: &mut Markup<'a>, agent: &'a Value) -> Result<(), JsValue> {
        let plan = &agent["modulePlan"];
        let default = self.label("沿用工作台", "Workbench default");
        let model = ["providerId", "model", "effort"]
            .into_iter()
            .map(|key| string(&agent[key]))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        write!(
            markup.html,
            r#"<h3>{}</h3><dl class="research-facts">"#,
            self.label("研究配置", "Research configuration")
        )
        .unwrap();
        for (label, value) in [
            (
                self.label("环境", "Environment"),
                agent["environment"].as_str().unwrap_or(default).to_owned(),
            ),
            (
                self.label("模型要求", "Model requirements"),
                if model.is_empty() {
                    self.label("沿用工作台设置", "Workbench settings").into()
                } else {
                    model
                },
            ),
            (
                self.label("Agent 数量", "Workers"),
                agent["workers"]
                    .as_u64()
                    .map_or_else(|| default.into(), |value| value.to_string()),
            ),
            (
                self.label("调度 / 上下文", "Scheduling / context"),
                format!(
                    "{} / {}",
                    string(&plan["scheduler"]),
                    string(&plan["context"])
                ),
            ),
        ] {
            fact(&mut markup.html, label, &escape(&value));
        }
        markup.html.push_str("</dl>");
        for module in array(&plan["custom"]) {
            write!(
                markup.html,
                r#"<article class="research-event"><span class="research-item-title">{}</span><div class="research-item-meta"><span>{} · {}</span><span>{}</span></div><div class="research-description">"#,
                escape(string(&module["name"])),
                escape(string(&module["slot"])),
                escape(string(&module["mode"])),
                if module["enabled"] == true { self.label("已启用", "Enabled") } else { self.label("已停用", "Disabled") },
            )
            .unwrap();
            markup.prose(&module["instructions"]);
            markup.html.push_str("</div></article>");
        }
        self.dependencies(
            &mut markup.html,
            array(&agent["skills"])
                .iter()
                .chain(array(&agent["libraries"])),
        )
    }

    fn dependencies<'a>(
        &self,
        html: &mut String,
        refs: impl IntoIterator<Item = &'a Value>,
    ) -> Result<(), JsValue> {
        write!(
            html,
            "<h3>{}</h3>",
            self.label("固定依赖", "Fixed dependencies")
        )
        .unwrap();
        let mut refs = refs.into_iter().peekable();
        if refs.peek().is_none() {
            write!(
                html,
                r#"<p class="research-status">{}</p>"#,
                self.label("无额外发布依赖。", "No additional release dependencies.")
            )
            .unwrap();
            return Ok(());
        }
        html.push_str(r#"<ul class="research-list">"#);
        for reference in refs {
            let asset = string(&reference["assetId"]);
            let version = string(&reference["version"]);
            let query = UrlSearchParams::new()?;
            query.set("entry", asset);
            if !version.is_empty() {
                query.set("version", version);
            }
            for name in [
                "run",
                "project",
                "task",
                "taskVersion",
                "commit",
                "lang",
                "q",
                "type",
                "area",
                "author",
                "environment",
                "mine",
                "offset",
                "workbenchChat",
                "workbenchRun",
                "workbenchEdit",
            ] {
                if let Some(value) = self.search.get(name) {
                    query.set(name, &value);
                }
            }
            query.set("collection", "shared");
            write!(
                html,
                r#"<li><a class="research-list-item" href="library.html?{}"><span class="research-item-title">{}@{}</span>"#,
                escape(&String::from(query.to_string())), escape(asset), escape(version),
            )
            .unwrap();
            let digest = string(&reference["digest"]);
            if !digest.is_empty() {
                write!(
                    html,
                    r#"<span class="research-item-meta">{}</span>"#,
                    escape(digest)
                )
                .unwrap();
            }
            html.push_str("</a></li>");
        }
        html.push_str("</ul>");
        Ok(())
    }

    fn uses(&self, items: &[Value]) -> Result<String, JsValue> {
        let mut html = String::new();
        if items.is_empty() {
            write!(
                html,
                r#"<p class="research-empty">{}</p>"#,
                self.label(
                    "当前可见范围内尚无通过检查的实际引用记录。",
                    "No checked uses within your visible research yet."
                )
            )
            .unwrap();
        }
        for usage in items {
            let original = usage["scope"] == "original-proof";
            let version: String = string(&usage[if original { "commit" } else { "taskVersion" }])
                .chars()
                .take(12)
                .collect();
            let run = string(&usage["runId"]);
            let project = string(&usage["projectId"]);
            let task = string(&usage["taskId"]);
            let name = usage["theorem"]
                .as_str()
                .unwrap_or(if original { "" } else { task });
            let href = if project.is_empty() {
                format!("./?run={}", encode(run))
            } else {
                let query = UrlSearchParams::new()?;
                query.set("id", project);
                if !run.is_empty() {
                    query.set("run", run);
                }
                for (name, value) in ["workbenchChat", "workbenchRun", "workbenchEdit"]
                    .into_iter()
                    .zip(workbench_context(&self.search))
                {
                    if let Some(value) = value {
                        query.set(name, &value);
                    }
                }
                if !original {
                    query.set("task", task);
                }
                format!("theorems.html?{}", String::from(query.to_string()))
            };
            write!(html, r#"<article class="research-event"><a href="{}">{} · {}</a><p class="research-status">"#, escape(&href), escape(name), escape(&version)).unwrap();
            if original {
                html.push_str(self.label(
                    "原题已通过独立验收",
                    "Original problem independently verified",
                ));
            } else {
                let status = string(&usage["proofStatus"]);
                let label = match status {
                    "failed" => self.label("失败", "Failed").into(),
                    "pending" => self.label("待判断", "Pending").into(),
                    "not-started" => self.label("尚未执行", "Not started").into(),
                    _ => localize(self.english, status),
                };
                write!(
                    html,
                    r#"{}<span class="research-state" data-state="{}">{}</span>"#,
                    self.label("该任务的证明状态：", "Task proof status: "),
                    escape(status),
                    escape(&label),
                )
                .unwrap();
            }
            html.push_str("</p>");
            let references = array(&usage["references"]);
            if !references.is_empty() {
                tags(
                    &mut html,
                    references
                        .iter()
                        .map(|reference| string(&reference["name"])),
                );
            }
            tags(&mut html, array(&usage["checkRefs"]).iter().map(string));
            html.push_str("</article>");
        }
        Ok(html)
    }

    fn controller(&self, resource: Resource) -> &RefCell<Option<AbortController>> {
        match resource {
            Resource::Source => &self.source_read,
            Resource::Uses => &self.uses_read,
        }
    }

    fn cancel(&self, resource: Resource) {
        if let Some(controller) = self.controller(resource).take() {
            controller.abort();
        }
    }

    fn read(self: &Rc<Self>, resource: Resource) -> Result<(), JsValue> {
        self.cancel(resource);
        let (suffix, selector) = match resource {
            Resource::Source => ("source", "[data-release-source-error]"),
            Resource::Uses => ("uses", "[data-release-uses-result]"),
        };
        let result = element(&self.root, selector)?;
        let url = format!("{}/{suffix}", self.endpoint);
        let controller = AbortController::new()?;
        let signal = controller.signal();
        self.controller(resource).replace(Some(controller));
        let transport = self.transport.clone();
        let panel = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let data = loop {
                match transport
                    .request(url.clone(), options.clone().unchecked_into())
                    .await
                {
                    Err(error)
                        if !signal.aborted()
                            && transport.is_bound()
                            && matches!(
                                error_field(&error, "name").as_string().as_deref(),
                                Some("AbortError" | "ResearchSessionChangedError")
                            ) =>
                    {
                        continue;
                    }
                    value => break value.and_then(|value| decode(&value)),
                }
            };
            let Some(panel) = panel.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            panel.controller(resource).take();
            if let Err(cause) = panel.show_response(resource, &result, data) {
                web_sys::console::error_1(&cause);
            }
        });
        Ok(())
    }

    fn show_response(
        &self,
        resource: Resource,
        result: &Element,
        data: Result<Value, JsValue>,
    ) -> Result<(), JsValue> {
        match data {
            Ok(value) => match resource {
                Resource::Source => {
                    let mut html = String::new();
                    self.source(&mut html, &value["item"]);
                    element(&self.root, "[data-release-source]")?.set_inner_html(&html);
                    result.set_text_content(None);
                }
                Resource::Uses => result.set_inner_html(&self.uses(array(&value["items"]))?),
            },
            Err(error) => {
                if matches!(resource, Resource::Source)
                    && matches!(
                        error_field(&error, "status").as_f64(),
                        Some(401.0 | 403.0 | 404.0)
                    )
                {
                    let mut html = String::new();
                    self.source(&mut html, &Value::Null);
                    element(&self.root, "[data-release-source]")?.set_inner_html(&html);
                }
                let message = error_field(&error, "message")
                    .as_string()
                    .or_else(|| error.as_string())
                    .unwrap_or_else(|| {
                        self.label("无法读取研究记录。", "Research record could not be read.")
                            .into()
                    });
                let mut html = format!(
                    r#"<p class="research-error" role="alert">{}</p>"#,
                    escape(&message)
                );
                if matches!(resource, Resource::Source) {
                    write!(
                        html,
                        r#"<button class="text-button" type="button" data-release-source-retry>{}</button>"#,
                        self.label("重新核对来源访问权限", "Recheck source access"),
                    )
                    .unwrap();
                }
                result.set_inner_html(&html);
            }
        }
        Ok(())
    }
}

fn error_field(error: &JsValue, field: &str) -> JsValue {
    Reflect::get(error, &field.into()).unwrap_or(JsValue::UNDEFINED)
}

#[wasm_bindgen]
pub struct ResearchLibraryRelease {
    panel: Rc<Panel>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchLibraryRelease {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        release: JsValue,
    ) -> Result<Self, JsValue> {
        let release = decode(&release)?;
        let window = web_sys::window().ok_or("Missing browser window")?;
        let document = window.document().ok_or("Missing browser document")?;
        let search = UrlSearchParams::new_with_str(&window.location().search()?)?;
        let panel = Rc::new(Panel {
            root,
            search,
            english,
            prose: Prose::workbench(window, document)?,
            transport: transport.clone(),
            endpoint: format!(
                "/api/research/library/{}/releases/{}",
                encode(string(&release["assetId"])),
                encode(string(&release["version"]))
            ),
            release,
            source_read: RefCell::default(),
            uses_read: RefCell::default(),
        });
        panel.render()?;
        let mut listeners = Vec::new();
        if panel
            .root
            .query_selector("[data-release-source]")?
            .is_some()
        {
            let view = panel.clone();
            listeners.push(Listener::new(
                panel.root.clone().into(),
                "click",
                move |event| {
                    if event
                        .target()
                        .and_then(|target| target.dyn_into::<Element>().ok())
                        .is_some_and(|target| target.has_attribute("data-release-source-retry"))
                        && let Err(cause) = view.read(Resource::Source)
                    {
                        web_sys::console::error_1(&cause);
                    }
                },
            )?);
            panel.read(Resource::Source)?;
        }
        if let Some(details) = panel.root.query_selector("[data-release-uses]")? {
            let details: HtmlDetailsElement = details.unchecked_into();
            let view = panel.clone();
            listeners.push(Listener::new(
                details.clone().into(),
                "toggle",
                move |_| {
                    let result = if details.open() {
                        view.read(Resource::Uses)
                    } else {
                        view.cancel(Resource::Uses);
                        element(&details, "[data-release-uses-result]")
                            .map(|result| result.set_text_content(None))
                    };
                    if let Err(cause) = result {
                        web_sys::console::error_1(&cause);
                    }
                },
            )?);
        }
        Ok(Self {
            panel,
            _listeners: listeners,
        })
    }
}

impl Drop for ResearchLibraryRelease {
    fn drop(&mut self) {
        self.panel.cancel(Resource::Source);
        self.panel.cancel(Resource::Uses);
        self.panel.prose.clear_pending();
        self.panel.root.set_text_content(None);
    }
}
