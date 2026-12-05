//! Offline reports for the installed CLI.
use super::{Result, Value, escaped, source_segments};
use crate::knowledge::archive::arr;
use std::fmt::Write;

const STYLE: &str = "
  :root { color-scheme: light dark; font: 16px/1.55 system-ui, sans-serif; }
  body { max-width: 76rem; margin: 2.5rem auto; padding: 0 1.25rem; }
  h1, h2, h3 { line-height: 1.2; overflow-wrap: anywhere; }
  h1 { font-size: 1.9rem; }
  h2 { font-size: 1.25rem; }
  h3 { font-size: 1.05rem; }
  .panes { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 28rem), 1fr)); gap: 2rem; }
  pre { white-space: pre-wrap; overflow-wrap: anywhere; padding: .85rem; background: rgba(127,127,127,.09); }
  p, blockquote { white-space: pre-wrap; overflow-wrap: anywhere; }
  blockquote { margin: .5rem 0; padding-left: .8rem; border-left: 2px solid GrayText; }
  .line { display: block; min-height: 1lh; }
  .line:target { background: rgba(224,166,32,.26); }
  .number { display: inline-block; min-width: 4ch; color: GrayText; text-decoration: none; user-select: none; }
  .lean-tok-comment { color: GrayText; font-style: italic; }
  .lean-tok-keyword { color: light-dark(#683298, #dec1ff); }
  .lean-tok-tactic { color: light-dark(#075d79, #9cdaf3); }
  .lean-tok-placeholder { color: light-dark(#a22630, #ff9a9f); text-decoration: underline dotted; }
  .lean-tok-string { color: light-dark(#2c6b36, #a8dfae); }
  .lean-tok-number { color: light-dark(#8c4b12, #ffc78c); }
  summary { cursor: pointer; }
  details { margin: 1rem 0; }
  @media print { .panes { display: block; } }
";

fn text(value: &Value) -> String {
    escaped(value.as_str().unwrap_or_default())
}

fn page(title: &Value, label: &str, language: &str) -> String {
    let title = text(title);
    format!(
        r#"<!doctype html>
<html lang="{language}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>{title} · TheoremOS</title><style>{STYLE}</style></head>
<body><main><header><p>TheoremOS · {label}</p><h1>{title}</h1></header>
"#
    )
}

fn lean(html: &mut String, title: &str, source: &Value) {
    write!(html, "<section><h2>{title}</h2><pre><code>").unwrap();
    let source = source.as_str().unwrap_or_default().replace("\r\n", "\n");
    for (index, line) in theoremos_lean_source::lines(&source).enumerate() {
        let i = index + 1;
        write!(
            html,
            r##"<span class="line" id="lean-{i}"><a class="number" href="#lean-{i}">{i}</a>"##
        )
        .unwrap();
        source_segments(html, line);
        html.push_str("</span>");
    }
    html.push_str("</code></pre></section>");
}

fn line_link(html: &mut String, label: &str, range: &Value) {
    if let Some(start) = range["start"].as_u64() {
        write!(html, r##"<a href="#lean-{start}">{label}</a>"##).unwrap();
    } else {
        html.push_str(label);
    }
}

fn finish(mut html: String, evidence: &Value) -> Result<String> {
    let evidence = serde_json::to_string_pretty(evidence).map_err(|e| e.to_string())?;
    writeln!(
        html,
        "<details><summary>Report data</summary><pre>{}</pre></details></main></body></html>",
        escaped(&evidence)
    )
    .unwrap();
    Ok(html)
}

pub(super) fn formalization(data: &Value) -> Result<String> {
    let mut html = page(&data["problemId"], "Formalization", "en");
    if data["semanticReview"] == "not-performed" {
        html.push_str("<p>Lean compiled the statement. Semantic review was not performed.</p>");
    }
    html.push_str("<div class=\"panes\">");
    lean(&mut html, "Lean statement", &data["statement"]);
    write!(
        html,
        "<section><h2>Original statement</h2><p>{}</p><h2>Lean targets</h2><ul>",
        text(&data["original"])
    )
    .unwrap();
    for target in arr(&data["targets"]) {
        html.push_str("<li>");
        line_link(&mut html, &text(&target["name"]), &target["lines"]);
        html.push_str("</li>");
    }
    html.push_str("</ul><h2>Coverage</h2>");
    for row in arr(&data["coverage"]) {
        write!(
            html,
            "<blockquote>{}</blockquote><p>{}</p>",
            text(&row["original"]),
            text(&row["explanation"])
        )
        .unwrap();
    }
    for review in arr(&data["reviews"]) {
        write!(
            html,
            "<h3>{} · {}</h3><p>{}</p>",
            text(&review["reviewer"]),
            text(&review["verdict"]),
            text(&review["summary"])
        )
        .unwrap();
    }
    html.push_str("</section></div>");
    finish(html, data)
}

pub(super) fn explanation(data: &Value) -> Result<String> {
    let document = &data["document"];
    let language = if document["language"] == "zh" {
        "zh"
    } else {
        "en"
    };
    let mut html = page(&data["title"], "Proof explanation", language);
    html.push_str("<div class=\"panes\">");
    lean(&mut html, "Lean proof", &data["proof"]);
    html.push_str("<section><h2>Explanation</h2>");
    if let Some(problem) = document.get("problem") {
        write!(
            html,
            "<h3>Original statement</h3><p>{}</p>",
            text(&problem["original"])
        )
        .unwrap();
    }
    write!(html, "<p>{}</p>", text(&document["overview"])).unwrap();
    for section in arr(&document["sections"]) {
        html.push_str("<h3>");
        line_link(&mut html, &text(&section["title"]), &section["lines"]);
        write!(html, "</h3><p>{}</p>", text(&section["statement"])).unwrap();
        if let Some(summary) = section.get("summary") {
            write!(html, "<p>{}</p>", text(summary)).unwrap();
        }
        if arr(&section["steps"]).is_empty() {
            continue;
        }
        html.push_str("<ol>");
        for step in arr(&section["steps"]) {
            write!(html, "<li><p>{}</p>", text(&step["text"])).unwrap();
            for range in arr(&step["lines"]) {
                let label = format!("L{}", range["start"].as_u64().unwrap_or_default());
                line_link(&mut html, &label, range);
                html.push(' ');
            }
            html.push_str("</li>");
        }
        html.push_str("</ol>");
    }
    html.push_str("</section></div>");
    finish(html, document)
}
