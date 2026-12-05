use crate::{
    browser::Listener,
    markup_text::{escape_html as esc, text},
    research_library_publication::{asset_endpoint, error_text, http_status, notice, send},
    research_mutation::ResearchMutation,
    research_page::{element, field},
    research_transport::ResearchTransport,
};
use js_sys::{Function, JSON, Object};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlOptionElement,
    HtmlSelectElement, HtmlTextAreaElement, RequestInit, UrlSearchParams, Window,
};

const LIBRARY: &str = "/api/research/library";
const MAX_EXAMPLES: u32 = 6;

fn get<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    items(value).filter_map(Value::as_str)
}

fn entries(raw: &str) -> Vec<&str> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect()
}

fn control_value(root: &Element, name: &str) -> String {
    let control = element(root, &format!("[name='{name}']")).expect("library draft control");
    if let Some(input) = control.dyn_ref::<HtmlInputElement>() {
        input.value()
    } else if let Some(select) = control.dyn_ref::<HtmlSelectElement>() {
        select.value()
    } else {
        control.unchecked_into::<HtmlTextAreaElement>().value()
    }
}

fn set_value(root: &Element, name: &str, value: &str) -> Result<(), JsValue> {
    let control = element(root, &format!("[name='{name}']"))?;
    if let Some(input) = control.dyn_ref::<HtmlInputElement>() {
        input.set_value(value);
    } else if let Some(select) = control.dyn_ref::<HtmlSelectElement>() {
        select.set_value(value);
    } else {
        control.dyn_into::<HtmlTextAreaElement>()?.set_value(value);
    }
    Ok(())
}

fn add_option(select: &HtmlSelectElement, value: &str, label: &str) -> Result<(), JsValue> {
    let option: HtmlOptionElement = select
        .owner_document()
        .expect("library form document")
        .create_element("option")?
        .dyn_into()?;
    option.set_value(value);
    option.set_text(label);
    select.append_child(&option)?;
    Ok(())
}

fn facts(label: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!("<div><dt>{label}</dt><dd>{}</dd></div>", esc(value))
    }
}

fn frozen_source(en: bool, source: &Value, prefill: &Value) -> Result<String, JsValue> {
    let t = |zh, english| text(en, zh, english);
    let run = get(source, "runId");
    let scope = get(source, "scope");
    let description = if scope == "original-proof" {
        t(
            "完整原题的最终验收证明。",
            "The final accepted proof of the original problem.",
        )
    } else {
        t(
            "这个任务版本的已检查成果。",
            "The checked result of this task version.",
        )
    };
    let query = UrlSearchParams::new()?;
    query.set("run", run);
    let task = get(source, "taskId");
    query.set("view", if task.is_empty() { "source" } else { "route" });
    if !task.is_empty() {
        for (name, key) in [
            ("task", "taskId"),
            ("taskVersion", "taskVersion"),
            ("commit", "commit"),
        ] {
            query.set(name, get(source, key));
        }
    }
    let mut details = String::new();
    for (label, key) in [
        (t("任务", "Task"), "taskId"),
        (t("任务版本", "Task version"), "taskVersion"),
        (t("源码提交", "Source commit"), "commit"),
        (t("证明摘要", "Proof digest"), "proofDigest"),
    ] {
        details.push_str(&facts(label, get(source, key)));
    }
    let evidence = &prefill["evidence"];
    details.push_str(&facts(
        t("证明环境", "Proof environment"),
        get(prefill, "environment"),
    ));
    details.push_str(&facts(t("源码文件", "Source file"), get(evidence, "file")));
    let receipts = if evidence.is_object() {
        let mut declarations = String::new();
        for item in items(&evidence["declarations"]) {
            declarations.push_str(&format!(
                "<h4>{}</h4><pre class=research-block-code>{}</pre>",
                esc(get(item, "name")),
                esc(get(item, "type")),
            ));
        }
        let mut records = String::new();
        for (label, key) in [
            (t("源码摘要", "Source digest"), "sourceDigest"),
            (
                t("来源运行环境摘要", "Source runtime environment digest"),
                "environmentDigest",
            ),
            (
                t("Lean 依赖摘要", "Lean dependency digest"),
                "dependencyDigest",
            ),
        ] {
            records.push_str(&facts(label, get(evidence, key)));
        }
        records.push_str(&facts(
            t("检查回执", "Check receipts"),
            &strings(&evidence["checkRefs"])
                .collect::<Vec<_>>()
                .join("\n"),
        ));
        format!(
            "<details><summary>{}</summary>{declarations}<dl class=research-facts>{records}</dl></details>",
            t(
                "查看声明与来源回执",
                "View declarations and source receipts"
            )
        )
    } else {
        String::new()
    };
    let origin = if prefill.is_object() {
        format!(
            r#"<a data-library-source-link href="./?{}">{}</a>"#,
            esc(&String::from(query.to_string())),
            t("核对自己的来源研究", "Review my source research")
        )
    } else {
        format!("<code>{}</code>", esc(run))
    };
    Ok(format!(
        r#"<section data-library-prefill="{}" class=research-source-evidence><p class=research-status>{description}</p>
        <dl class=research-facts><div><dt>{}</dt><dd>{origin}</dd></div>{details}</dl>{receipts}</section>"#,
        esc(scope),
        t("来源运行", "Source run"),
    ))
}

