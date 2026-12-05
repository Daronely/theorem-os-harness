use crate::{
    browser::Listener,
    browser_translate::translated,
    markup_text::escape_html as escape,
    research_page::{element, field},
    research_transport::ResearchTransport,
    source_diff::{self, Status},
    source_diff_markup::append_rows,
    workbench_lean_feedback::{
        Diagnostic, Severity, diagnostic_output, read_messages, workbench_lean_same_file,
    },
    workbench_messages::localize,
};
use js_sys::{Function, JSON, encode_uri_component};
use serde::Deserialize;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::spawn_local;
use web_sys::{
    AbortController, Element, HtmlElement, HtmlSelectElement, RequestInit, UrlSearchParams,
};

#[derive(Deserialize)]
struct Check {
    receipt: Receipt,
    source: Option<SavedSource>,
    previous: Option<SavedSource>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Receipt {
    task_version: String,
    commit: String,
    record: Value,
}

#[derive(Deserialize)]
struct SavedSource {
    #[serde(rename = "ref")]
    reference: SourceReference,
    source: SourceFiles,
}

#[derive(Deserialize)]
struct SourceReference {
    commit: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SourceFiles {
    #[serde(flatten)]
    main: File,
    #[serde(default)]
    dependency_sources: Vec<File>,
}

#[derive(Deserialize)]
struct File {
    file: String,
    source: String,
}

impl SourceFiles {
    fn iter(&self) -> impl Iterator<Item = &File> {
        std::iter::once(&self.main).chain(&self.dependency_sources)
    }
}

impl File {
    fn lines(&self) -> impl Iterator<Item = &str> {
        self.source
            .split_inclusive('\n')
            .flat_map(|line| {
                let line = line.strip_suffix('\n').unwrap_or(line);
                line.strip_suffix('\r').unwrap_or(line).split('\r')
            })
            .chain(self.source.is_empty().then_some(""))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Diagnostics,
    Source,
    Diff,
}

struct Reader {
    root: Element,
    english: bool,
    translate: Function,
    close: Option<Function>,
    url: String,
    transport: ResearchTransport,
    request: RefCell<Option<AbortController>>,
    check: RefCell<Option<Check>>,
    mode: Cell<Mode>,
    previous: Cell<bool>,
    file: RefCell<String>,
    line: Cell<u64>,
}

impl Reader {
    fn text(&self, label: &str) -> String {
        if !self.english {
            return escape(label);
        }
        escape(match label {
            "这一任务版本检查通过" => "This task version passed its check",
            "这一任务版本检查未通过" => "This task version did not pass its check",
            "未找到与此回执完全对应的固定源码。仍可阅读已保存的诊断与回执。" => {
                "No frozen source exactly matches this receipt. Its saved diagnostics and receipt remain readable."
            }
            "任务版本" => "Task version",
            "检查阅读方式" => "Check reading mode",
            "完整检查回执" => "Full check receipt",
            "诊断说明" => "Diagnostics",
            "查看对应源码" => "Read checked source",
            "对比前一保存版本" => "Compare previous saved version",
            "这份回执未保存该位置的可读源码" => {
                "Readable source for this location was not saved with this receipt"
            }
            "回执未另附诊断正文。检查通过只适用于上方的任务与源码版本。" => {
                "The receipt has no additional diagnostic output. The passing result applies only to this task and source version."
            }
            "这份回执没有保存可读错误正文。可以核对源码和完整回执，再决定怎样修改。" => {
                "No readable error output was saved. Review the source and full receipt before deciding what to change."
            }
            "完整诊断输出" => "Full diagnostic output",
            "这里只展示了部分输出。" => "Only part of the output is shown here.",
            "保存版本" => "Saved version",
            "本次受检源码" => "Source checked this time",
            "前一保存版本" => "Previous saved source",
            "源码文件" => "Source file",
            "比较同一环境下此前保存的源码与本次受检源码；差异本身不说明修改原因。" => {
                "Compares the preceding saved source in the same environment with the checked source. Differences alone do not establish why a change was made."
            }
            "两份源码内容相同。" => "The two source texts are identical.",
            "这两份源码较长，无法在此生成行对比。可分别查看保存版本。" => {
                "These sources are too large for an inline comparison. Read the saved versions separately."
            }
            "之前" => "Before",
            "本次" => "This version",
            "源码变化" => "Source changes",
            "较长的差异已截取，完整源码见上方入口。" => {
                "The long diff is truncated. Use the source view for the full text."
            }
            "关闭检查详情" => "Close check details",
            "检查与修正线索" => "Check and repair details",
            "重新读取" => "Try again",
            "正在读取这份检查的固定源码与诊断…" => {
                "Loading the source and diagnostics for this exact check…"
            }
            "说明" => "Information",
            _ => return escape(&localize(true, label)),
        })
    }

