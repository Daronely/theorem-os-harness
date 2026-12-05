use crate::archive_markup::{escape_html, external, icon_button, number, text};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{FocusOptions, HtmlElement, ScrollIntoViewOptions, ScrollLogicalPosition};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    name: String,
    sha256: String,
    lines: u32,
    url: String,
}

#[derive(Deserialize)]
struct SourceRecord {
    sources: Vec<Source>,
    declaration: Option<String>,
    campaign: Option<serde::de::IgnoredAny>,
}

#[wasm_bindgen]
pub fn render_archive_source(
    json: &str,
    selected: &str,
    code: Option<String>,
    failed: bool,
    english: bool,
    root: &str,
) -> Result<String, JsValue> {
    let t = |zh, en| text(english, zh, en);
    if code.is_none() && !failed {
        return Ok(format!(
            r#"<p class="source-loading" role="status">{}</p>"#,
            t("正在载入 Lean 源码…", "Loading the Lean source…"),
        ));
    }
    let record: SourceRecord =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let source = record
        .sources
        .iter()
        .find(|source| source.name == selected)
        .ok_or_else(|| JsValue::from_str("Missing selected archive source"))?;
    let original = external(
        &source.url,
        if record.campaign.is_some() {
            t("证明原文件", "Original proof file")
        } else {
            t("GitHub 原文件", "File on GitHub")
        },
        "button",
        root,
    );
    if failed {
        return Ok(format!(
            r#"<p class="source-loading" role="status">{}</p><div class="detail-links">{original}</div>"#,
            t(
                "源码载入失败。可以通过原文件链接查看。",
                "The source could not be loaded. You can use the original file link.",
            ),
        ));
    }
    let mut options = String::new();
    for file in &record.sources {
        let name = escape_html(&file.name);
        let selection = if file.name == source.name {
            " selected"
        } else {
            ""
        };
        write!(
            options,
            r#"<option value="{name}"{selection}>{name}</option>"#
        )
        .unwrap();
    }
    let name = escape_html(&source.name);
    let label = if english {
        format!("{name} source")
    } else {
        format!("{name} 源码")
    };
    let digest = escape_html(&source.sha256);
    Ok(format!(
        r#"<div class="source-toolbar"><label class="sr-only" for="source-file">{file_label}</label>
          <select id="source-file">{options}</select>{jump}{copy}{download}</div>
        <pre class="source-code" tabindex="0" aria-label="{label}" data-source-name="{name}" data-source-digest="{digest}"><code>{lines}</code></pre>
        <p class="source-facts"><strong>{line_count} lines · SHA-256</strong><br>{digest}</p>
        <div class="detail-links">{original}{copy_hash}</div>"#,
        file_label = t("Lean 文件", "Lean file"),
        jump = icon_button(
            "jump-declaration",
            t("定位目标声明", "Jump to the target statement"),
            "list-start",
            None
        ),
        copy = icon_button(
            "copy-source",
            t("复制 Lean 源码", "Copy Lean source"),
            "copy",
            None
        ),
        download = icon_button(
            "download-source",
            t("下载 Lean 文件", "Download Lean file"),
            "download",
            None
        ),
        lines = render_source_lines(
            code.as_deref().unwrap_or_default(),
            record.declaration.as_deref().unwrap_or_default()
        ),
        line_count = number(source.lines),
        copy_hash = icon_button(
            "copy-hash",
            t("复制文件 SHA-256", "Copy file SHA-256"),
            "hash",
            Some(&source.sha256)
        ),
    ))
}

pub(crate) fn render_source_lines(code: &str, declaration: &str) -> String {
    let mut output = String::new();
    for (index, line) in code.split_terminator('\n').enumerate() {
        let number = index + 1;
        let declaration_class = if !declaration.is_empty() && line.starts_with(declaration) {
            "is-declaration"
        } else {
            ""
        };
        let contents = if line.is_empty() {
            " ".to_owned()
        } else {
            escape_html(line)
        };
        write!(
            output,
            r#"<span class="code-line {declaration_class}" data-source-line="{number}"><span class="line-number" aria-hidden="true">{number}</span><span>{contents}</span></span>"#,
        )
        .unwrap();
    }
    output
}

pub(crate) fn reveal_source_lines(
    panel: &HtmlElement,
    line: Option<f64>,
    end_line: Option<f64>,
    focus: bool,
) -> Result<(), JsValue> {
    let line = match line {
        Some(line) => line,
        None => panel
            .query_selector(".is-declaration[data-source-line]")?
            .and_then(|row| row.get_attribute("data-source-line"))
            .and_then(|number| number.parse().ok())
            .unwrap_or(1.0),
    };
    let end_line = end_line.unwrap_or(line);
    let previous = panel.query_selector_all("[data-source-highlight]")?;
    for index in 0..previous.length() {
        let Some(row) = previous
            .item(index)
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        else {
            continue;
        };
        row.remove_attribute("data-source-highlight")?;
        row.remove_attribute("aria-current")?;
        row.style().remove_property("background-color")?;
        row.style().remove_property("box-shadow")?;
    }
    // Verified positions are in-bounds integers. Each row only exists once.
    let rows = panel.query_selector_all("[data-source-line]")?;
    let mut first = None;
    for index in 0..rows.length() {
        let Some(row) = rows
            .item(index)
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        else {
            continue;
        };
        let Some(number) = row
            .get_attribute("data-source-line")
            .and_then(|value| value.parse::<f64>().ok())
        else {
            continue;
        };
        if number < line || number > end_line {
            continue;
        }
        row.set_attribute("data-source-highlight", "true")?;
        row.style()
            .set_property("background-color", "var(--orange-wash)")?;
        row.style()
            .set_property("box-shadow", "inset 3px 0 0 var(--green)")?;
        if number == line {
            row.set_attribute("aria-current", "location")?;
            first = Some(row);
        }
    }
    if let Some(first) = first {
        let row = first.get_bounding_client_rect();
        let viewport = panel.get_bounding_client_rect();
        let line_height = web_sys::window()
            .and_then(|window| window.get_computed_style(&first).ok().flatten())
            .and_then(|style| style.get_property_value("line-height").ok())
            .map(|height| js_sys::parse_float(&height))
            .filter(|height| height.is_finite() && *height > 0.0)
            .unwrap_or_else(|| row.height());
        let scroll = f64::from(panel.scroll_top()) + row.top()
            - viewport.top()
            - f64::from(panel.client_top())
            - line_height * 2.0;
        panel.set_scroll_top(scroll.round() as i32);
    }
    if focus {
        let options = FocusOptions::new();
        options.set_prevent_scroll(true);
        panel.focus_with_options(&options)?;
        let options = ScrollIntoViewOptions::new();
        options.set_block(ScrollLogicalPosition::Nearest);
        panel.scroll_into_view_with_scroll_into_view_options(&options);
    }
    Ok(())
}