struct Editor {
    root: Element,
    english: bool,
    transport: ResearchTransport,
    lifetime: AbortController,
    completion: Function,
    busy_changed: Function,
    prefill_url: Option<String>,
    revision: Cell<Option<u32>>,
    saved_id: RefCell<Option<String>>,
    fixed_source: RefCell<Option<Value>>,
    declarations: RefCell<Vec<String>>,
    disabled: Cell<bool>,
    sending: Cell<bool>,
    mutation: RefCell<ResearchMutation>,
    loaded_sources: Cell<[bool; 2]>,
    search_version: Cell<u32>,
}

impl Editor {
    fn t(&self, zh: &'static str, en: &'static str) -> &'static str {
        text(self.english, zh, en)
    }

    fn message(&self, selector: &str, message: Option<&str>) {
        if let Ok(node) = element(&self.root, selector) {
            notice(&node.unchecked_into(), message);
        }
    }

    fn error(&self, selector: &str, error: &JsValue) {
        self.message(selector, Some(&error_text(self.english, error)));
    }

    fn loading_prefill(self: &Rc<Self>) -> Result<(), JsValue> {
        let Some(url) = self.prefill_url.clone() else {
            return Ok(());
        };
        self.root.set_inner_html(&format!(
            "<p class=research-status role=status>{}</p>",
            self.t(
                "正在读取这份证明的来源与检查记录…",
                "Loading this proof’s source and check records…"
            )
        ));
        self.read(url, |view, response| {
            if let Err(error) = response.and_then(|result| view.render(&Value::Null, &result["item"])) {
                let from = UrlSearchParams::new_with_str(view.prefill_url.as_deref().unwrap_or_default()
                    .split_once('?').map_or("", |(_, query)| query)).ok();
                let back = UrlSearchParams::new().expect("empty query");
                if let Some(run) = from.and_then(|params| params.get("run")) {
                    back.set("run", &run);
                }
                view.root.set_inner_html(&format!(
                    r#"<p class=research-error role=alert data-source-read-error></p>
                    <div class=research-actions><button type=button class=button data-retry-prefill>{}</button>
                    <a class=text-button href="./?{}">{}</a></div>"#,
                    view.t("重新读取成果来源", "Retry loading source"),
                    esc(&String::from(back.to_string())),
                    view.t("返回研究结果", "Return to research result"),
                ));
                view.error("[data-source-read-error]", &error);
            }
        });
        Ok(())
    }

    fn read(
        self: &Rc<Self>,
        url: String,
        completed: impl FnOnce(&Rc<Self>, Result<Value, JsValue>) + 'static,
    ) {
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let options = RequestInit::new();
            options.set_signal(Some(&signal));
            let response = transport
                .request(url, options.unchecked_into())
                .await
                .and_then(|result| {
                    serde_json::from_str(&String::from(JSON::stringify(&result)?))
                        .map_err(|error| js_sys::Error::new(&error.to_string()).into())
                });
            if let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) {
                completed(&view, response);
            }
        });
    }

    fn render(self: &Rc<Self>, asset: &Value, prefill: &Value) -> Result<(), JsValue> {
        let t = |zh, en| self.t(zh, en);
        let content = asset
            .get("draft")
            .or_else(|| asset["release"].get("content"))
            .unwrap_or(prefill);
        let source = &content["source"];
        let frozen = get(source, "kind") == "run" && !get(source, "scope").is_empty();
        if frozen {
            self.fixed_source.replace(Some(source.clone()));
        }
        self.declarations.replace(
            items(
                prefill["evidence"]
                    .get("declarations")
                    .unwrap_or(&asset["release"]["mathematics"]["declarations"]),
            )
            .map(|item| get(item, "name").to_owned())
            .collect(),
        );
        let source_fields = if frozen {
            frozen_source(self.english, source, prefill)?
        } else {
            format!(
                r#"<label>{}<select name=source><option value=run>{}</option><option value=knowledge>{}</option></select></label>
                <div data-source-run>
                  <label>{}<select required name=runId><option value="">{}</option></select></label>
                  <p class=research-error role=alert data-run-error hidden></p>
                  <div class=research-form-row><label>{}<input name=taskId></label><label>{}<input name=commit></label></div>
                </div>
                <div data-source-knowledge hidden>
                  <label>{}<select name=catalogDigest><option value="">{}</option></select></label>
                  <p class=research-error role=alert data-catalog-error hidden></p>
                  <div class=research-form-row><label>{}<input type=search name=query></label>
                    <button type=button class=button data-search-catalog>{}</button></div>
                  <p class=research-error role=alert data-search-error hidden></p><div data-catalog-hits aria-live=polite></div>
                  <label>{}<textarea name=entryIds class=research-block-code rows=3></textarea></label>
                </div>"#,
                t("来源", "Source"),
                t("我的研究运行", "My research run"),
                t("我的知识目录", "My knowledge catalog"),
                t("来源运行", "Source run"),
                t("选择运行", "Choose a run"),
                t(
                    "任务 ID（可选，限定辅助引理）",
                    "Task ID (optional, limits to a lemma)"
                ),
                t("源码提交（可选）", "Source commit (optional)"),
                t("固定知识目录版本", "Fixed knowledge catalog"),
                t("选择目录", "Choose a catalog"),
                t(
                    "搜索目录中的 Lean 名称或陈述",
                    "Search Lean names or statements in the catalog"
                ),
                t("搜索", "Search"),
                t(
                    "选中的条目 ID，每行一项",
                    "Selected entry IDs, one per line"
                ),
            )
        };
        self.root.set_inner_html(&format!(
            r#"<form class=research-form><fieldset class="research-form research-editor-fields">
            <label>{}<input name=name required maxlength=160></label>
            <label>{}<textarea name=description rows=3></textarea></label>
            <div class=research-form-row><label>{}<input name=area></label>
            <label>{}<select name=visibility><option value=private>{}</option><option value=public>{}</option></select></label></div>
            <h3>{}</h3>{source_fields}
            <section class=research-math-usage-editor data-math-usage-editor>
              <h3>{}</h3><label>{}<textarea name=conditions rows=3 maxlength=4000></textarea></label>
              <label>{}<textarea name=result rows=3 maxlength=4000></textarea></label>
              <div data-draft-examples></div>
              <button type=button class=button data-add-example>{}</button>
              <p class=research-field-note>{}</p>
            </section>
            <p data-draft-conflict class=research-status hidden></p>
            <p data-draft-error class=research-error role=alert hidden></p>
            <p data-draft-saved class=research-status role=status hidden></p>
            <button type=submit class="button button-primary"></button></fieldset></form>"#,
            t("名称", "Name"), t("用途与说明", "Purpose and description"),
            t("研究领域", "Research field"), t("草稿可见范围", "Draft visibility"),
            t("仅自己", "Private"), t("发布后公开", "Public when published"),
            t("选择可检查的成果来源", "Choose a verifiable source"),
            t("帮助读者使用这个成果", "Help readers use this result"),
            t("适用条件", "When this applies"), t("能够得到什么", "What this establishes"),
            t("添加调用示例", "Add an invocation example"),
            t("发布时会在该成果的固定库和环境中独立检查每个示例。", "Publication checks each example against the fixed library and environment."),
        ));
        let form_name = if asset.is_object() {
            get(asset, "name")
        } else {
            get(prefill, "name")
        };
        let description = if asset.is_object() {
            get(asset, "description")
        } else if frozen && get(source, "scope") == "original-proof" {
            t(
                "完整原题已通过独立 Lean 验收。来源与验收回执随成果保留。",
                "The original problem passed independent Lean acceptance. The source and acceptance receipts stay with this asset.",
            )
        } else if frozen {
            t(
                "这是通过 Lean 检查的任务成果。完整原题的验收另行记录。",
                "This task result passed its Lean check. Original problem acceptance is recorded separately.",
            )
        } else {
            ""
        };
        let usage = &content["usage"];
        for (name, value) in [
            ("name", form_name),
            ("description", description),
            ("area", get(asset, "area")),
            (
                "visibility",
                asset["visibility"].as_str().unwrap_or("private"),
            ),
            ("conditions", get(usage, "conditions")),
            ("result", get(usage, "result")),
        ] {
            set_value(&self.root, name, value)?;
        }
        for example in items(&usage["examples"]) {
            self.add_example(example)?;
        }
        self.example_controls()?;
        self.controls();
        if !frozen {
            let kind = get(source, "kind");
            set_value(
                &self.root,
                "source",
                if kind == "knowledge" { kind } else { "run" },
            )?;
            for key in ["runId", "catalogDigest", "taskId", "commit"] {
                let value = get(source, key);
                if matches!(key, "runId" | "catalogDigest") && !value.is_empty() {
                    let select: HtmlSelectElement =
                        element(&self.root, &format!("[name={key}]"))?.dyn_into()?;
                    add_option(&select, value, value)?;
                }
                set_value(&self.root, key, value)?;
            }
            set_value(
                &self.root,
                "entryIds",
                &strings(&source["entryIds"]).collect::<Vec<_>>().join("\n"),
            )?;
            self.switch_source()?;
        }
        Ok(())
    }

    fn switch_source(self: &Rc<Self>) -> Result<(), JsValue> {
        let knowledge = control_value(&self.root, "source") == "knowledge";
        for (selector, hidden) in [
            ("[data-source-run]", knowledge),
            ("[data-source-knowledge]", !knowledge),
        ] {
            let node: HtmlElement = element(&self.root, selector)?.dyn_into()?;
            node.set_hidden(hidden);
        }
        for (key, required) in [("runId", !knowledge), ("catalogDigest", knowledge)] {
            let select: HtmlSelectElement =
                element(&self.root, &format!("[name={key}]"))?.dyn_into()?;
            select.set_required(required);
        }
        let entries: HtmlTextAreaElement = element(&self.root, "[name=entryIds]")?.dyn_into()?;
        entries.set_required(knowledge);
        let mut loaded = self.loaded_sources.get();
        let index = usize::from(knowledge);
        if loaded[index] {
            return Ok(());
        }
        loaded[index] = true;
        self.loaded_sources.set(loaded);
        let (url, key, selector, error) = if knowledge {
            (
                "/api/knowledge/catalogs",
                "catalogs",
                "[name=catalogDigest]",
                "[data-catalog-error]",
            )
        } else {
            ("/api/runs", "runs", "[name=runId]", "[data-run-error]")
        };
        self.message(error, None);
        self.read(url.into(), move |view, result| {
            let result = result.and_then(|data| {
                let select: HtmlSelectElement = element(&view.root, selector)?.dyn_into()?;
                let selected = select.value();
                let docs = items(&data[key]).collect::<Vec<_>>();
                select.set_length(1);
                let mut from_reader = false;
                for doc in docs {
                    let id = get(doc, if knowledge { "digest" } else { "id" });
                    let label = if knowledge {
                        format!(
                            "{} · {} {}",
                            id.chars().take(16).collect::<String>(),
                            doc["entries"],
                            view.t("条目", "entries")
                        )
                    } else {
                        format!("{} · {}", get(doc, "title"), get(doc, "status"))
                    };
                    add_option(&select, id, &label)?;
                    from_reader |= selected == id;
                }
                if !selected.is_empty() && !from_reader {
                    add_option(&select, &selected, &selected)?;
                }
                select.set_value(&selected);
                Ok(())
            });
            if let Err(cause) = result {
                let mut loaded = view.loaded_sources.get();
                loaded[index] = false;
                view.loaded_sources.set(loaded);
                view.error(error, &cause);
            }
        });
        Ok(())
    }

    fn clear_search(&self) -> Result<(), JsValue> {
        self.search_version
            .set(self.search_version.get().wrapping_add(1));
        element(&self.root, "[data-catalog-hits]")?.set_inner_html("");
        self.message("[data-search-error]", None);
        Ok(())
    }

    fn search(self: &Rc<Self>) -> Result<(), JsValue> {
        self.clear_search()?;
        let catalog = control_value(&self.root, "catalogDigest");
        let raw = control_value(&self.root, "query");
        if catalog.is_empty() || raw.trim().is_empty() {
            return Ok(());
        }
        let query = UrlSearchParams::new()?;
        query.set("q", raw.trim());
        query.set("catalogDigest", &catalog);
        query.set("limit", "12");
        let version = self.search_version.get();
        self.read(format!("/api/knowledge/search?{}", String::from(query.to_string())), move |view, result| {
            if view.search_version.get() != version {
                return;
            }
            let result = result.and_then(|data| {
                let host = element(&view.root, "[data-catalog-hits]")?;
                let raw = control_value(&view.root, "entryIds");
                let selected = entries(&raw);
                let mut html = String::new();
                for hit in items(&data["results"]["hits"]) {
                    let id = get(hit, "id");
                    html.push_str(&format!(
                        r#"<div class=research-event><label><input type=checkbox data-catalog-entry="{}" {}> {} · {}</label>
                        <pre class=research-block-code>{}</pre></div>"#,
                        esc(id), if selected.contains(&id) { "checked" } else { "" },
                        esc(get(hit, "name")), esc(get(hit, "description")), esc(get(hit, "typePreview")),
                    ));
                }
                if html.is_empty() {
                    html.push_str(view.t("没有匹配的数学条目。", "No matching mathematics entries."));
                }
                host.set_inner_html(&html);
                Ok(())
            });
            if let Err(error) = result {
                view.error("[data-search-error]", &error);
            }
        });
        Ok(())
    }

    fn add_example(&self, example: &Value) -> Result<(), JsValue> {
        let t = |zh, en| self.t(zh, en);
        let host = element(&self.root, "[data-draft-examples]")?;
        if host.child_element_count() >= MAX_EXAMPLES {
            return Ok(());
        }
        let window: Window = js_sys::global().unchecked_into();
        let id = match example["id"].as_str() {
            Some(id) => id.to_owned(),
            None => format!(
                "example_{}",
                window.crypto()?.random_uuid().replace('-', "")
            ),
        };
        let container = host
            .owner_document()
            .expect("library form document")
            .create_element("fieldset")?;
        container.set_attribute("class", "research-rules")?;
        container.set_attribute("data-math-example-editor", &id)?;
        let declaration = get(example, "declaration");
        let names = self.declarations.borrow();
        let declaration_field = if names.is_empty() {
            format!(
                "<label>{}<input name=declaration required maxlength=1000></label>",
                t(
                    "示例使用的完整 Lean 名称",
                    "Full Lean name used by the example"
                )
            )
        } else {
            let mut options = format!(
                "<option value=\"\">{}</option>",
                t("选择一个声明", "Choose a declaration")
            );
            for name in names.iter().map(String::as_str).chain(
                (!declaration.is_empty() && !names.iter().any(|name| name == declaration))
                    .then_some(declaration),
            ) {
                let safe = esc(name);
                options.push_str(&format!(r#"<option value="{safe}">{safe}</option>"#));
            }
            format!(
                "<label>{}<select name=declaration required>{options}</select></label>",
                t("示例使用的声明", "Declaration used by the example")
            )
        };
        container.set_inner_html(&format!(
            r#"<legend>{}</legend><label>{}<input name=title required maxlength=160></label>{declaration_field}
            <label>{}<textarea name=type rows=3 maxlength=4000 class=research-block-code required></textarea></label>
            <label>{}<textarea name=proof rows=5 maxlength=12000 class=research-block-code required></textarea></label>
            <label>{}<textarea name=argumentNotes rows=2 maxlength=4000></textarea></label>
            <button type=button class=text-button data-remove-example>{}</button>"#,
            t("调用示例", "Invocation example"),
            t("示例名称", "Example title"),
            t("示例目标的完整 Lean 类型", "Complete Lean type of the example goal"),
            t("示例 Lean 证明体", "Example Lean proof body"),
            t("示例的参数与前提", "Example arguments and premises"),
            t("移除示例", "Remove example"),
        ));
        for key in ["title", "declaration", "type", "proof", "argumentNotes"] {
            let value = if key == "declaration" && example.is_null() {
                names.first().map(String::as_str).unwrap_or_default()
            } else {
                get(example, key)
            };
            set_value(&container, key, value)?;
        }
        host.append_child(&container)?;
        self.example_controls()
    }

    fn example_controls(&self) -> Result<(), JsValue> {
        let host = element(&self.root, "[data-draft-examples]")?;
        let button: HtmlButtonElement = element(&self.root, "[data-add-example]")?.dyn_into()?;
        button.set_disabled(host.child_element_count() >= MAX_EXAMPLES);
        Ok(())
    }

    fn controls(&self) {
        if let Ok(fields) = element(&self.root, "form > fieldset") {
            let _ = fields.toggle_attribute_with_force("disabled", self.disabled.get());
        }
        if let Ok(button) = element(&self.root, "button[type=submit]") {
            let button: HtmlButtonElement = button.unchecked_into();
            button.set_disabled(self.sending.get());
            button.set_text_content(Some(if self.sending.get() {
                self.t("正在保存…", "Saving…")
            } else if self.revision.get().is_some() {
                self.t("保存草稿", "Save draft")
            } else {
                self.t("创建私有草稿", "Create draft")
            }));
        }
    }

    fn input(&self) -> Result<Value, JsValue> {
        let value = |key| control_value(&self.root, key);
        let source = match self.fixed_source.borrow().clone() {
            Some(source) => source,
            None if value("source") == "knowledge" => json!({
                "kind": "knowledge",
                "catalogDigest": value("catalogDigest"),
                "entryIds": entries(&value("entryIds")),
            }),
            None => {
                let mut source = json!({"kind": "run", "runId": value("runId")});
                for key in ["taskId", "commit"] {
                    let input = value(key);
                    if !input.is_empty() {
                        source[key] = input.into();
                    }
                }
                source
            }
        };
        let children = element(&self.root, "[data-draft-examples]")?.children();
        let examples = (0..children.length())
            .filter_map(|index| children.item(index))
            .map(|example| {
                let mut data = json!({"id": example.get_attribute("data-math-example-editor")});
                for key in ["title", "declaration", "type", "proof", "argumentNotes"] {
                    data[key] = control_value(&example, key).into();
                }
                data
            })
            .collect::<Vec<_>>();
        let (conditions, result) = (value("conditions"), value("result"));
        let mut content = json!({"source": source});
        if !conditions.is_empty() || !result.is_empty() || !examples.is_empty() {
            content["usage"] =
                json!({"conditions": conditions, "result": result, "examples": examples});
        }
        Ok(json!({
            "name": value("name").trim(),
            "description": value("description"),
            "area": value("area"),
            "visibility": value("visibility"),
            "content": content,
        }))
    }

    fn save(self: &Rc<Self>) -> Result<(), JsValue> {
        if self.disabled.get() || self.sending.get() {
            return Ok(());
        }
        let input = self.input()?;
        let mut body = input.clone();
        let (method, url) =
            if let (Some(id), Some(revision)) = (&*self.saved_id.borrow(), self.revision.get()) {
                body["expectedRevision"] = revision.into();
                ("PATCH", asset_endpoint(id))
            } else {
                body["type"] = "mathematics".into();
                ("POST", LIBRARY.to_owned())
            };
        let object: Object = JSON::parse(&body.to_string())?.dyn_into()?;
        let Some(packet) = self
            .mutation
            .borrow_mut()
            .begin(method.into(), url, &object)?
        else {
            return Ok(());
        };
        self.sending.set(true);
        let _ = self.busy_changed.call1(&JsValue::UNDEFINED, &JsValue::TRUE);
        self.message("[data-draft-error]", None);
        self.message("[data-draft-saved]", None);
        self.controls();
        let transport = self.transport.clone();
        let signal = self.lifetime.signal();
        let weak = Rc::downgrade(self);
        spawn_local(async move {
            let mut response = send(transport, packet, &signal).await.and_then(|response| {
                let item = field(&response, "item");
                let revision = field(&item, "revision").as_f64();
                let id = field(&item, "id").as_string();
                match (id, revision) {
                    (Some(id), Some(revision)) => Ok((item, id, revision as u32)),
                    _ => Err(js_sys::Error::new("Missing library draft receipt").into()),
                }
            });
            let Some(view) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            view.mutation.borrow_mut().finish(
                response.is_ok(),
                response.as_ref().err().and_then(http_status),
            );
            view.sending.set(false);
            let newer_input = view.input().is_ok_and(|current| current != input);
            if let Ok((_, id, revision)) = &response {
                view.saved_id.replace(Some(id.clone()));
                view.revision.set(Some(*revision));
            }
            view.controls();
            let _ = view
                .busy_changed
                .call1(&JsValue::UNDEFINED, &JsValue::FALSE);
            match &mut response {
                Ok((item, _, _)) => {
                    view.message("[data-draft-conflict]", None);
                    view.message("[data-draft-saved]", Some(if newer_input {
                        view.t("这一份草稿已保存。等待期间的修改已保留，请继续保存。",
                            "This draft was saved. Your later edits are still here; save again to include them.")
                    } else {
                        view.t("已保存。", "Saved.")
                    }));
                    let _ = view
                        .completion
                        .call2(&JsValue::UNDEFINED, item, &newer_input.into());
                }
                Err(cause) => view.error("[data-draft-error]", cause),
            }
        });
        Ok(())
    }

    fn change(self: &Rc<Self>, target: &Element) -> Result<(), JsValue> {
        match target.get_attribute("name").as_deref() {
            Some("source") => self.switch_source()?,
            Some("catalogDigest") => {
                set_value(&self.root, "entryIds", "")?;
                self.clear_search()?;
            }
            _ => {}
        }
        if let Some(id) = target.get_attribute("data-catalog-entry") {
            let check: &HtmlInputElement = target.unchecked_ref();
            let current = control_value(&self.root, "entryIds");
            let mut selected = entries(&current);
            selected.retain(|entry| *entry != id);
            if check.checked() {
                selected.push(&id);
            }
            set_value(&self.root, "entryIds", &selected.join("\n"))?;
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct ResearchLibraryDraft {
    view: Rc<Editor>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchLibraryDraft {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        asset: JsValue,
        prefill_query: Option<String>,
        disabled: bool,
        complete: Function,
        busy_changed: Function,
    ) -> Result<Self, JsValue> {
        let asset: Value = if asset.is_null() || asset.is_undefined() {
            Value::Null
        } else {
            serde_json::from_str(&String::from(JSON::stringify(&asset)?))
                .map_err(|error| js_sys::Error::new(&error.to_string()))?
        };
        let view = Rc::new(Editor {
            root: root.clone(),
            english,
            transport: transport.clone(),
            lifetime: AbortController::new()?,
            completion: complete,
            busy_changed,
            prefill_url: prefill_query.map(|query| format!("{LIBRARY}/from-run?{query}")),
            revision: Cell::new(asset["revision"].as_u64().map(|revision| revision as u32)),
            saved_id: RefCell::new(asset["id"].as_str().map(str::to_owned)),
            fixed_source: RefCell::new(None),
            declarations: RefCell::new(Vec::new()),
            disabled: Cell::new(disabled),
            sending: Cell::new(false),
            mutation: RefCell::default(),
            loaded_sources: Cell::new([false; 2]),
            search_version: Cell::new(0),
        });
        let weak = Rc::downgrade(&view);
        let submit = Listener::new(root.clone().into(), "submit", move |event| {
            event.prevent_default();
            if let Some(view) = weak.upgrade()
                && let Err(error) = view.save()
            {
                view.error("[data-draft-error]", &error);
            }
        })?;
        let weak = Rc::downgrade(&view);
        let change = Listener::new(root.clone().into(), "change", move |event| {
            if let Some(view) = weak.upgrade()
                && let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                && let Err(error) = view.change(&target)
            {
                view.error("[data-draft-error]", &error);
            }
        })?;
        let weak = Rc::downgrade(&view);
        let click = Listener::new(root.into(), "click", move |event| {
            if let Some(view) = weak.upgrade()
                && let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
            {
                let result = if target.has_attribute("data-retry-prefill") {
                    view.loading_prefill()
                } else if target.has_attribute("data-add-example") {
                    view.add_example(&Value::Null)
                } else if target.has_attribute("data-remove-example") {
                    if let Ok(Some(item)) = target.closest("[data-math-example-editor]") {
                        item.remove();
                    }
                    view.example_controls()
                } else if target.has_attribute("data-search-catalog") {
                    view.search()
                } else {
                    Ok(())
                };
                if let Err(error) = result {
                    view.error("[data-draft-error]", &error);
                }
            }
        })?;
        if view.prefill_url.is_some() {
            view.loading_prefill()?;
        } else {
            view.render(&asset, &Value::Null)?;
        }
        Ok(Self {
            view,
            _listeners: vec![submit, change, click],
        })
    }

    pub fn update(&self, latest: Option<u32>, disabled: bool) {
        self.view.disabled.set(disabled);
        self.view.controls();
        let changed = latest.is_some_and(|revision| {
            self.view
                .revision
                .get()
                .is_some_and(|saved| revision > saved)
        });
        self.view.message(
            "[data-draft-conflict]",
            changed.then_some(self.view.t(
                "服务器上的草稿已更新。当前输入仍保留，可点击「载入最新草稿」。",
                "The saved draft has changed. Choose “Load latest draft” to update it.",
            )),
        );
    }
}

impl Drop for ResearchLibraryDraft {
    fn drop(&mut self) {
        self.view.lifetime.abort();
    }
}
