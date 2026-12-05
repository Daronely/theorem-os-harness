use crate::{
    archive_chrome::render_archive_icons,
    archive_markup::icon,
    background_review::render_background_review,
    browser::{Listener, translated},
    markup_text::escape_html as escape,
};
use js_sys::{Array, Function, Reflect, encode_uri_component};
use std::{cell::RefCell, fmt::Write, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlElement};

fn field(value: &JsValue, key: &str) -> JsValue {
    if present(value) {
        Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn present(value: &JsValue) -> bool {
    !value.is_null() && !value.is_undefined()
}

fn uri(value: &str) -> String {
    escape(&String::from(encode_uri_component(value)))
}

struct View {
    root: HtmlElement,
    translate: Function,
    rich: Function,
    confirm: Function,
    english: bool,
    content: String,
    review: String,
    source: String,
    copied: Option<String>,
    copy_error: bool,
    copy_revision: u64,
}

#[wasm_bindgen]
pub struct ChatOriginalView {
    view: Rc<RefCell<View>>,
    _click: Listener,
}

#[wasm_bindgen]
impl ChatOriginalView {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        translate: Function,
        rich: Function,
        confirm: Function,
        english: bool,
    ) -> Result<Self, JsValue> {
        let view = Rc::new(RefCell::new(View {
            root: root.clone(),
            translate,
            rich,
            confirm,
            english,
            content: String::new(),
            review: String::new(),
            source: String::new(),
            copied: None,
            copy_error: false,
            copy_revision: 0,
        }));
        let state = Rc::downgrade(&view);
        let click = Listener::new(root.into(), "click", move |event| {
            let button = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok())
                .and_then(|target| target.closest("[data-chat-statement-copy]").ok().flatten());
            let (Some(_), Some(view)) = (button, state.upgrade()) else {
                return;
            };
            let (source, revision) = {
                let mut view = view.borrow_mut();
                view.copy_revision += 1;
                if view.copy_error {
                    view.copy_error = false;
                    let _ = view.draw_copy().and_then(|()| render_archive_icons());
                }
                (view.source.clone(), view.copy_revision)
            };
            let state = Rc::downgrade(&view);
            spawn_local(async move {
                let clipboard = web_sys::window().map(|window| window.navigator().clipboard());
                let ok = match clipboard.filter(|clipboard| !clipboard.is_undefined()) {
                    Some(clipboard) => JsFuture::from(clipboard.write_text(&source)).await.is_ok(),
                    None => false,
                };
                if let Some(view) = state.upgrade() {
                    let mut view = view.borrow_mut();
                    if view.copy_revision == revision && view.source == source {
                        if ok {
                            view.copied = Some(source);
                        }
                        view.copy_error = !ok;
                        let _ = view.draw_copy().and_then(|()| render_archive_icons());
                    }
                }
            });
        })?;
        Ok(Self {
            view,
            _click: click,
        })
    }

    pub fn update(&self, formalization: &JsValue, run: &JsValue) -> Result<(), JsValue> {
        self.view.borrow_mut().update(formalization, run)
    }
}

impl View {
    fn text(&self, key: &str) -> String {
        escape(&translated(&self.translate, key, &[]))
    }

    fn draw_copy(&self) -> Result<(), JsValue> {
        if let Some(button) = self.root.query_selector("[data-chat-statement-copy]")? {
            let copied = self.copied.as_deref() == Some(self.source.as_str());
            button.set_inner_html(&format!(
                "{}{}",
                icon(if copied { "check" } else { "copy" }),
                self.text(if copied {
                    "代码已复制"
                } else {
                    "复制代码"
                }),
            ));
        }
        if let Some(error) = self.root.query_selector("[data-chat-copy-error]")? {
            if self.copy_error {
                error.remove_attribute("hidden")?;
            } else {
                error.set_attribute("hidden", "")?;
            }
        }
        Ok(())
    }

