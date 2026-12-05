use crate::{
    archive_chrome::lucide_icon,
    browser_translate::translated,
    markup_text::escape_html as escape,
    source_diff::{self, Comparison, Status},
    source_diff_markup::append_rows,
};
use js_sys::{Function, JsString, Reflect, RegExp};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, HtmlButtonElement, HtmlElement, UrlSearchParams};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum View {
    Proof,
    Input,
    Diff,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Presentation {
    run: String,
    proof_label: String,
    view: View,
    verified: bool,
    status: String,
    explain_run: Option<String>,
    origin: Option<String>,
    folded: bool,
}

struct Diff {
    before: JsString,
    after: JsString,
    folded: bool,
    comparison: Comparison,
}

struct Mounted {
    panel: Element,
    chrome: Element,
    body: Element,
    presentation: Option<Presentation>,
    source: Option<JsString>,
    has_proof: bool,
    diff: bool,
}

#[wasm_bindgen]
pub struct WorkbenchRunSource {
    translate: Function,
    normalize_lines: RegExp,
    mounted: Option<Mounted>,
    run: String,
    diff: Option<Diff>,
    change: usize,
}

#[wasm_bindgen]
impl WorkbenchRunSource {
    #[wasm_bindgen(constructor)]
    pub fn new(translate: Function) -> Self {
        Self {
            translate,
            normalize_lines: RegExp::new(r"\r\n?", "g"),
            mounted: None,
            run: String::new(),
            diff: None,
            change: 0,
        }
    }

    pub fn detach(&mut self) {
        if let Some(view) = self.mounted.take() {
            view.chrome.remove();
            view.body.remove();
        }
    }

    pub fn reset_navigation(&mut self) {
        self.change = 0;
    }

    pub fn render(
        &mut self,
        panel: Element,
        presentation: &str,
        before: JsString,
        after: JsString,
    ) -> Result<(), JsValue> {
        let props: Presentation = serde_json::from_str(presentation)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        if self.run != props.run {
            self.run.clone_from(&props.run);
            self.reset_navigation();
            self.diff = None;
        }
        if !self
            .mounted
            .as_ref()
            .is_some_and(|view| view.panel.is_same_node(Some(&panel)))
        {
            self.detach();
            self.mounted = Some(Mounted::new(panel)?);
        }
        let view = self.mounted.as_mut().expect("mounted source reader");
        let has_proof = after.length() > 0;
        let showing_proof = has_proof && props.view != View::Input;
        let diff = has_proof && props.view == View::Diff;
        let previous = view.presentation.as_ref();
        if previous != Some(&props) || view.has_proof != has_proof {
            render_chrome(
                &view.chrome,
                &props,
                has_proof,
                showing_proof,
                &self.translate,
            )?;
        }
        if diff {
            let new_sources = self
                .diff
                .as_ref()
                .is_none_or(|saved| saved.before != before || saved.after != after);
            if new_sources {
                self.change = 0;
            }
            let compare = new_sources
                || self
                    .diff
                    .as_ref()
                    .is_some_and(|saved| saved.folded != props.folded);
            if compare {
                self.diff = Some(Diff {
                    comparison: source_diff::compare(
                        &String::from(&before),
                        &String::from(&after),
                        props.folded,
                        false,
                    ),
                    before,
                    after,
                    folded: props.folded,
                });
            }
            if !view.diff || compare || previous != Some(&props) {
                let comparison = &self.diff.as_ref().expect("source comparison").comparison;
                render_diff(&view.body, &props, comparison, &self.translate)?;
            }
            view.source = None;
        } else {
            if view.diff || previous.is_none() {
                let label = text(&self.translate, "Lean 源码", &[]);
                view.body.set_inner_html(&format!(
                    r#"<div class="source-reader"></div><div class="code-scroll source-code-grid" tabindex="0" aria-label="{label}"><pre class="source-line-numbers" aria-hidden="true"></pre><pre class="source-code"><code></code></pre></div>"#
                ));
            }
            let source = if showing_proof { after } else { before };
            let source = source.replace_by_pattern(&self.normalize_lines, "\n");
            if view.source.as_ref() != Some(&source) {
                let count = String::from(&source)
                    .bytes()
                    .filter(|&byte| byte == b'\n')
                    .count();
                let numbers = (1..=count + 1)
                    .map(|line| line.to_string())
                    .collect::<Vec<_>>()
                    .join("\n");
                view.body
                    .query_selector(".source-line-numbers")?
                    .ok_or("Missing line numbers")?
                    .set_text_content(Some(&numbers));
                let code = view
                    .body
                    .query_selector(".source-code code")?
                    .ok_or("Missing code view")?;
                // Set the original browser string so editor and search offsets stay in UTF-16.
                Reflect::set(&code, &"textContent".into(), &source)?;
                view.source = Some(source);
            }
        }
        view.diff = diff;
        view.has_proof = has_proof;
        view.presentation = Some(props);
        Ok(())
    }

    pub fn navigate(&mut self, move_by: i32, align: bool) -> Result<(), JsValue> {
        let Some(view) = self.mounted.as_ref() else {
            return Ok(());
        };
        let Some(scroll) = view
            .body
            .query_selector(".diff-scroll")?
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        else {
            return Ok(());
        };
        let changes = scroll.query_selector_all("[data-change-start]")?;
        let total = changes.length() as usize;
        self.change = self
            .change
            .saturating_add_signed(move_by as isize)
            .min(total.saturating_sub(1));
        for (selector, disabled) in [
            ("[data-action=diff-prev]", self.change == 0),
            ("[data-action=diff-next]", self.change + 1 >= total),
        ] {
            let button: HtmlButtonElement = view
                .body
                .query_selector(selector)?
                .ok_or("Missing diff navigation button")?
                .unchecked_into();
            button.set_disabled(disabled);
        }
        let position = if total == 0 { 0 } else { self.change + 1 };
        view.body
            .query_selector("#diff-position")?
            .ok_or("Missing diff position")?
            .set_text_content(Some(&format!("{position}/{total}")));
        let selected = changes
            .item(self.change as u32)
            .and_then(|node| node.dyn_into::<Element>().ok());
        if let Some(previous) = scroll.query_selector(".diff-change-current")? {
            previous.class_list().remove_1("diff-change-current")?;
        }
        if let Some(row) = selected {
            row.class_list().add_1("diff-change-current")?;
            if move_by != 0 || align {
                let height = scroll
                    .query_selector("thead")?
                    .map_or(0., |head| head.get_bounding_client_rect().height());
                let offset = row.get_bounding_client_rect().top()
                    - scroll.get_bounding_client_rect().top()
                    - height;
                scroll.set_scroll_top((f64::from(scroll.scroll_top()) + offset) as i32);
            }
        }
        Ok(())
    }
}

impl Mounted {
    fn new(panel: Element) -> Result<Self, JsValue> {
        let document = panel.owner_document().ok_or("Missing source document")?;
        let chrome = document.create_element("div")?;
        let body = document.create_element("div")?;
        for region in [&chrome, &body] {
            region.set_class_name("run-source-region");
            panel.append_child(region)?;
        }
        Ok(Self {
            panel,
            chrome,
            body,
            presentation: None,
            source: None,
            has_proof: false,
            diff: false,
        })
    }
}

fn text(translate: &Function, key: &str, args: &[&str]) -> String {
    escape(&translated(translate, key, args))
}

fn markup(element: &Element, html: &str) -> Result<(), JsValue> {
    element.set_inner_html(html);
    let document = element.owner_document().ok_or("Missing source document")?;
    let icons = element.query_selector_all("i[data-source-icon]")?;
    for index in 0..icons.length() {
        let icon: Element = icons
            .item(index)
            .ok_or("Missing source icon")?
            .unchecked_into();
        if let Some(name) = icon.get_attribute("data-source-icon")
            && let Some(svg) = lucide_icon(&document, &name)?
        {
            svg.class_list().add_1(&format!("lucide-{name}"))?;
            icon.replace_with_with_node_1(&svg)?;
        }
    }
    Ok(())
}

fn button(action: &str, icon: &str, label: &str) -> String {
    format!(
        r#"<button type="button" class="icon-button" data-action="{action}" aria-label="{label}" title="{label}"><i data-source-icon="{icon}"></i></button>"#
    )
}

fn render_chrome(
    root: &Element,
    props: &Presentation,
    has_proof: bool,
    showing_proof: bool,
    translate: &Function,
) -> Result<(), JsValue> {
    let input = translated(translate, "原始题目", &[]);
    let mut html = String::from(r#"<div class="panel-topline source-topline">"#);
    if has_proof {
        write!(
            html,
            r#"<div class="source-switch" role="group" aria-label="{}">"#,
            text(translate, "源码版本", &[])
        )
        .unwrap();
        for (view, id, label) in [
            (View::Proof, "proof", escape(&props.proof_label)),
            (View::Input, "input", escape(&input)),
            (View::Diff, "diff", text(translate, "差异对比", &[])),
        ] {
            write!(html, r#"<button type="button" data-source-view="{id}" aria-pressed="{}">{label}</button>"#, props.view == view).unwrap();
        }
        html.push_str("</div>");
    } else {
        html.push_str("<h3>Submission.lean</h3>");
    }
    html.push_str(r#"<div class="source-actions">"#);
    if let Some(run) = &props.explain_run {
        let params = UrlSearchParams::new()?;
        params.set("run", run);
        let params = String::from(params.to_string());
        write!(html, r#"<a class="text-button" data-proof-explanation href="explain.html?{}" target="_blank" rel="noopener"><i data-source-icon="book-open"></i>{}</a>"#,
            escape(&params), text(translate,"Lean → 自然语言",&[])).unwrap();
    }
    let copy = text(
        translate,
        "复制{0}",
        &[if showing_proof {
            &props.proof_label
        } else {
            &input
        }],
    );
    html.push_str(&button("copy-source", "copy", &copy));
    if showing_proof {
        html.push_str(&button(
            "download-proof",
            "download",
            &text(translate, "下载 Lean", &[]),
        ));
    }
    let (tone, icon) = match (showing_proof, props.verified) {
        (true, true) => (" verified", "circle-check"),
        (true, false) => (" candidate", "file-code-2"),
        (false, _) => ("", "clock-3"),
    };
    write!(html, r#"</div></div><div class="source-status{tone}"><span><i data-source-icon="{icon}"></i>{}</span>"#, escape(&props.status)).unwrap();
    if let Some(origin) = &props.origin {
        write!(
            html,
            r#"<span class="source-origin">{}</span>"#,
            escape(origin)
        )
        .unwrap();
    }
    html.push_str("</div>");
    markup(root, &html)
}

fn render_diff(
    root: &Element,
    props: &Presentation,
    comparison: &Comparison,
    translate: &Function,
) -> Result<(), JsValue> {
    let input = text(translate, "原始题目", &[]);
    let proof = escape(&props.proof_label);
    let mut html = format!(
        r#"<div class="diff-heading"><span>{input}</span><i data-source-icon="arrow-right"></i><span>{proof}</span></div>"#
    );
    let (state, icon, label) = match comparison.status {
        Status::Identical => (
            "identical",
            "check-check",
            if comparison.line_endings_changed {
                "仅换行格式不同"
            } else {
                "源码内容相同"
            },
        ),
        Status::Unavailable => ("unavailable", "file-code-2", "差异过多，无法生成对比"),
        Status::Ready => ("", "", ""),
    };
    if comparison.status != Status::Ready {
        write!(html, r#"<div class="empty-state diff-{state}" role="status"><i data-source-icon="{icon}"></i><p>{}</p></div>"#, text(translate, label, &[])).unwrap();
        return markup(root, &html);
    }
    let added = comparison.added;
    let removed = comparison.removed;
    let checked = if props.folded { " checked" } else { "" };
    write!(html, r#"<div class="diff-toolbar"><div class="diff-counts">
<span class="diff-count-added" aria-label="{}">+{added}</span><span class="diff-count-removed" aria-label="{}">-{removed}</span>
</div><label class="diff-toggle"><input type="checkbox" id="diff-changes-only"{checked}><span>{}</span></label>
<div class="diff-navigation">{}<span id="diff-position" class="mono" aria-live="polite"></span>{}</div>
<span class="diff-scroll-hint" role="note"><i data-source-icon="arrow-left-right"></i><span>{}</span></span></div>
<div class="diff-scroll" tabindex="0" aria-label="{}"><table class="diff-table"><caption class="sr-only">{}</caption>
<thead><tr><th scope="col">{}</th><th scope="col">{}</th><th scope="col">{}</th></tr></thead><tbody>"#,
        text(translate, "新增 {0} 行", &[&added.to_string()]), text(translate, "删除 {0} 行", &[&removed.to_string()]),
        text(translate, "折叠未改动", &[]),
        button("diff-prev", "chevron-up", &text(translate,"上一处更改",&[])),
        button("diff-next", "chevron-down", &text(translate,"下一处更改",&[])),
        text(translate, "长行可左右滑动查看", &[]), text(translate, "源码差异对比", &[]),
        text(translate, "原始题目与{0}的逐行差异", &[&props.proof_label]), text(translate, "原始", &[]),
        text(translate, if props.verified { "验收" } else { "候选" }, &[]), text(translate, "源码", &[])).unwrap();
    append_rows(&mut html, &comparison.rows, translate);
    html.push_str("</tbody></table></div>");
    if comparison.omitted_lines > 0 {
        write!(
            html,
            r#"<p class="diff-truncated" role="status">{}</p>"#,
            text(
                translate,
                "另有 {0} 行未展示",
                &[&comparison.omitted_lines.to_string()]
            )
        )
        .unwrap();
    }
    markup(root, &html)
}