    fn load(self: &Rc<Self>) -> Result<(), JsValue> {
        let request = AbortController::new()?;
        if let Some(previous) = self.request.replace(Some(request.clone())) {
            previous.abort();
        }
        element(&self.root, "[role=alert]")?.set_attribute("hidden", "")?;
        element(&self.root, "[data-check-action=retry]")?.set_attribute("hidden", "")?;
        element(&self.root, "[data-check-loading]")?.remove_attribute("hidden")?;
        let signal = request.signal();
        let options = RequestInit::new();
        options.set_signal(Some(&signal));
        let weak = Rc::downgrade(self);
        let transport = self.transport.clone();
        let url = self.url.clone();
        spawn_local(async move {
            let result = transport.request(url, options.unchecked_into()).await;
            let Some(reader) = weak.upgrade().filter(|_| !signal.aborted()) else {
                return;
            };
            reader.request.take();
            match result.and_then(|data| reader.present(data)) {
                Ok(()) => (),
                Err(error)
                    if transport.is_bound()
                        && matches!(
                            field(&error, "name").as_string().as_deref(),
                            Some("AbortError" | "ResearchSessionChangedError")
                        ) =>
                {
                    let _ = reader.load();
                }
                Err(error) => {
                    let _ = reader.show_error(
                        &field(&error, "message")
                            .as_string()
                            .or_else(|| error.as_string())
                            .unwrap_or_else(|| {
                                translated(&reader.translate, "请求失败，请重试。", &[])
                            }),
                    );
                }
            }
        });
        Ok(())
    }

    fn show_error(&self, message: &str) -> Result<(), JsValue> {
        element(&self.root, "[data-check-loading]")?.set_attribute("hidden", "")?;
        let alert = element(&self.root, "[role=alert]")?;
        alert.set_text_content(Some(message));
        alert.remove_attribute("hidden")?;
        element(&self.root, "[data-check-action=retry]")?.remove_attribute("hidden")
    }

    fn present(&self, data: JsValue) -> Result<(), JsValue> {
        let item = field(&data, "item");
        let check: Check = serde_json::from_str(&String::from(JSON::stringify(&item)?))
            .map_err(|error| error.to_string())?;
        let raw = String::from(JSON::stringify_with_replacer_and_space(
            &field(&item, "receipt"),
            &JsValue::NULL,
            &JsValue::from_f64(2.0),
        )?);
        let passed = check.receipt.record["passed"] == true;
        let outcome = self.text(if passed {
            "这一任务版本检查通过"
        } else {
            "这一任务版本检查未通过"
        });
        let reason = check.receipt.record["reason"]
            .as_str()
            .filter(|reason| !reason.is_empty())
            .map(|reason| match reason {
                "proof_incomplete" => "没有通过 Lean 检查的完整候选证明，所以没有进行独立验收。",
                "math_evaluation_timeout" => "独立验收没有在时限内完成。",
                reason => reason,
            })
            .or_else(|| {
                (check.receipt.record["skipped"] == true)
                    .then_some("运行在独立验收之前停止，没有进行独立验收。")
            });
        let reason = reason
            .map(|reason| format!(" · {}", self.text(reason)))
            .unwrap_or_default();
        let short = |value: &str| escape(&value.chars().take(12).collect::<String>());
        let missing = if check.source.is_none() {
            format!(
                "<p>{}</p>",
                self.text("未找到与此回执完全对应的固定源码。仍可阅读已保存的诊断与回执。")
            )
        } else {
            String::new()
        };
        element(&self.root, "[data-check-record]")?.set_inner_html(&format!(
            r#"<p class="research-check-outcome" data-check-passed="{passed}">{outcome}{reason}</p>
            <p class="research-check-version">{} <code>{}</code> · Commit <code>{}</code></p>
            <div class="research-actions" role="group" aria-label="{}"></div>
            <div data-check-view></div>{missing}
            <details class="research-check-raw"><summary>{}</summary><pre><code>{}</code></pre></details>"#,
            self.text("任务版本"), short(&check.receipt.task_version), short(&check.receipt.commit),
            self.text("检查阅读方式"), self.text("完整检查回执"), escape(&raw)
        ));
        self.check.replace(Some(check));
        element(&self.root, "[data-check-loading]")?.set_attribute("hidden", "")?;
        self.render_mode(None)
    }

