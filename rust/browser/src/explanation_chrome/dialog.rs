use super::{Contents, Labels, Panel, esc, flag, get, icon, icons, number, present, string};
use crate::workbench_messages::translate;
use js_sys::Array;
use std::{fmt::Write, rc::Rc};
use wasm_bindgen::JsValue;
use web_sys::Element;

pub(super) struct Dialog {
    panel: Panel,
    labels: Labels,
    contents: Rc<Contents>,
    busy: bool,
}

impl Dialog {
    pub(super) fn new(host: Element, labels: Labels, contents: Rc<Contents>) -> Self {
        Self {
            panel: Panel::new(host),
            labels,
            contents,
            busy: false,
        }
    }

    pub(super) fn draw(
        &mut self,
        view: &JsValue,
        generation: &JsValue,
        targets: &Array,
    ) -> Result<(), JsValue> {
        let labels = self.labels;
        let mode = string(view, "dialog");
        let markup = match mode.as_str() {
            "contents" if present(&get(view, "document")) => {
                let label = labels.html("标题或 Lean 名称");
                format!(
                    r#"<div class="explain-contents">{}<label class="explain-contents-search">{}<span class="sr-only">{label}</span><input type="search" placeholder="{label}"></label><div class="explain-contents-list"></div></div>"#,
                    header(labels, "证明目录"),
                    icon("search")
                )
            }
            "generate" if get(generation, "reason").is_undefined() => {
                generate(labels, view, generation, targets)
            }
            "cancel" => confirm(
                labels,
                "停止生成讲解？",
                "已用的 Token 不会退回；之后重新生成会从头开始。",
                "继续生成",
                "停止生成",
                "confirm-cancel",
                "square",
            ),
            "delete" => confirm(
                labels,
                "删除这份讲解？",
                "删除后无法恢复，需要重新生成。需要保留的话，请先下载 Markdown。",
                "取消",
                "删除讲解",
                "confirm-delete",
                "trash-2",
            ),
            _ => String::new(),
        };
        let rebuilt = self.panel.show(markup)?;
        if mode == "contents" {
            return self
                .contents
                .update_list(number(view, "readingSection"), rebuilt);
        }

        let busy = flag(view, "busy");
        if let Some(button) = self
            .panel
            .host
            .query_selector(".confirm-footer button:last-child")?
        {
            button.toggle_attribute_with_force("disabled", busy)?;
        }
        if (rebuilt || busy != self.busy)
            && let Some(state) = self.panel.host.query_selector("[data-generate-state]")?
        {
            state.set_inner_html(&if busy {
                r#"<span class="spinner"></span>"#.to_owned()
            } else {
                icon("play")
            });
            icons(&state)?;
        }
        self.busy = busy;
        if let Some(error) = self.panel.host.query_selector(".inline-error")? {
            let message = string(view, "error");
            error.toggle_attribute_with_force("hidden", message.is_empty())?;
            if error.text_content().as_deref() != Some(message.as_str()) {
                error.set_text_content(Some(&message));
            }
        }
        Ok(())
    }
}

const ERROR: &str = r#"<div class="inline-error" role="alert" hidden></div>"#;

fn header(labels: Labels, title: &str) -> String {
    let close = labels.html("关闭");
    format!(
        r#"<header class="confirm-heading"><h2 id="explain-dialog-heading">{}</h2><button type="button" class="icon-button" data-action="close-dialog" aria-label="{close}" title="{close}">{}</button></header>"#,
        labels.html(title),
        icon("x")
    )
}

fn cancel_button(labels: Labels, label: &str) -> String {
    format!(
        r#"<button type="button" class="button" data-action="close-dialog">{}</button>"#,
        labels.html(label)
    )
}

fn confirm(
    labels: Labels,
    title: &str,
    notice: &str,
    cancel: &str,
    action_label: &str,
    action: &str,
    image: &str,
) -> String {
    format!(
        r#"{}<div class="confirm-content"><p class="confirmation-notice">{}</p>{ERROR}</div><footer class="confirm-footer">{}<button type="button" class="button button-destructive" data-action="{action}">{}<span>{}</span></button></footer>"#,
        header(labels, title),
        labels.html(notice),
        cancel_button(labels, cancel),
        icon(image),
        labels.html(action_label)
    )
}

fn hours(labels: Labels, seconds: u32) -> String {
    match seconds {
        0 => labels.text("不限"),
        3600.. => translate(
            labels.0,
            "约 {0} 小时",
            &[&format!("{:.1}", seconds as f64 / 3600.0)],
        ),
        _ => translate(
            labels.0,
            "约 {0} 分钟",
            &[&(seconds as f64 / 60.0).round().max(1.0).to_string()],
        ),
    }
}