    fn update(&mut self, formalization: &JsValue, run: &JsValue) -> Result<(), JsValue> {
        let report = field(formalization, "report");
        let compiled = field(formalization, "compiled");
        let run_formalization = field(run, "formalization");
        let review_mode = field(formalization, "reviewMode")
            .as_string()
            .or_else(|| field(&run_formalization, "reviewMode").as_string());
        let direct = review_mode.as_deref() == Some("direct")
            || field(&report, "semanticReview").as_string().as_deref() == Some("not-performed");
        let original = field(&report, "original")
            .as_string()
            .or_else(|| field(formalization, "original").as_string())
            .or_else(|| field(&run_formalization, "original").as_string())
            .unwrap_or_else(|| translated(&self.translate, "此题直接从 Lean 陈述开始。", &[]));
        let source = field(&report, "statement")
            .as_string()
            .or_else(|| field(&compiled, "source").as_string())
            .or_else(|| field(run, "source").as_string())
            .unwrap_or_default();
        if self.source != source {
            self.source = source;
            self.copy_error = false;
            self.copy_revision += 1;
        }

        let t = |key| self.text(key);
        let mut content = format!(
            r#"<div class="chat-original-content"><header class="chat-original-header"><h2>{}</h2>"#,
            t("原题与 Lean"),
        );
        if let Some(id) = field(formalization, "id")
            .as_string()
            .or_else(|| field(run, "formalizationId").as_string())
            .filter(|id| !id.is_empty())
        {
            let label = if !present(formalization) {
                "查看最新审核"
            } else if direct {
                "形式化详情"
            } else {
                "完整审核"
            };
            write!(content, r#"<a class="text-button" href="formalize.html?id={}" target="_blank" rel="noreferrer">{}{}</a>"#,
                uri(&id), t(label), icon("arrow-up-right")).unwrap();
        }
        content.push_str("</header>");
        if present(&report) || present(&compiled) || present(&run_formalization) {
            let confirmation = field(&run_formalization, "confirmation")
                .as_string()
                .or_else(|| field(formalization, "confirmation").as_string())
                .or_else(|| {
                    (present(&compiled)
                        && matches!(
                            field(formalization, "status").as_string().as_deref(),
                            Some("queued" | "running")
                        ))
                    .then(|| "pending".to_owned())
                });
            let verdict = if direct
                && matches!(confirmation.as_deref(), None | Some("automatic" | "manual"))
            {
                t("Lean 编译通过")
            } else {
                escape(
                    &self
                        .confirm
                        .call2(
                            &JsValue::UNDEFINED,
                            &confirmation.into(),
                            &review_mode.into(),
                        )?
                        .as_string()
                        .unwrap_or_default(),
                )
            };
            write!(
                content,
                r#"<p class="chat-statement-verdict">{verdict} {}</p>"#,
                t("Lean 验收证明的是这份陈述，不能替代对自然语言原意的核对。")
            )
            .unwrap();
        }
        write!(content, r#"<div data-chat-original-review hidden></div><div class="chat-original-columns"><section><h3>{}</h3><div class="chat-message-text" translate="no" data-chat-original-rich>{}</div></section><section><h3>{}</h3>"#,
            t("自然语言原题"), escape(&original), t("Lean 陈述")).unwrap();
        if self.source.is_empty() {
            write!(content, "<p>{}</p>", t("陈述尚未生成。")).unwrap();
        } else {
            write!(content, r#"<div class="chat-task-actions"><button type="button" class="text-button" data-chat-statement-copy></button><a class="text-button" data-chat-statement-download data-download-statement href="data:text/plain;charset=utf-8,{}" download="Formalization.lean">{}{}</a></div><p role="status" data-chat-copy-error hidden>{}</p><pre tabindex="0" translate="no"><code>{}</code></pre>"#,
                uri(&self.source), icon("download"), t("下载 Lean"), t("复制失败，请选择代码复制。"), escape(&self.source).replace('\r', "&#13;")).unwrap();
        }
        content.push_str("</section></div>");
        if present(&report) {
            self.report(&mut content, &report, &original, direct);
        }
        content.push_str("</div>");

        let mut review = field(formalization, "backgroundReview");
        if !present(&review) {
            review = field(&report, "backgroundReview");
        }
        let review = if present(&review) {
            format!(
                r#"<section class="explain-section background-review" data-background-review="{}">{}</section>"#,
                escape(&field(&review, "status").as_string().unwrap_or_default()),
                render_background_review(&review, false, self.english, &self.translate)
            )
        } else {
            String::new()
        };

        let replaced = self.content != content;
        if replaced {
            self.root.set_inner_html(&content);
            self.content = content;
            let rich = self.root.query_selector_all("[data-chat-original-rich]")?;
            for index in 0..rich.length() {
                if let Some(node) = rich.item(index) {
                    let text = node.text_content().unwrap_or_default();
                    self.rich.call2(&JsValue::UNDEFINED, &node, &text.into())?;
                }
            }
            self.draw_copy()?;
            render_archive_icons()?;
        }
        if (replaced || self.review != review)
            && let Some(panel) = self.root.query_selector("[data-chat-original-review]")?
        {
            panel.set_inner_html(&review);
            if review.is_empty() {
                panel.set_attribute("hidden", "")?;
            } else {
                panel.remove_attribute("hidden")?;
            }
            self.review = review;
        }
        Ok(())
    }