    fn render_mode(&self, focus: Option<&str>) -> Result<(), JsValue> {
        let check = self.check.borrow();
        let Some(check) = check.as_ref() else {
            return Ok(());
        };
        let mode = self.mode.get();
        let mut controls = String::new();
        for (key, label, pressed, attr, visible) in [
            (
                "diagnostics",
                "诊断说明",
                mode == Mode::Diagnostics,
                "",
                true,
            ),
            (
                "source",
                "查看对应源码",
                mode == Mode::Source,
                " data-check-open-source",
                check.source.is_some(),
            ),
            (
                "diff",
                "对比前一保存版本",
                mode == Mode::Diff,
                " data-check-open-diff",
                check.previous.is_some(),
            ),
        ] {
            if visible {
                write!(controls, r#"<button type="button" class="button" data-check-action="{key}" aria-pressed="{pressed}"{attr}>{}</button>"#, self.text(label)).unwrap();
            }
        }
        element(&self.root, "[data-check-record] > [role=group]")?.set_inner_html(&controls);
        let html = match mode {
            Mode::Diagnostics => self.diagnostics(check)?,
            Mode::Source => self.source(check),
            Mode::Diff => self.diff(check),
        };
        element(&self.root, "[data-check-view]")?.set_inner_html(&html);
        if let Some(selector) = focus
            && let Some(node) = self
                .root
                .query_selector(selector)?
                .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            if selector.starts_with("[data-check-source-line=") {
                let options = web_sys::ScrollIntoViewOptions::new();
                options.set_block(web_sys::ScrollLogicalPosition::Nearest);
                node.scroll_into_view_with_scroll_into_view_options(&options);
            }
            node.focus_with_options(&options)?;
        }
        Ok(())
    }

    fn diagnostics(&self, check: &Check) -> Result<String, JsValue> {
        let mut html = String::from("<div data-check-diagnostics>");
        let output =
            diagnostic_output(|key| Ok(check.receipt.record[key].as_str().map(str::to_owned)))?;
        let mut seen = HashSet::new();
        let messages = output
            .iter()
            .flat_map(|entry| read_messages(&entry.text))
            .filter(|message| {
                seen.insert((
                    message.file.clone(),
                    message.line,
                    message.column,
                    message.text.clone(),
                ))
            })
            .collect::<Vec<_>>();
        for message in &messages {
            let (severity, label) = match message.severity {
                Severity::Error => ("error", "错误"),
                Severity::Warning => ("warning", "警告"),
                Severity::Info => ("info", "说明"),
            };
            write!(html, r#"<article class="research-check-message" data-severity="{severity}"><h4>{}</h4><pre><code>{}</code></pre>"#,
                self.text(label), escape(&message.text)).unwrap();
            let target = check
                .source
                .as_ref()
                .into_iter()
                .flat_map(|source| source.source.iter())
                .find(|file| workbench_lean_same_file(&message.file, &file.file));
            if let Some(target) =
                target.filter(|file| (1..=file.lines().count() as u64).contains(&message.line))
            {
                write!(html, r#"<button type="button" class="text-button" data-check-action="location" data-check-source-location data-file="{}" data-line="{}">{}:{}:{} →</button>"#,
                    escape(&target.file), message.line, escape(&target.file), message.line, message.column).unwrap();
            } else {
                write!(
                    html,
                    "<p>{}:{}:{} · {}</p>",
                    escape(&message.file),
                    message.line,
                    message.column,
                    self.text("这份回执未保存该位置的可读源码")
                )
                .unwrap();
            }
            html.push_str("</article>");
        }
        if output.is_empty() {
            write!(
                html,
                "<p>{}</p>",
                self.text(if check.receipt.record["passed"] == true {
                    "回执未另附诊断正文。检查通过只适用于上方的任务与源码版本。"
                } else {
                    "这份回执没有保存可读错误正文。可以核对源码和完整回执，再决定怎样修改。"
                })
            )
            .unwrap();
        } else {
            let full = !messages.is_empty();
            if full {
                write!(
                    html,
                    "<details><summary>{}</summary>",
                    self.text("完整诊断输出")
                )
                .unwrap();
            }
            for Diagnostic {
                label,
                text,
                truncated,
                ..
            } in &output
            {
                write!(
                    html,
                    "<section><h4>{}</h4><pre><code>{}</code></pre>",
                    self.text(label),
                    escape(text)
                )
                .unwrap();
                if *truncated && !full {
                    write!(html, "<p>{}</p>", self.text("这里只展示了部分输出。")).unwrap();
                }
                html.push_str("</section>");
            }
            if full {
                html.push_str("</details>");
            }
        }
        html.push_str("</div>");
        Ok(html)
    }