fn tokens(labels: Labels, value: u32) -> String {
    let scaled = |divisor| value as f64 / divisor;
    match (labels.0, value) {
        (true, 1_000_000..) => format!("{:.1}M", scaled(1_000_000.0)),
        (true, 10_000..) => format!("{}K", scaled(1000.0).round()),
        (false, 100_000_000..) => format!("{:.1} 亿", scaled(100_000_000.0)),
        (false, 1_000_000..) => format!("{} 万", scaled(10_000.0).round()),
        (false, 10_000..) => {
            let text = format!("{:.1}", scaled(10_000.0));
            format!("{} 万", text.strip_suffix(".0").unwrap_or(&text))
        }
        _ => value.to_string(),
    }
}

fn limit(max: u32) -> f64 {
    if max == 0 {
        f64::INFINITY
    } else {
        f64::from(max)
    }
}

fn generate(labels: Labels, view: &JsValue, generation: &JsValue, targets: &Array) -> String {
    let target = string(view, "target");
    let declarations = targets
        .iter()
        .find(|item| string(item, "name") == target)
        .and_then(|item| number(&item, "declarations"))
        .unwrap_or(1);
    let language = string(view, "language");
    let model = string(generation, "model");
    let effort = string(generation, "effort");
    let effort = labels.text(match effort.as_str() {
        "none" => "不设置",
        "low" => "低",
        "medium" => "中",
        "high" => "高",
        "xhigh" => "很高",
        "max" => "最高",
        _ => &effort,
    });
    let max_seconds = number(generation, "maxRunSeconds").unwrap_or_default();
    let max_tokens = number(generation, "maxTotalTokens").unwrap_or_default();
    let reference = get(generation, "reference");
    let reference_decls = number(&reference, "declarations").unwrap_or_default();
    let reference_seconds = number(&reference, "seconds").unwrap_or_default();
    let reference_tokens = number(&reference, "tokens").unwrap_or_default();
    let scale = f64::from(declarations.max(1)) / f64::from(reference_decls.max(1));
    let est = |value, max| (f64::from(value) * scale).round().min(limit(max)) as u32;
    let budget = translate(
        labels.0,
        "{0} · {1} Token",
        &[
            &hours(labels, max_seconds),
            &if max_tokens == 0 {
                labels.text("不限")
            } else {
                tokens(labels, max_tokens)
            },
        ],
    );
    let facts = [
        (
            "讲解语言",
            labels.text(if language == "zh" { "中文" } else { "英文" }),
            false,
        ),
        ("模型", format!("{model} · {effort}"), true),
        (
            "预计时间",
            hours(labels, est(reference_seconds, max_seconds)),
            false,
        ),
        (
            "预计 Token",
            tokens(labels, est(reference_tokens, max_tokens)),
            true,
        ),
        ("上限", budget, false),
    ];
    let mut markup = format!(
        r#"<form id="explain-generate-form" method="dialog">{}<div class="confirm-content"><p class="confirm-title" translate="no">{}</p><dl class="facts explain-dialog-facts">"#,
        header(labels, "生成证明讲解"),
        esc(&target)
    );
    for (label, value, mono) in facts {
        let class = if mono { r#" class="mono""# } else { "" };
        write!(
            markup,
            "<div><dt>{}</dt><dd{class}>{}</dd></div>",
            labels.html(label),
            esc(&value)
        )
        .expect("write generation fact");
    }
    let note = translate(
        labels.0,
        "按 {0} 个声明估算：参考运行 {1} 个声明用了{2}和 {3} Token。实际用量取决于证明长度和审核轮数。",
        &[
            &declarations.to_string(),
            &reference_decls.to_string(),
            &hours(labels, reference_seconds),
            &tokens(labels, reference_tokens),
        ],
    );
    write!(
        markup,
        r#"</dl><p class="field-note explain-dialog-note">{}</p>"#,
        esc(&note)
    )
    .expect("write reference note");
    let key = string(generation, "key");
    if key == "required" {
        markup.push_str(r#"<label for="explain-api-key">API Key</label><input id="explain-api-key" name="apiKey" type="password" autocomplete="off" spellcheck="false" required minlength="8" maxlength="4096">"#);
    }
    let key_note = match key.as_str() {
        "required" => "只用于这次生成，不会保存。",
        "saved" => "使用账号里保存的 API Key。",
        _ => "使用服务提供的 API Key。",
    };
    write!(
        markup,
        r#"<p class="field-note">{}</p><p class="confirmation-notice">{}</p>{ERROR}</div><footer class="confirm-footer">{}<button type="submit" class="button button-primary"><span data-generate-state></span><span>{}</span></button></footer></form>"#,
        labels.html(key_note),
        labels.html("生成在服务器上进行，可以关闭页面。达到上限或中途停止时，已用的 Token 不会退回。"),
        cancel_button(labels, "取消"),
        labels.html("开始生成")
    ).expect("write generation controls");
    markup
}