    fn report(&self, html: &mut String, report: &JsValue, original: &str, direct: bool) {
        let t = |key| self.text(key);
        let back = field(report, "backtranslation");
        if present(&back) {
            let mathematics = field(&back, "mathematics").as_string();
            write!(html, r#"<section class="chat-backtranslation"><h3>{}</h3><p class="chat-message-text" translate="no" data-chat-original-rich>{}</p>"#,
                t("独立回译"), escape(mathematics.as_deref().unwrap_or(original))).unwrap();
            for (key, label) in [("assumptions", "假设"), ("definitions", "定义")] {
                let values = field(&back, key).dyn_into::<Array>().unwrap_or_default();
                if values.length() > 0 {
                    write!(html, "<h4>{}</h4><ul>", t(label)).unwrap();
                    for value in values.iter().filter_map(|value| value.as_string()) {
                        write!(
                            html,
                            r#"<li translate="no" data-chat-original-rich>{}</li>"#,
                            escape(&value)
                        )
                        .unwrap();
                    }
                    html.push_str("</ul>");
                }
            }
            html.push_str("</section>");
        }
        let items = field(report, "correspondences")
            .dyn_into::<Array>()
            .unwrap_or_default();
        if direct && items.length() == 0 {
            return;
        }
        write!(
            html,
            r#"<section class="chat-correspondences"><h3>{}</h3>"#,
            t("具体对应关系")
        )
        .unwrap();
        if items.length() == 0 {
            write!(html, "<p>{}</p>", t("本次报告未记录逐项对应关系。")).unwrap();
        }
        for item in items.iter() {
            let relation = field(&item, "relation").as_string().unwrap_or_default();
            let label = match relation.as_str() {
                "direct" => t("直接对应"),
                "equivalent" => t("等价表达"),
                "unresolved" => t("待核对"),
                "mismatch" => t("不一致"),
                _ => String::new(),
            };
            let aspect = match field(&item, "aspect").as_string().as_deref() {
                Some("domains") => t("对象与类型"),
                Some("assumptions") => t("假设"),
                Some("conclusions") => t("结论"),
                Some("definitions") => t("定义"),
                Some("quantifierScope") => t("量词范围"),
                Some("instanceCoherence") => t("结构与实例"),
                _ => String::new(),
            };
            write!(html, r#"<article data-relation="{}"><header><strong>{aspect}</strong><span>{label}</span></header><div class="chat-original-columns"><blockquote translate="no" data-chat-original-rich>{}</blockquote><pre tabindex="0" translate="no"><code>{}</code></pre></div>"#,
                escape(&relation), escape(&field(&item, "original").as_string().unwrap_or_default()),
                escape(&field(&item, "leanText").as_string().unwrap_or_default()).replace('\r', "&#13;")).unwrap();
            let explanations = field(&item, "explanations")
                .dyn_into::<Array>()
                .unwrap_or_default();
            for explanation in explanations.iter().filter_map(|value| value.as_string()) {
                write!(
                    html,
                    r#"<p translate="no" data-chat-original-rich>{}</p>"#,
                    escape(&explanation)
                )
                .unwrap();
            }
            html.push_str("</article>");
        }
        html.push_str("</section>");
    }
}
