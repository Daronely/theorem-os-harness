//! Stable controls for both the hosted proof reader and a self-contained report.
mod contents;
mod dialog;

use crate::{
    archive_chrome::lucide_icon, browser::Listener, browser_prose::Prose,
    markup_text::escape_html as esc, workbench_messages::translate,
};
use contents::{Contents, Section};
use dialog::Dialog;
use js_sys::{Array, Object, Reflect, encode_uri_component};
use std::{fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlElement, HtmlInputElement, HtmlSelectElement, UrlSearchParams};

fn get(object: &JsValue, key: &str) -> JsValue {
    Reflect::get(object, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(object: &JsValue, key: &str) -> String {
    get(object, key).as_string().unwrap_or_default()
}

fn number(object: &JsValue, key: &str) -> Option<u32> {
    get(object, key).as_f64().map(|value| value as u32)
}

fn flag(object: &JsValue, key: &str) -> bool {
    get(object, key).as_bool() == Some(true)
}

fn present(value: &JsValue) -> bool {
    !value.is_null() && !value.is_undefined()
}

#[derive(Clone, Copy)]
struct Labels(bool);

impl Labels {
    fn text(self, key: &str) -> String {
        translate(self.0, key, &[])
    }

    fn html(self, key: &str) -> String {
        esc(&self.text(key))
    }
}

fn icons(host: &Element) -> Result<(), JsValue> {
    let doc = host
        .owner_document()
        .ok_or("Missing explanation document")?;
    let placeholders = host.query_selector_all("i[data-explain-icon]")?;
    for i in 0..placeholders.length() {
        let Some(item) = placeholders
            .item(i)
            .and_then(|item| item.dyn_into::<Element>().ok())
        else {
            continue;
        };
        let name = item.get_attribute("data-explain-icon").unwrap_or_default();
        if let Some(svg) = lucide_icon(&doc, &name)? {
            item.replace_with_with_node_1(&svg)?;
        }
    }
    Ok(())
}

fn icon(name: &str) -> String {
    format!(r#"<i data-explain-icon="{name}" aria-hidden="true"></i>"#)
}

fn lean_name(name: &str) -> String {
    let mut result = String::new();
    let mut parts = name.split_inclusive(['.', '_']).peekable();
    while let Some(part) = parts.next() {
        result.push_str(&esc(part));
        if parts.peek().is_some() {
            result.push_str("<wbr>");
        }
    }
    result
}

/// Save the static markup separately so updating the attributes on live controls
/// never replaces a focused button or a password input.
struct Panel {
    host: Element,
    markup: String,
}

impl Panel {
    fn new(host: Element) -> Self {
        Self {
            host,
            markup: String::new(),
        }
    }

    fn show(&mut self, markup: String) -> Result<bool, JsValue> {
        if self.markup == markup {
            return Ok(false);
        }
        self.host.set_inner_html(&markup);
        self.markup = markup;
        icons(&self.host)?;
        Ok(true)
    }

    fn pressed(&self, action: &str, choice: &str) -> Result<(), JsValue> {
        let buttons = self
            .host
            .query_selector_all(&format!(r#"[data-action="{action}"]"#))?;
        let key = format!("data-{action}");
        for i in 0..buttons.length() {
            let Some(button) = buttons
                .item(i)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            let pressed = button.get_attribute(&key).as_deref() == Some(choice);
            button.set_attribute("aria-pressed", if pressed { "true" } else { "false" })?;
        }
        Ok(())
    }
}

fn group(class: &str, label: &str, action: &str, choices: [(&str, &str); 2]) -> String {
    let mut markup =
        format!(r#"<div class="source-switch {class}" role="group" aria-label="{label}">"#);
    for (choice, text) in choices {
        write!(markup, r#"<button type="button" data-action="{action}" data-{action}="{choice}">{text}</button>"#)
            .expect("write markup");
    }
    markup.push_str("</div>");
    markup
}

fn show_toolbar(
    panel: &mut Panel,
    labels: Labels,
    view: &JsValue,
    targets: &Array,
) -> Result<(), JsValue> {
    let has_doc = present(&get(view, "document"));
    let is_report = present(&get(view, "report"));
    let target = string(view, "target");
    let label = labels.html("目标定理");
    let mut markup = String::new();
    if targets.length() > 1 {
        write!(markup, r#"<div class="explain-target"><label for="explain-target-select">{label}</label><select id="explain-target-select" translate="no">"#)
            .expect("write target select");
        for item in targets.iter() {
            let name = esc(&string(&item, "name"));
            write!(markup, r#"<option value="{name}">{name}</option>"#)
                .expect("write target option");
        }
        markup.push_str("</select></div>");
    } else if !has_doc {
        write!(markup, r#"<div class="explain-target"><span class="explain-target-label">{label}</span><code translate="no">{}</code></div>"#, lean_name(&target))
            .expect("write target");
    }
    if !is_report {
        markup.push_str(&group(
            "explain-language-switch",
            &labels.html("讲解语言"),
            "language",
            [("zh", &labels.html("中文")), ("en", &labels.html("英文"))],
        ));
    }
    if has_doc {
        markup.push_str(&group(
            "explain-layout-switch",
            &labels.html("阅读布局"),
            "layout",
            [
                ("read", &labels.html("单栏阅读")),
                ("compare", &labels.html("Lean 对照")),
            ],
        ));
    }
    markup.push_str(&group(
        "explain-pane-switch",
        &labels.html("显示的一侧"),
        "pane",
        [("lean", "Lean"), ("prose", &labels.html("讲解"))],
    ));
    panel.show(markup)?;
    if let Some(select) = panel.host.query_selector("#explain-target-select")? {
        select
            .unchecked_into::<HtmlSelectElement>()
            .set_value(&target);
    }
    panel.pressed("language", &string(view, "language"))?;
    panel.pressed(
        "layout",
        if flag(view, "compare") {
            "compare"
        } else {
            "read"
        },
    )?;
    panel.pressed("pane", &string(view, "pane"))
}

fn show_head(
    panel: &mut Panel,
    labels: Labels,
    view: &JsValue,
    run: &JsValue,
    sections: &[Section],
) -> Result<(), JsValue> {
    let explanation = get(view, "explanation");
    let status = string(&explanation, "status");
    let approved = status == "approved";
    let report = get(view, "report");
    let is_report = present(&report);
    let has_doc = present(&get(view, "document"));
    let can_delete =
        present(&explanation) && !is_report && !matches!(status.as_str(), "queued" | "running");
    if !has_doc && !approved && !can_delete {
        panel.show(String::new())?;
        return Ok(());
    }
    let mut markup = String::from(r#"<div class="explain-head-actions">"#);
    if flag(view, "canReturn") {
        let label = labels.html("返回阅读位置");
        write!(markup, r#"<button type="button" class="text-button explain-return" data-action="return" aria-label="{label}" title="{}">{}<span>{label}</span></button>"#,
            labels.html("回到跳转前的位置，和浏览器的后退一样"), icon("arrow-left"))
            .expect("write return button");
    }
    if has_doc {
        markup.push_str(&group(
            "explain-detail-switch",
            &labels.html("讲解详略"),
            "detail",
            [
                ("outline", &labels.html("概要")),
                ("steps", &labels.html("逐步")),
            ],
        ));
        write!(markup, r#"<label class="explain-sync"><input type="checkbox" id="explain-sync"><span>{}</span></label>"#, labels.html("同步滚动"))
            .expect("write scroll control");
        if sections.len() > 1 {
            let label = labels.html("证明目录");
            write!(markup, r#"<button type="button" class="icon-button explain-contents-button" data-action="contents" aria-haspopup="dialog" aria-label="{label}" title="{label}">{}<span>{label}</span></button>"#, icon("list"))
                .expect("write contents button");
        }
    }
    let download = if is_report {
        Some((string(&report, "href"), string(&report, "filename")))
    } else if approved {
        let query = UrlSearchParams::new()?;
        query.set("target", &string(view, "target"));
        query.set("language", &string(view, "language"));
        let id = encode_uri_component(&string(run, "id"));
        Some((
            format!("/api/runs/{id}/explanations/markdown?{}", query.to_string()),
            String::new(),
        ))
    } else {
        None
    };
    if let Some((href, filename)) = download {
        let label = labels.html("下载 Markdown");
        write!(markup, r#"<a class="icon-button" href="{}" download="{}" aria-label="{label}" title="{label}">{}</a>"#,
            esc(&href), esc(&filename), icon("download"))
            .expect("write download link");
    }
    if can_delete {
        let label = labels.html("删除讲解");
        write!(markup, r#"<button type="button" class="icon-button" data-action="delete" aria-label="{label}" title="{label}">{}</button>"#, icon("trash-2"))
            .expect("write delete button");
    }
    markup.push_str("</div>");
    panel.show(markup)?;
    panel.pressed(
        "detail",
        if string(view, "detail") == "outline" {
            "outline"
        } else {
            "steps"
        },
    )?;
    if let Some(sync) = panel.host.query_selector("#explain-sync")? {
        sync.unchecked_into::<HtmlInputElement>()
            .set_checked(flag(view, "sync"));
    }
    Ok(())
}

fn show_legend(
    panel: &mut Panel,
    labels: Labels,
    has_doc: bool,
    unexplained: usize,
) -> Result<(), JsValue> {
    panel
        .host
        .unchecked_ref::<HtmlElement>()
        .set_hidden(!has_doc);
    if !has_doc {
        panel.show(String::new())?;
        return Ok(());
    }
    let mut markup = format!(
        r#"<span class="explain-legend-item"><span class="lean-mark-sample is-step" aria-hidden="true">1</span>{}</span><span class="explain-legend-item"><span class="lean-mark-sample is-statement" aria-hidden="true"></span>{}</span>"#,
        labels.html("讲解步骤"),
        labels.html("由陈述讲解"),
    );
    if unexplained > 0 {
        let label = translate(
            labels.0,
            "没有单独讲解 ({0} 行)",
            &[&unexplained.to_string()],
        );
        write!(markup, r#"<span class="explain-legend-item"><span class="lean-mark-sample is-unexplained" aria-hidden="true"></span>{}</span>"#, esc(&label))
            .expect("write legend");
    }
    panel.show(markup)?;
    Ok(())
}

#[wasm_bindgen]
pub struct ExplanationChrome {
    labels: Labels,
    toolbar: Panel,
    head: Panel,
    legend: Panel,
    rail: Panel,
    dialog: Dialog,
    contents: Rc<Contents>,
    document: JsValue,
    unexplained: usize,
    _search: Listener,
}

#[wasm_bindgen]
impl ExplanationChrome {
    #[wasm_bindgen(constructor)]
    pub fn new(english: bool) -> Result<Self, JsValue> {
        let window = web_sys::window().ok_or("Missing explanation window")?;
        let document = window.document().ok_or("Missing explanation document")?;
        let host = |id| {
            document
                .get_element_by_id(id)
                .ok_or("Missing explanation control")
        };
        let dialog = host("explain-dialog")?;
        let labels = Labels(english);
        let prose = Prose::workbench(window, document.clone())?;
        let contents = Rc::new(Contents::new(dialog.clone(), labels, prose));
        let search = Listener::new(dialog.clone().into(), "input", {
            let contents = contents.clone();
            move |event| {
                if let Some(input) = event
                    .target()
                    .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
                    && input.type_() == "search"
                    && let Err(error) = contents.draw_list(&input.value())
                {
                    wasm_bindgen::throw_val(error);
                }
            }
        })?;
        Ok(Self {
            labels,
            toolbar: Panel::new(host("explain-toolbar")?),
            head: Panel::new(host("explain-prose-head")?),
            legend: Panel::new(host("explain-lean-legend")?),
            rail: Panel::new(host("explain-contents-rail")?),
            dialog: Dialog::new(dialog, labels, contents.clone()),
            contents,
            document: JsValue::UNDEFINED,
            unexplained: 0,
            _search: search,
        })
    }

    pub fn draw(&mut self, view: &JsValue) -> Result<(), JsValue> {
        let document = get(view, "document");
        self.set_document(&document);
        let overview = get(view, "overview");
        let targets = Array::from(&get(&overview, "targets"));
        show_toolbar(&mut self.toolbar, self.labels, view, &targets)?;
        show_head(
            &mut self.head,
            self.labels,
            view,
            &get(&overview, "run"),
            &self.contents.sections.borrow(),
        )?;
        show_legend(
            &mut self.legend,
            self.labels,
            present(&document),
            self.unexplained,
        )?;
        self.dialog
            .draw(view, &get(&overview, "generation"), &targets)
    }

    pub fn draw_contents(&mut self, document: &JsValue) -> Result<(), JsValue> {
        self.set_document(document);
        self.contents.draw_rail(&mut self.rail)
    }
}

impl ExplanationChrome {
    fn set_document(&mut self, document: &JsValue) {
        if Object::is(&self.document, document) {
            return;
        }
        self.document = document.clone();
        self.unexplained = self.contents.set_document(document);
    }
}
