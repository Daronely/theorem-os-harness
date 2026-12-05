use crate::{
    browser_translate::translated,
    markup_text::escape_html as escape,
    source_diff::{LineKind, Row},
};
use js_sys::Function;
use std::fmt::Write;

pub(crate) fn append_rows(html: &mut String, rows: &[Row], translate: &Function) {
    let mut last_change = None;
    for row in rows {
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
                    escape(&translated(
                        translate,
                        "{0} 行未改动",
                        &[&count.to_string()]
                    ))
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
            escape(text),
        );
        if *no_newline {
            let _ = write!(
                html,
                r#"<span class="diff-no-newline" data-eof-side="{eof_side}">{}</span>"#,
                escape(&translated(translate, "文件末尾无换行", &[])),
            );
        }
        html.push_str("</td></tr>");
    }
}