    fn source(&self, check: &Check) -> String {
        let version = self.previous.get();
        let Some(source) = (if version {
            &check.previous
        } else {
            &check.source
        }) else {
            return String::new();
        };
        let requested = self.file.borrow();
        let selected = source
            .source
            .iter()
            .find(|file| file.file == *requested)
            .unwrap_or(&source.source.main);
        let mut html = String::from("<div data-check-source>");
        if check.previous.is_some() {
            write!(
                html,
                r#"<label>{}<select data-check-source-version>"#,
                self.text("保存版本")
            )
            .unwrap();
            for (value, label, selected) in [
                ("checked", "本次受检源码", !version),
                ("previous", "前一保存版本", version),
            ] {
                write!(
                    html,
                    r#"<option value="{value}"{}>{}</option>"#,
                    selected_attr(selected),
                    self.text(label)
                )
                .unwrap();
            }
            html.push_str("</select></label>");
        }
        if !source.source.dependency_sources.is_empty() {
            write!(
                html,
                r#"<label>{}<select data-check-source-file>"#,
                self.text("源码文件")
            )
            .unwrap();
            for file in source.source.iter() {
                let name = escape(&file.file);
                write!(
                    html,
                    r#"<option value="{name}"{}>{name}</option>"#,
                    selected_attr(file.file == selected.file)
                )
                .unwrap();
            }
            html.push_str("</select></label>");
        }
        write!(
            html,
            r#"<p>{} · <code>{}</code></p><ol class="research-check-source-lines">"#,
            escape(&selected.file),
            short_commit(&source.reference.commit)
        )
        .unwrap();
        for (index, text) in selected.lines().enumerate() {
            let index = index + 1;
            let current = if self.line.get() == index as u64 {
                r#" aria-current="location""#
            } else {
                ""
            };
            let text = if text.is_empty() { " " } else { text };
            write!(html, r#"<li data-check-source-line="{index}" tabindex="-1"{current}><span aria-hidden="true">{index}</span><code>{}</code></li>"#,
                escape(text)).unwrap();
        }
        html.push_str("</ol></div>");
        html
    }

    fn diff(&self, check: &Check) -> String {
        let (Some(previous), Some(checked)) = (&check.previous, &check.source) else {
            return String::new();
        };
        let comparison = source_diff::compare(
            &previous.source.main.source,
            &checked.source.main.source,
            true,
            true,
        );
        let mut html = format!(
            r#"<section data-check-diff><p>{}</p><p><code>{}</code> → <code>{}</code></p>"#,
            self.text("比较同一环境下此前保存的源码与本次受检源码；差异本身不说明修改原因。"),
            short_commit(&previous.reference.commit),
            short_commit(&check.receipt.commit),
        );
        match comparison.status {
            Status::Identical => {
                write!(html, "<p>{}</p>", self.text("两份源码内容相同。")).unwrap()
            }
            Status::Unavailable => write!(
                html,
                "<p>{}</p>",
                self.text("这两份源码较长，无法在此生成行对比。可分别查看保存版本。")
            )
            .unwrap(),
            Status::Ready => {
                let (added, removed) = (comparison.added, comparison.removed);
                let summary = if self.english {
                    format!("{added} lines added, {removed} lines removed.")
                } else {
                    format!("新增 {added} 行，移除 {removed} 行。")
                };
                write!(html, r#"<p>{}</p><div class="research-check-diff-scroll"><table class="source-diff"><thead><tr><th>{}</th><th>{}</th><th>{}</th></tr></thead><tbody>"#,
                    summary,
                    self.text("之前"), self.text("本次"), self.text("源码变化")).unwrap();
                append_rows(&mut html, &comparison.rows, &self.translate);
                html.push_str("</tbody></table></div>");
                if comparison.omitted_lines > 0 {
                    write!(
                        html,
                        "<p>{}</p>",
                        self.text("较长的差异已截取，完整源码见上方入口。")
                    )
                    .unwrap();
                }
            }
        }
        html.push_str("</section>");
        html
    }

