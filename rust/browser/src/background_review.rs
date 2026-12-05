use crate::browser_translate::translated;
use js_sys::{Array, Function, JsString, Object, Reflect, RegExp};
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};

fn field(value: &JsValue, name: &str) -> JsValue {
    Reflect::get(value, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn string(value: &JsValue, name: &str) -> String {
    field(value, name).as_string().unwrap_or_default()
}

fn escape(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(ch),
        }
    }
    output
}

fn status_label(status: &str) -> &str {
    match status {
        "queued" => "后台审核排队中",
        "running" => "后台审核中",
        "approved" => "后台审核通过",
        "changes_requested" => "后台审核：需修改",
        "unknown" => "后台审核：不确定",
        "error" => "后台审核失败",
        "cancelled" => "后台审核已取消",
        "interrupted" => "后台审核已中断",
        _ => status,
    }
}

fn status_tone(status: &str) -> &str {
    match status {
        "approved" => "passed",
        "changes_requested" | "error" => "failed",
        _ => "warning",
    }
}

fn reason_label(reason: &str) -> &str {
    match reason {
        "formalization_time_limit" | "formalization_audit_time_limit" | "formalization_timeout" => {
            "后台审核已达到设置的时间上限。"
        }
        "formalization_token_limit"
        | "formalization_audit_token_limit"
        | "math_total_token_limit" => "后台审核已用完设置的 Token 预算。",
        "formalization_audit_queue_full" => "后台审核队列已满，已编译代码仍可使用。",
        _ => "后台审核未完成，已编译代码仍可使用。",
    }
}

fn aspect_label(aspect: &str) -> &str {
    match aspect {
        "domains" => "对象与取值范围",
        "assumptions" => "假设",
        "conclusions" => "结论",
        "definitions" => "用到的定义",
        "quantifierScope" => "量词范围",
        "instanceCoherence" => "类型类实例",
        _ => aspect,
    }
}

fn foreign_language(summary: &str, issues: &Array, english: bool) -> Option<&'static str> {
    let han = RegExp::new(r"\p{Script=Han}", "gu");
    let mut han_count = 0;
    let mut latin_count = 0;
    let mut count = |text: &str| {
        han_count += JsString::from(text)
            .match_(&han)
            .map_or(0, |matches| matches.unchecked_into::<Array>().length());
        latin_count += text.bytes().filter(u8::is_ascii_alphabetic).count();
    };
    count(summary);
    for issue in issues.iter() {
        count(&string(&issue, "explanation"));
    }
    let han_count = han_count as usize;
    if !english && latin_count >= 40 && han_count * 20 < latin_count {
        Some("en")
    } else if english && han_count >= 20 && han_count > latin_count {
        Some("zh")
    } else {
        None
    }
}

fn pending(status: &str) -> bool {
    matches!(status, "queued" | "running")
}

#[wasm_bindgen]
pub fn background_review_pending(review: &JsValue) -> bool {
    pending(&string(review, "status"))
}

#[wasm_bindgen]
pub fn render_background_review(
    review: &JsValue,
    compact: bool,
    english: bool,
    translate: &Function,
) -> String {
    if review.is_undefined() || review.is_null() {
        return String::new();
    }
    let t = |key: &str| escape(&translated(translate, key, &[]));
    let status = string(review, "status");
    let reason = string(review, "reason");
    let result = field(&field(review, "result"), "review");
    let summary = string(&result, "summary");
    let issues = field(&result, "issues")
        .dyn_into::<Array>()
        .unwrap_or_default();
    let language = foreign_language(&summary, &issues, english);
    let lang = language.map_or_else(String::new, |language| format!(r#" lang="{language}""#));
    let mut html = String::new();

    if !compact {
        write!(
            html,
            r#"<header class="explain-section-head"><h3>{}</h3>"#,
            t("后台单次审核"),
        )
        .unwrap();
    }
    write!(
        html,
        r#"<p role="status" aria-live="polite" aria-atomic="true" class="background-review-status"><strong class="badge {}">{}</strong>"#,
        status_tone(&status),
        t(status_label(&status)),
    )
    .unwrap();
    if let Some(language) = language {
        write!(
            html,
            r#"<span class="source-language" data-source-language="{language}">{}</span>"#,
            t(if language == "en" {
                "英文原文"
            } else {
                "中文原文"
            }),
        )
        .unwrap();
    }
    html.push_str("</p>");

    if compact {
        if pending(&status) {
            write!(html, "<p>{}</p>", t("代码已可使用，审核在后台同步进行。")).unwrap();
        }
        if !reason.is_empty() {
            write!(html, "<p>{}</p>", t(reason_label(&reason))).unwrap();
        }
        if !summary.is_empty() {
            write!(html, r#"<p translate="no"{lang}>{}</p>"#, escape(&summary)).unwrap();
        }
        return html;
    }

    write!(
        html,
        r#"<p class="formal-lead">{}</p></header>"#,
        t("一个独立会话核对原题与已编译的 Lean 陈述，代码下载和证明可继续使用。"),
    )
    .unwrap();
    if !summary.is_empty() {
        write!(
            html,
            r#"<p class="explain-rich" translate="no"{lang}>{}</p>"#,
            escape(&summary),
        )
        .unwrap();
    }
    if !reason.is_empty() {
        write!(
            html,
            r#"<p class="formal-note">{}</p>"#,
            t(reason_label(&reason))
        )
        .unwrap();
    }
    if let Ok(checks) = field(&result, "checks").dyn_into::<Object>() {
        html.push_str(r#"<ul class="formal-checks">"#);
        for entry in Object::entries(&checks).iter() {
            let entry: Array = entry.unchecked_into();
            let aspect = entry.get(0).as_string().unwrap_or_default();
            let (tone, label) = if entry.get(1).as_bool() == Some(true) {
                ("passed", "通过")
            } else {
                ("failed", "未通过")
            };
            write!(
                html,
                r#"<li><span>{}</span><span class="badge {tone}">{}</span></li>"#,
                t(aspect_label(&aspect)),
                t(label),
            )
            .unwrap();
        }
        html.push_str("</ul>");
    }
    for issue in issues.iter() {
        let aspect = string(&issue, "aspect");
        write!(
            html,
            r#"<article class="formal-item" data-background-review-issue="{}"><h4>{}</h4><p class="formal-label">{}</p><blockquote translate="no">{}</blockquote><p class="formal-label">{}</p><pre tabindex="0" translate="no"><code>{}</code></pre><p class="explain-rich" translate="no"{lang}>{}</p></article>"#,
            escape(&aspect),
            t(aspect_label(&aspect)),
            t("原题片段"),
            escape(&string(&issue, "originalFragment")),
            t("Lean 片段"),
            escape(&string(&issue, "leanFragment")),
            escape(&string(&issue, "explanation")),
        )
        .unwrap();
    }
    html
}
