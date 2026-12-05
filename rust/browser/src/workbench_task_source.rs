use crate::{
    browser::Listener,
    browser_translate::translated,
    markup_text::escape_html as escape,
    source_diff::{self, Status},
    source_diff_markup::append_rows,
};
use js_sys::Function;
use serde::Deserialize;
use std::{cell::RefCell, collections::HashMap, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement, HtmlInputElement, HtmlOptionElement, HtmlSelectElement};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    task_id: String,
    task_version: String,
    commit: String,
    source_digest: String,
    environment_digest: String,
    file: String,
    source: String,
}

impl Snapshot {
    fn key(&self) -> String {
        workbench_task_source_key(
            &self.task_id,
            &self.task_version,
            &self.commit,
            &self.source_digest,
            &self.environment_digest,
            &self.file,
        )
    }
}

#[wasm_bindgen]
pub fn workbench_task_source_key(
    task_id: &str,
    task_version: &str,
    commit: &str,
    source_digest: &str,
    environment_digest: &str,
    file: &str,
) -> String {
    serde_json::to_string(&[
        task_id,
        task_version,
        commit,
        source_digest,
        environment_digest,
        file,
    ])
    .expect("strings serialize as JSON")
}

#[derive(PartialEq, Eq)]
struct VisibleContent {
    before: Option<String>,
    after: String,
    folded: bool,
}

struct Panel {
    root: HtmlElement,
    task_id: String,
    translate: Function,
    snapshots: HashMap<String, Snapshot>,
    current_version: String,
    before: HtmlSelectElement,
    after: HtmlSelectElement,
    before_label: HtmlElement,
    after_label: Element,
    source_mode: Element,
    diff_mode: Element,
    identities: Element,
    status: Element,
    toolbar: Element,
    body: Element,
    visible: Option<VisibleContent>,
    diff: bool,
    folded: bool,
}

impl Panel {
    fn text(&self, key: &str, args: &[&str]) -> String {
        translated(&self.translate, key, args)
    }

    fn add(&mut self, key: String, snapshot: Snapshot) -> Result<(), JsValue> {
        if snapshot.task_id != self.task_id || self.snapshots.contains_key(&key) {
            return Ok(());
        }
        let document = self
            .root
            .owner_document()
            .ok_or("Missing source comparison document")?;
        let short_commit: String = snapshot.commit.chars().take(12).collect();
        let label = format!(
            "{} · {short_commit} · {}",
            snapshot.task_version, snapshot.file
        );
        for select in [&self.before, &self.after] {
            let option: HtmlOptionElement = document.create_element("option")?.unchecked_into();
            option.set_value(&key);
            option.set_text(&label);
            select.append_child(&option)?;
        }
        self.snapshots.insert(key, snapshot);
        Ok(())
    }

    fn update(&mut self, sources: Vec<Snapshot>, current_version: String) -> Result<(), JsValue> {
        self.current_version = current_version;
        let selections = [self.before.value(), self.after.value()];
        for source in sources {
            self.add(source.key(), source)?;
        }
        // A selector with no baseline uses the first different snapshot when one is recorded.
        self.after.set_value(&selections[1]);
        if selections[0].is_empty() {
            self.select_first_baseline(&selections[1]);
        } else {
            self.before.set_value(&selections[0]);
        }
        self.render()
    }

    fn select_first_baseline(&self, after: &str) {
        let options = self.before.options();
        let first = (0..options.length())
            .filter_map(|index| {
                options
                    .item(index)
                    .and_then(|node| node.dyn_into::<HtmlOptionElement>().ok())
            })
            .map(|option| option.value())
            .find(|value| value != after);
        self.before.set_value(first.as_deref().unwrap_or_default());
    }

