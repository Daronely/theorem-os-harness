use crate::{
    archive_chrome::lucide_icon,
    browser_translate::translated,
    markup_text::escape_html as escape,
    rich_prose::whitespace,
    source_diff::{self, LineKind, Row, Status},
    workbench_lean_feedback::{
        Mark, Marks, Severity, trajectory_check_marks, workbench_trajectory_feedback,
    },
};
use js_sys::{Array, Function};
use std::fmt::Write;
use wasm_bindgen::prelude::*;

struct Labels<'a>(&'a Function);

impl Labels<'_> {
    fn text(&self, key: &str) -> String {
        self.args(key, &[])
    }

    fn count(&self, key: &str, count: impl std::fmt::Display) -> String {
        self.args(key, &[&count.to_string()])
    }

    fn args(&self, key: &str, args: &[&str]) -> String {
        escape(&translated(self.0, key, args))
    }
}

fn icon(name: &str) -> String {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| lucide_icon(&document, name).ok().flatten())
        .map_or_else(String::new, |svg| svg.outer_html())
}

fn note(text: &str) -> String {
    format!(r#"<p class="trajectory-note">{text}</p>"#)
}

fn saved_line_count(source: &str) -> u32 {
    source.split_terminator('\n').count().max(1) as u32
}

fn normalize(source: &str) -> String {
    source.replace("\r\n", "\n").replace('\r', "\n")
}

#[wasm_bindgen]
pub fn workbench_trajectory_source_pending(
    error: Option<String>,
    key: &str,
    translate: &Function,
) -> String {
    let t = Labels(translate);
    if let Some(error) = error {
        return format!(
            r#"<p class="trajectory-error" role="status">{} <button type="button" class="text-button" data-source-retry data-focus-key="{}-retry">{}</button></p>"#,
            t.args("读取失败：{0}", &[&error]),
            escape(key),
            t.text("重试"),
        );
    }
    format!(
        r#"<div class="skeleton-block" aria-busy="true"><span class="skeleton-code trajectory-skeleton-code" aria-hidden="true"><i></i><i></i><i></i><i></i><i></i></span><p class="trajectory-loading">{}</p></div>"#,
        t.text("正在读取…"),
    )
}

struct Diagnostics {
    error: String,
    warning: String,
    feedback: String,
}

impl Diagnostics {
    fn new(t: &Labels) -> Self {
        Self {
            error: icon("circle-alert"),
            warning: icon("triangle-alert"),
            feedback: format!(
                r#"<button type="button" class="text-button" data-marks-feedback>{}</button>"#,
                t.text("看 Lean 反馈")
            ),
        }
    }

    fn summary(&self, html: &mut String, marks: &Marks, key: &str, t: &Labels) {
        if marks.lines.is_empty() && marks.elsewhere == 0 {
            return;
        }
        html.push_str(r#"<div class="trajectory-marks-summary" data-marks-summary>"#);
        if let Some((_, first)) = marks.lines.first_key_value() {
            let warning = first[0].severity == Severity::Warning;
            let (icon, title) = if warning {
                (&self.warning, "Lean 警告在")
            } else {
                (&self.error, "Lean 报错在")
            };
            let _ = write!(html, "<p>{icon}<span>{}</span>", t.text(title));
            let key = escape(key);
            const CHIPS: usize = 12;
            for line in marks.lines.keys().take(CHIPS) {
                let _ = write!(
                    html,
                    r#"<button type="button" class="text-button" data-marks-line="{line}" data-focus-key="{key}-marks-{line}">{}</button>"#,
                    t.count("第 {0} 行", line),
                );
            }
            if marks.lines.len() > CHIPS {
                let _ = write!(
                    html,
                    "<span>{}</span>",
                    t.count("等 {0} 行", marks.lines.len())
                );
            }
            html.push_str("</p>");
        }
        if marks.elsewhere > 0 {
            let _ = write!(
                html,
                r#"<p class="trajectory-note">{} {}</p>"#,
                t.count(
                    "另有 {0} 条报错对不上这一版的代码行，在完整反馈里",
                    marks.elsewhere
                ),
                self.feedback,
            );
        }
        html.push_str("</div>");
    }

    fn inline(&self, html: &mut String, line: u64, marks: &[Mark], t: &Labels) {
        let _ = write!(
            html,
            r#"<span class="lean-marks" data-marks="{line}" tabindex="-1">"#
        );
        for mark in marks {
            let (severity, icon, title) = if mark.severity == Severity::Error {
                ("error", &self.error, "第 {0} 行 · Lean 报错")
            } else {
                ("warning", &self.warning, "第 {0} 行 · Lean 警告")
            };
            let _ = write!(
                html,
                r#"<span class="lean-mark" data-severity="{severity}"><span class="lean-mark-title">{icon}{}</span>"#,
                t.count(title, line),
            );
            for row in &mark.lines {
                let row = if row.is_empty() { " " } else { row };
                let _ = write!(
                    html,
                    r#"<span class="lean-mark-row">{}</span>"#,
                    escape(row)
                );
            }
            if mark.more > 0 {
                let _ = write!(
                    html,
                    r#"<span class="lean-mark-row lean-mark-more">{} {}</span>"#,
                    t.count("还有 {0} 行", mark.more),
                    self.feedback,
                );
            }
            html.push_str("</span>");
        }
        html.push_str("</span>");
    }
}

fn gutter(html: &mut String, source: &str, marks: &Marks, guiding: bool, key: &str, t: &Labels) {
    if guiding {
        let _ = write!(
            html,
            r#"<div class="trajectory-line-numbers trajectory-gutter" role="group" aria-label="{}">"#,
            t.text("行号：把一行加入指导"),
        );
    } else {
        html.push_str(r#"<pre class="trajectory-line-numbers" aria-hidden="true">"#);
    }
    let mut can_tab = true;
    let key = escape(key);
    for (index, raw) in source.split('\n').enumerate() {
        let line = index as u64 + 1;
        let items = marks.lines.get(&line);
        let marked = if items.is_some() { " data-marked" } else { "" };
        let rows = items.map_or(0, |items| {
            items
                .iter()
                .map(|item| 1 + item.lines.len() + usize::from(item.more > 0))
                .sum()
        });
        if guiding {
            if raw.trim_matches(whitespace).is_empty() {
                let _ = write!(html, r#"<span aria-hidden="true"{marked}>{line}</span>"#);
            } else {
                let label = t.count("把第 {0} 行加入指导", line);
                let tabindex = if std::mem::take(&mut can_tab) { 0 } else { -1 };
                let _ = write!(
                    html,
                    r#"<button type="button" tabindex="{tabindex}" data-line="{line}" data-focus-key="{key}-guide-{line}"{marked} title="{label}" aria-label="{label}">{line}</button>"#,
                );
            }
            for _ in 0..rows {
                html.push_str(r#"<span aria-hidden="true"></span>"#);
            }
        } else {
            if index > 0 {
                html.push('\n');
            }
            if items.is_some() {
                let _ = write!(
                    html,
                    r#"<span class="trajectory-line-marked">{line}</span>"#
                );
            } else {
                let _ = write!(html, "{line}");
            }
            for _ in 0..rows {
                html.push_str("\n ");
            }
        }
    }
    html.push_str(if guiding { "</div>" } else { "</pre>" });
}

#[wasm_bindgen]
pub fn workbench_trajectory_source_code(
    source: Option<String>,
    file: &str,
    checks: &Array,
    failed: Option<Vec<String>>,
    guiding: bool,
    key: &str,
    translate: &Function,
) -> Result<String, JsValue> {
    let t = Labels(translate);
    let Some(source) = source else {
        return Ok(note(&t.text("这一版的代码没有保存")));
    };
    let source = normalize(&source);
    let marks = failed.map_or_else(
        || Ok(Marks::default()),
        |ids| trajectory_check_marks(checks, &ids, file, saved_line_count(&source)),
    )?;
    let diagnostics = Diagnostics::new(&t);
    let file = escape(file);
    let mut html = format!(
        r#"<p class="trajectory-file">{}<span>{file}</span></p>"#,
        icon("file-code-2")
    );
    diagnostics.summary(&mut html, &marks, key, &t);
    if guiding {
        html.push_str(&note(&t.text("点行号把这一行加入指导草稿")));
    }
    let wrap = if guiding { "" } else { " lean-wrap" };
    let _ = write!(
        html,
        r#"<div class="trajectory-code{wrap}" tabindex="0" aria-label="{file}">"#
    );
    gutter(&mut html, &source, &marks, guiding, key, &t);
    html.push_str(r#"<pre class="trajectory-code-text" translate="no"><code>"#);
    for (index, row) in theoremos_lean_source::lines(&source).enumerate() {
        let line = index as u64 + 1;
        let items = marks.lines.get(&line);
        let marked = if items.is_some() { " data-marked" } else { "" };
        let _ = write!(
            html,
            r#"<span class="lean-line" data-line="{line}"{marked}>"#
        );
        for segment in row.segments {
            if let Some(kind) = segment.kind {
                let _ = write!(
                    html,
                    r#"<span class="lean-{}">{}</span>"#,
                    kind.label(),
                    escape(segment.text)
                );
            } else {
                html.push_str(&escape(segment.text));
            }
        }
        html.push_str("</span>");
        if let Some(items) = items {
            diagnostics.inline(&mut html, line, items, &t);
        } else if row.terminated {
            html.push('\n');
        }
    }
    html.push_str("</code></pre></div>");
    Ok(html)
}

#[wasm_bindgen]
pub fn workbench_trajectory_source_diff(
    before: Option<String>,
    after: Option<String>,
    folded: bool,
    key: &str,
    translate: &Function,
) -> String {
    let t = Labels(translate);
    let (Some(before), Some(after)) = (before, after) else {
        return note(&t.text("有一版的代码没有保存，无法对比"));
    };
    let comparison = source_diff::compare(&before, &after, folded, true);
    match comparison.status {
        Status::Identical => {
            return note(&t.text(if comparison.line_endings_changed {
                "仅换行格式不同"
            } else {
                "源码内容相同"
            }));
        }
        Status::Unavailable => return note(&t.text("逐行差异暂不可用")),
        Status::Ready => {}
    }
    let label = t.text("与上一版的差异");
    let mut html = format!(
        r#"<div class="diff-toolbar"><div class="diff-counts"><span class="diff-count-added">+{}</span><span class="diff-count-removed">-{}</span></div><label class="diff-toggle"><input type="checkbox" data-source-fold data-focus-key="{}-source-fold"{}><span>{}</span></label></div><div class="trajectory-diff" tabindex="0" aria-label="{label}"><table class="diff-table"><caption class="sr-only">{label}</caption><thead><tr><th scope="col">{}</th><th scope="col">{}</th><th scope="col">{}</th></tr></thead><tbody>"#,
        comparison.added,
        comparison.removed,
        escape(key),
        if folded { " checked" } else { "" },
        t.text("折叠未改动"),
        t.text("上一版"),
        t.text("这一版"),
        t.text("源码"),
    );
    let mut last_change = None;
    for row in comparison.rows {
        let Row::Line {
            kind,
            text,
            old_line,
            new_line,
            no_newline,
            change_id,
        } = row
        else {
            if let Row::Gap { count, .. } = row {
                let _ = write!(
                    html,
                    r#"<tr class="diff-gap"><td colspan="3">{}</td></tr>"#,
                    t.count("{0} 行未改动", count)
                );
            }
            continue;
        };
        let (kind, marker, eof_side) = match kind {
            LineKind::Added => ("added", '+', "new"),
            LineKind::Removed => ("removed", '-', "old"),
            LineKind::Context => ("context", ' ', "both"),
        };
        let _ = write!(html, r#"<tr class="diff-{kind}""#);
        for (attribute, value) in [("data-old-line", old_line), ("data-new-line", new_line)] {
            if let Some(line) = value {
                let _ = write!(html, r#" {attribute}="{line}""#);
            }
        }
        if let Some(change) = change_id.filter(|&id| last_change != Some(id)) {
            last_change = Some(change);
            let _ = write!(html, r#" data-change-start="{change}""#);
        }
        let _ = write!(
            html,
            r#"><td class="diff-line-no">{}</td><td class="diff-line-no">{}</td><td class="diff-code"><span class="diff-marker" aria-hidden="true">{marker}</span><code data-diff-text>{}</code>"#,
            old_line.map_or_else(String::new, |line| line.to_string()),
            new_line.map_or_else(String::new, |line| line.to_string()),
            escape(&text),
        );
        if no_newline {
            let _ = write!(
                html,
                r#"<span class="diff-no-newline" data-eof-side="{eof_side}">{}</span>"#,
                t.text("文件末尾无换行"),
            );
        }
        html.push_str("</td></tr>");
    }
    html.push_str("</tbody></table></div>");
    html
}

#[wasm_bindgen]
pub fn workbench_trajectory_source_feedback(
    source: Option<String>,
    file: Option<String>,
    checks: &Array,
    ids: Vec<String>,
    askable: bool,
    key: &str,
    translate: &Function,
) -> Result<String, JsValue> {
    let t = Labels(translate);
    let line_count = source.map_or(0, |source| saved_line_count(&normalize(&source)));
    let entries = workbench_trajectory_feedback(checks, ids, file, line_count, translate)?;
    let hint = if askable {
        format!(
            r#"<p class="trajectory-ask-hint"><span>{}</span><button type="button" class="text-button" data-focus-key="{}-ask-hint" data-trajectory-ask-hint>{}{}</button></p>"#,
            t.text("看不懂这段输出？"),
            escape(key),
            icon("message-circle-question"),
            t.text("问问这一步为什么没通过"),
        )
    } else {
        String::new()
    };
    if entries.is_empty() {
        return Ok(note(&t.text("没有保存 Lean 输出")) + &hint);
    }
    Ok(format!(
        r#"<div class="trajectory-feedback"><div class="trajectory-feedback-entries">{entries}</div>{hint}</div>"#
    ))
}