    fn click(self: &Rc<Self>, target: &Element) -> Result<(), JsValue> {
        match target.get_attribute("data-check-action").as_deref() {
            Some("close") => {
                if let Some(close) = &self.close {
                    close.call0(&JsValue::UNDEFINED)?;
                }
            }
            Some("retry") => self.load()?,
            Some("diagnostics") => {
                self.mode.set(Mode::Diagnostics);
                self.render_mode(Some("[data-check-action=diagnostics]"))?;
            }
            Some("source") => {
                self.previous.set(false);
                self.mode.set(Mode::Source);
                self.render_mode(Some("[data-check-action=source]"))?;
            }
            Some("diff") => {
                self.mode.set(Mode::Diff);
                self.render_mode(Some("[data-check-action=diff]"))?;
            }
            Some("location") => {
                self.previous.set(false);
                self.file
                    .replace(target.get_attribute("data-file").unwrap_or_default());
                let line = target
                    .get_attribute("data-line")
                    .and_then(|line| line.parse().ok())
                    .unwrap_or_default();
                self.line.set(line);
                self.mode.set(Mode::Source);
                self.render_mode(Some(&format!("[data-check-source-line='{line}']")))?;
            }
            _ => (),
        }
        Ok(())
    }

    fn change(&self, select: &HtmlSelectElement) -> Result<(), JsValue> {
        let focus = if select.has_attribute("data-check-source-version") {
            self.previous.set(select.value() == "previous");
            self.file.replace(String::new());
            "[data-check-source-version]"
        } else if select.has_attribute("data-check-source-file") {
            self.file.replace(select.value());
            "[data-check-source-file]"
        } else {
            return Ok(());
        };
        self.line.set(0);
        self.render_mode(Some(focus))
    }
}

fn selected_attr(selected: bool) -> &'static str {
    if selected { " selected" } else { "" }
}

fn short_commit(commit: &str) -> String {
    escape(&commit.chars().take(12).collect::<String>())
}

#[wasm_bindgen]
pub struct ResearchCheckReader {
    reader: Rc<Reader>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl ResearchCheckReader {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: Element,
        english: bool,
        transport: &ResearchTransport,
        run: &str,
        project: Option<String>,
        check: &str,
        observation: &JsValue,
        translate: Function,
        close: Option<Function>,
    ) -> Result<ResearchCheckReader, JsValue> {
        let query = UrlSearchParams::new()?;
        query.set("check", check);
        if let Some(project) = project {
            query.set("project", &project);
        }
        if let Some(sequence) = field(observation, "sequence").as_f64()
            && let Some(digest) = field(observation, "stateDigest").as_string()
        {
            query.set("at", &sequence.to_string());
            query.set("atState", &digest);
        }
        let run = String::from(encode_uri_component(run));
        let url = format!(
            "/api/research/workspace/problem/{run}/journey/check?{}",
            String::from(query.to_string())
        );
        let reader = Rc::new(Reader {
            root,
            english,
            translate,
            close,
            url,
            transport: transport.clone(),
            request: RefCell::default(),
            check: RefCell::default(),
            mode: Cell::default(),
            previous: Cell::default(),
            file: RefCell::default(),
            line: Cell::default(),
        });
        let close = reader.close.as_ref().map_or_else(String::new, |_| format!(
            r#"<button type="button" class="text-button" data-check-action="close">{}</button>"#,
            reader.text("关闭检查详情"),
        ));
        reader.root.set_inner_html(&format!(
            r#"<header><h3>{}</h3>{close}</header>
            <p class="research-error" role="alert" hidden></p>
            <button type="button" class="button" data-check-action="retry" hidden>{}</button>
            <p role="status" data-check-loading>{}</p>
            <div data-check-record></div>"#,
            reader.text("检查与修正线索"),
            reader.text("重新读取"),
            reader.text("正在读取这份检查的固定源码与诊断…"),
        ));
        let mut listeners = Vec::new();
        let weak = Rc::downgrade(&reader);
        listeners.push(Listener::new(
            reader.root.clone().into(),
            "click",
            move |event| {
                if let Some(reader) = weak.upgrade()
                    && let Some(target) = event
                        .target()
                        .and_then(|target| target.dyn_into::<Element>().ok())
                    && let Ok(Some(control)) = target.closest("[data-check-action]")
                {
                    let _ = reader.click(&control);
                }
            },
        )?);
        let weak = Rc::downgrade(&reader);
        listeners.push(Listener::new(
            reader.root.clone().into(),
            "change",
            move |event| {
                if let Some(reader) = weak.upgrade()
                    && let Some(select) = event
                        .target()
                        .and_then(|target| target.dyn_into::<HtmlSelectElement>().ok())
                {
                    let _ = reader.change(&select);
                }
            },
        )?);
        reader.load()?;
        Ok(Self {
            reader,
            _listeners: listeners,
        })
    }
}

impl Drop for ResearchCheckReader {
    fn drop(&mut self) {
        if let Some(request) = self.reader.request.take() {
            request.abort();
        }
    }
}