    fn identity(&self, html: &mut String, snapshot: &Snapshot, side: &str, label: &str) {
        write!(html, r#"<section class="collab-source-identity" data-task-source-side="{side}"><h5>{}</h5><dl class="collab-facts">"#, escape(&self.text(label, &[]))).unwrap();
        let relationship = if snapshot.task_version == self.current_version {
            self.text("当前任务版本", &[])
        } else {
            self.text("历史任务版本；当前为 {0}", &[&self.current_version])
        };
        for (name, value) in [
            ("任务", snapshot.task_id.as_str()),
            ("任务版本", &snapshot.task_version),
            ("版本关系", &relationship),
            ("commit", &snapshot.commit),
            ("源码摘要", &snapshot.source_digest),
            ("环境摘要", &snapshot.environment_digest),
            ("文件", &snapshot.file),
        ] {
            write!(
                html,
                "<div><dt>{}</dt><dd>{}</dd></div>",
                escape(&self.text(name, &[])),
                escape(value)
            )
            .unwrap();
        }
        html.push_str("</dl></section>");
    }

    fn source_hint(&self, comparison_available: bool) -> String {
        self.text(
            if comparison_available {
                "可选择同任务的已记录快照进行比较。"
            } else {
                "尚无同任务的其他已记录源码快照。"
            },
            &[],
        )
    }

    fn draw_content(&self, after: &Snapshot, before: Option<&Snapshot>) -> Result<(), JsValue> {
        self.toolbar.set_text_content(None);
        let status = if self.diff
            && let Some(before) = before
        {
            self.draw_diff(before, after)
        } else {
            let document = self
                .root
                .owner_document()
                .ok_or("Missing source comparison document")?;
            let code: HtmlElement = document.create_element("pre")?.unchecked_into();
            code.set_class_name("collab-code");
            code.set_attribute("data-task-source-code", "")?;
            code.set_tab_index(0);
            code.set_attribute(
                "aria-label",
                &self.text("任务 {0} 的已保存源码", &[&after.task_id]),
            )?;
            code.set_text_content(Some(&after.source));
            self.body.set_text_content(None);
            self.body.append_child(&code)?;
            self.source_hint(before.is_some())
        };
        self.status.set_text_content(Some(&status));
        Ok(())
    }

    fn draw_diff(&self, before: &Snapshot, after: &Snapshot) -> String {
        let comparison = source_diff::compare(&before.source, &after.source, self.folded, true);
        let label = |key| escape(&self.text(key, &[]));
        let (status, empty) = match comparison.status {
            Status::Unavailable => (
                "差异过多，无法生成逐行对比。选择源码快照后，可切换“查看源码”读取完整文本。",
                "逐行差异暂不可用",
            ),
            Status::Identical => (
                if comparison.line_endings_changed {
                    "仅换行格式不同"
                } else {
                    "源码内容相同"
                },
                "两侧保留各自的版本与来源身份。",
            ),
            Status::Ready => ("", ""),
        };
        if !empty.is_empty() {
            self.body.set_inner_html(&format!(
                r#"<div class="collab-empty" data-task-source-diff>{}</div>"#,
                label(empty)
            ));
            return self.text(status, &[]);
        }

        self.toolbar.set_inner_html(&format!(
            r#"<div class="diff-toolbar"><div class="diff-counts"><span class="diff-count-added">+{}</span><span class="diff-count-removed">-{}</span></div><label class="diff-toggle"><input type="checkbox" data-task-source-fold data-focus-key="task-source-fold"{}><span>{}</span></label></div>"#,
            comparison.added,
            comparison.removed,
            if self.folded { " checked" } else { "" },
            label("折叠未改动"),
        ));
        let mut html = format!(
            r#"<div class="collab-source-diff" data-task-source-diff tabindex="0" aria-label="{}"><table class="diff-table"><caption class="sr-only">{}</caption><thead><tr><th scope="col">{}</th><th scope="col">{}</th><th scope="col">{}</th></tr></thead><tbody>"#,
            escape(&self.text("任务 {0} 的源码差异", &[&after.task_id])),
            label("同一任务两份已保存源码的逐行差异"),
            label("基线"),
            label("对照"),
            label("源码"),
        );
        append_rows(&mut html, &comparison.rows, &self.translate);
        html.push_str("</tbody></table></div>");
        self.body.set_inner_html(&html);

        let omitted = if comparison.omitted_lines > 0 {
            self.text(
                " · 另有 {0} 行未展示",
                &[&comparison.omitted_lines.to_string()],
            )
        } else {
            String::new()
        };
        self.text(
            "新增 {0} 行 · 删除 {1} 行{2}",
            &[
                &comparison.added.to_string(),
                &comparison.removed.to_string(),
                &omitted,
            ],
        )
    }

    fn render(&mut self) -> Result<(), JsValue> {
        let after = self.after.value();
        let before = self.before.value();
        let snapshot = self
            .snapshots
            .get(&after)
            .ok_or("Missing selected source snapshot")?;
        let baseline = self.snapshots.get(&before);
        self.source_mode
            .set_attribute("aria-pressed", if self.diff { "false" } else { "true" })?;
        self.diff_mode
            .set_attribute("aria-pressed", if self.diff { "true" } else { "false" })?;
        self.diff_mode
            .toggle_attribute_with_force("disabled", baseline.is_none())?;
        self.before_label.set_hidden(!self.diff);
        self.after_label.set_text_content(Some(
            &self.text(if self.diff { "对照" } else { "源码快照" }, &[]),
        ));

        let mut html = String::new();
        if self.diff
            && let Some(baseline) = baseline
        {
            self.identity(&mut html, baseline, "before", "基线");
        }
        self.identity(
            &mut html,
            snapshot,
            "after",
            if self.diff {
                "对照"
            } else {
                "已保存源码"
            },
        );
        self.identities.set_inner_html(&html);

        let visible = VisibleContent {
            before: self.diff.then_some(before),
            after,
            folded: self.folded,
        };
        if self.visible.as_ref() != Some(&visible) {
            self.draw_content(snapshot, baseline)?;
            self.visible = Some(visible);
        } else if !self.diff {
            // A new baseline changes the source-mode hint but leaves the original code node intact.
            self.status
                .set_text_content(Some(&self.source_hint(baseline.is_some())));
        }
        Ok(())
    }
}

#[wasm_bindgen]
pub struct WorkbenchTaskSource {
    panel: Rc<RefCell<Panel>>,
    _listeners: [Listener; 2],
}

#[wasm_bindgen]
impl WorkbenchTaskSource {
    #[wasm_bindgen(constructor)]
    pub fn new(
        initial: &str,
        sources: &str,
        current_version: String,
        translate: Function,
    ) -> Result<WorkbenchTaskSource, JsValue> {
        let initial: Snapshot = serde_json::from_str(initial).map_err(js_error)?;
        let sources: Vec<Snapshot> = serde_json::from_str(sources).map_err(js_error)?;
        let key = initial.key();
        let task_id = initial.task_id.clone();
        let document = web_sys::window()
            .and_then(|window| window.document())
            .ok_or("Missing source comparison document")?;
        let root: HtmlElement = document.create_element("section")?.unchecked_into();
        root.set_class_name("collab-task-source");
        let label = |key| escape(&translated(&translate, key, &[]));
        root.set_inner_html(&format!(r#"
<div class="collab-section-heading">
<h4>{}</h4>
<div class="source-switch" role="group" aria-label="{}">
<button type="button" data-task-source-mode="source">{}</button>
<button type="button" data-task-source-mode="diff">{}</button>
</div></div>
<p class="collab-help">{}</p>
<div class="collab-source-comparison-controls" data-task-source-controls>
<label data-source-before-label hidden><span>{}</span><select data-task-source-before data-focus-key="task-source-before"></select></label>
<label><span data-source-after-label></span><select data-task-source-after data-focus-key="task-source-after"></select></label>
</div>
<div class="collab-source-identities" data-task-source-identities></div>
<p class="collab-help" role="status" data-task-source-status></p>
<div data-task-source-toolbar></div>
<div data-task-source-body></div>
"#,
            escape(&translated(&translate, "源码 · {0}", &[&task_id])),
            label("任务源码视图"),
            label("查看源码"),
            label("差异对比"),
            label("检查状态请以对应任务版本、commit 和摘要的回执为准。"),
            label("基线"),
        ));
        let find = |selector| {
            root.query_selector(selector)?
                .ok_or_else(|| JsValue::from_str(selector))
        };
        let mut panel = Panel {
            task_id,
            translate,
            root: root.clone(),
            snapshots: HashMap::new(),
            current_version,
            before: find("[data-task-source-before]")?.unchecked_into(),
            after: find("[data-task-source-after]")?.unchecked_into(),
            before_label: find("[data-source-before-label]")?.unchecked_into(),
            after_label: find("[data-source-after-label]")?,
            source_mode: find("[data-task-source-mode=source]")?,
            diff_mode: find("[data-task-source-mode=diff]")?,
            identities: find("[data-task-source-identities]")?,
            status: find("[data-task-source-status]")?,
            toolbar: find("[data-task-source-toolbar]")?,
            body: find("[data-task-source-body]")?,
            visible: None,
            diff: false,
            folded: true,
        };
        for snapshot in sources {
            panel.add(snapshot.key(), snapshot)?;
        }
        if let Some(snapshot) = panel.snapshots.get_mut(&key) {
            *snapshot = initial;
        } else {
            panel.add(key.clone(), initial)?;
        }
        panel.after.set_value(&key);
        panel.select_first_baseline(&key);
        panel.render()?;

        let panel = Rc::new(RefCell::new(panel));
        let click = Listener::new(root.clone().into(), "click", {
            let panel = panel.clone();
            move |event| {
                let mode = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                    .and_then(|node| node.get_attribute("data-task-source-mode"));
                if let Some(mode) = mode {
                    let mut panel = panel.borrow_mut();
                    panel.diff = mode == "diff" && !panel.before.value().is_empty();
                    if let Err(error) = panel.render() {
                        wasm_bindgen::throw_val(error);
                    }
                }
            }
        })?;
        let change = Listener::new(root.into(), "change", {
            let panel = panel.clone();
            move |event| {
                let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlElement>().ok())
                else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                let is_toggle = target.has_attribute("data-task-source-fold");
                if is_toggle {
                    panel.folded = target.unchecked_ref::<HtmlInputElement>().checked();
                } else if !target.has_attribute("data-task-source-before")
                    && !target.has_attribute("data-task-source-after")
                {
                    return;
                }
                if let Err(error) = panel.render() {
                    wasm_bindgen::throw_val(error);
                }
                if is_toggle
                    && let Ok(Some(control)) =
                        panel.toolbar.query_selector("[data-task-source-fold]")
                {
                    crate::workbench_editor_navigation::focus(control.unchecked_ref());
                }
            }
        })?;
        Ok(Self {
            panel,
            _listeners: [click, change],
        })
    }

    #[wasm_bindgen(getter)]
    pub fn element(&self) -> HtmlElement {
        self.panel.borrow().root.clone()
    }

    pub fn update(&self, sources: &str, current_version: String) -> Result<(), JsValue> {
        self.panel.borrow_mut().update(
            serde_json::from_str(sources).map_err(js_error)?,
            current_version,
        )
    }
}

fn js_error(error: serde_json::Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}
