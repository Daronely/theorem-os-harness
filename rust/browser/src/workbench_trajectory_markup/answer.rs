use crate::{archive_markup::escape_html as escape, rich_prose::whitespace};
use std::fmt::Write;
use wasm_bindgen::prelude::*;

fn inline(text: &str, html: &mut String) {
    let mut written = 0;
    for (start, character) in text.char_indices() {
        if start < written {
            continue;
        }
        let (marker, invalid, tag) = match character {
            '`' => ("`", ['`', '\n'], "code"),
            '*' if text[start..].starts_with("**") => ("**", ['*', '\n'], "strong"),
            _ => continue,
        };
        let body = &text[start + marker.len()..];
        let Some(end) = body.find(invalid).filter(|end| *end > 0) else {
            continue;
        };
        if body[end..].starts_with(marker) {
            html.push_str(&escape(&text[written..start]));
            let _ = write!(html, "<{tag}>{}</{tag}>", escape(&body[..end]));
            written = start + marker.len() + end + marker.len();
        }
    }
    html.push_str(&escape(&text[written..]));
}

fn plain_heading(line: &str) -> &str {
    let suffix = line.trim_start_matches('#');
    if (1..=6).contains(&(line.len() - suffix.len())) && suffix.starts_with(whitespace) {
        suffix.trim_start_matches(whitespace)
    } else {
        line
    }
}

fn prose(lines: &[&str], html: &mut String) {
    for paragraph in lines.split(|line| line.is_empty()) {
        let paragraph = paragraph
            .iter()
            .copied()
            .map(plain_heading)
            .collect::<Vec<_>>()
            .join("\n");
        let text = paragraph.trim_matches(whitespace);
        if !text.is_empty() {
            html.push_str("<p>");
            inline(text, html);
            html.push_str("</p>");
        }
    }
}

fn lean(lines: &[&str], html: &mut String) {
    html.push_str(r#"<pre class="trajectory-ask-code" tabindex="0">"#);
    // HTML parsing drops the first newline in pre, so emit one before the source.
    html.push('\n');
    for line in theoremos_lean_source::lines(&lines.join("\n")) {
        for segment in line.segments {
            let text = escape(segment.text);
            if let Some(kind) = segment.kind {
                let _ = write!(html, r#"<span class="lean-{}">{text}</span>"#, kind.label());
            } else {
                html.push_str(&text);
            }
        }
        if line.terminated {
            html.push('\n');
        }
    }
    html.push_str("</pre>");
}

/// Render an explanation as text, with a small set of formatting and Lean code spans.
#[wasm_bindgen]
pub fn workbench_trajectory_answer_markup(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut html = String::new();
    let mut lines = Vec::new();
    let mut code = false;
    for line in normalized.split('\n') {
        let trimmed = line.trim_start_matches(whitespace);
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            if code {
                lean(&lines, &mut html);
            } else {
                prose(&lines, &mut html);
            }
            lines.clear();
            code = !code;
        } else {
            lines.push(line);
        }
    }
    if code {
        lean(&lines, &mut html);
    } else {
        prose(&lines, &mut html);
    }
    html
}
