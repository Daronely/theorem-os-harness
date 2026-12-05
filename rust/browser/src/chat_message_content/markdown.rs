use crate::{
    markup_text::escape_html as escape,
    rich_prose::{environment, whitespace},
};
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{fmt::Write, ops::Range};
use unicode_general_category::{GeneralCategory, get_general_category};

#[derive(PartialEq, Eq)]
pub(super) struct Formula {
    pub source: String,
    pub fallback: String,
    pub suffix: String,
    pub display: bool,
    pub complete: bool,
}

pub(super) struct Code {
    pub source: String,
    pub language: String,
}

pub(super) struct Message {
    pub html: String,
    pub formulas: Vec<Formula>,
    pub codes: Vec<Code>,
}

fn options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS
}

fn inline_punctuation(ch: char) -> bool {
    ",.;:!?、。，；：！？…'\"".contains(ch)
        || matches!(
            get_general_category(ch),
            GeneralCategory::ClosePunctuation | GeneralCategory::FinalPunctuation
        )
}

fn escaped(source: &str, at: usize) -> bool {
    source.as_bytes()[..at]
        .iter()
        .rev()
        .take_while(|&&byte| byte == b'\\')
        .count()
        % 2
        != 0
}

fn find_formula(source: &str) -> Option<(usize, Formula)> {
    let (length, body, display, complete) = if let Some(env) = environment(source) {
        (env.end, env.text, true, env.complete && env.supported)
    } else {
        let (opening, closing, display) = [
            ("$$", "$$", true),
            ("\\[", "\\]", true),
            ("\\(", "\\)", false),
            ("$", "$", false),
        ]
        .into_iter()
        .find(|&(opening, _, _)| {
            source
                .strip_prefix(opening)
                .is_some_and(|body| opening != "$" || !body.chars().next().is_some_and(whitespace))
        })?;
        let body = &source[opening.len()..];
        let end = body.match_indices(closing).find_map(|(at, _)| {
            (!escaped(source, opening.len() + at)
                && (opening != "$" || !body.as_bytes().get(at + 1).is_some_and(u8::is_ascii_digit)))
            .then_some(at)
        });
        match end {
            Some(end) => (
                opening.len() + end + closing.len(),
                &body[..end],
                display,
                true,
            ),
            None => (source.len(), body, display, false),
        }
    };
    let suffix = if complete && !display {
        &source[length
            ..source[length..]
                .find(|ch| !inline_punctuation(ch))
                .map_or(source.len(), |at| length + at)]
    } else {
        ""
    };
    Some((
        length + suffix.len(),
        Formula {
            source: body.into(),
            fallback: source[..length].into(),
            suffix: suffix.into(),
            display,
            complete,
        },
    ))
}

fn excluded_ranges(source: &str) -> Vec<Range<usize>> {
    let mut ranges: Vec<_> = Parser::new_ext(source, options())
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(_) | Tag::HtmlBlock)
            | Event::Code(_)
            | Event::InlineHtml(_) => Some(range),
            Event::Start(Tag::Link { .. } | Tag::Image { .. }) => {
                let text = &source[range.clone()];
                text.find("](").map(|at| range.start + at + 1..range.end)
            }
            _ => None,
        })
        .collect();
    ranges.sort_unstable_by_key(|range| range.start);
    ranges
}

// Protect formulas from Markdown parsing while leaving code, HTML and link destinations as written.
fn protect_math(source: &str, marker: &str) -> (String, Vec<Formula>) {
    let ranges = excluded_ranges(source);
    let mut ranges = ranges.iter().peekable();
    let mut formulas = Vec::new();
    let mut markdown = String::with_capacity(source.len());
    let mut from = 0;
    let mut cursor = 0;
    while let Some(offset) = source[cursor..].find(['$', '\\']) {
        let at = cursor + offset;
        while ranges.peek().is_some_and(|range| range.end <= at) {
            ranges.next();
        }
        let limit = if let Some(range) = ranges.peek() {
            if range.contains(&at) {
                cursor = range.end;
                continue;
            }
            range.start
        } else {
            source.len()
        };
        cursor = at + 1;
        if escaped(source, at) {
            continue;
        }
        let text = &source[at..limit];
        // An unfinished inline formula is scoped to its paragraph.
        let text =
            if text.starts_with("$$") || text.starts_with("\\[") || text.starts_with("\\begin{") {
                text
            } else {
                text.split("\n\n").next().unwrap_or(text)
            };
        if let Some((length, formula)) = find_formula(text) {
            markdown.push_str(&source[from..at]);
            write!(markdown, "{marker}{}{marker}", formulas.len()).unwrap();
            formulas.push(formula);
            from = at + length;
            cursor = from;
        }
    }
    markdown.push_str(&source[from..]);
    (markdown, formulas)
}

fn write_text(html: &mut String, marker: &str, text: &str, inside_link: bool) {
    let mut rest = text;
    while let Some((plain, slot)) = rest.split_once(marker) {
        write_plain_text(html, plain, inside_link);
        if let Some((index, remaining)) = slot.split_once(marker)
            && let Ok(index) = index.parse::<usize>()
        {
            write!(html, "<span data-chat-formula=\"{index}\"></span>").unwrap();
            rest = remaining;
        } else {
            html.push_str(&escape(marker));
            rest = slot;
        }
    }
    write_plain_text(html, rest, inside_link);
}

fn safe_link(url: &str) -> Option<&str> {
    let url = url.trim_matches(whitespace);
    let scheme = |prefix: &str| {
        url.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    };
    ((scheme("https://")
        || scheme("http://")
        || scheme("mailto:")
        || url.starts_with('#')
        || (url.starts_with('/') && !url.starts_with("//") && !url.starts_with("/\\")))
        && !url.bytes().any(|byte| byte <= b' ' || byte == 0x7f))
    .then_some(url)
}

fn write_link(html: &mut String, href: &str, title: &str) {
    write!(
        html,
        "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\"",
        escape(href)
    )
    .unwrap();
    if !title.is_empty() {
        write!(html, " title=\"{}\"", escape(title)).unwrap();
    }
    html.push('>');
}

fn write_plain_text(html: &mut String, text: &str, inside_link: bool) {
    if inside_link {
        html.push_str(&escape(text));
        return;
    }
    let mut rest = text;
    while let Some(at) = ["https://", "http://", "www."]
        .iter()
        .filter_map(|prefix| rest.find(prefix))
        .min()
    {
        let (plain, url) = rest.split_at(at);
        html.push_str(&escape(plain));
        let candidate = url
            .split(|ch: char| whitespace(ch) || matches!(ch, '<' | '>'))
            .next()
            .unwrap_or(url);
        let label = candidate.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
        let href = if label.starts_with("www.") {
            format!("https://{label}")
        } else {
            label.into()
        };
        if !label.is_empty()
            && let Some(href) = safe_link(&href)
        {
            write_link(html, href, "");
            html.push_str(&escape(label));
            html.push_str("</a>");
            rest = &url[label.len()..];
        } else {
            html.push_str(&escape(candidate));
            rest = &url[candidate.len()..];
        }
    }
    html.push_str(&escape(rest));
}

fn code_block<'a>(
    events: impl Iterator<Item = &'a Event<'a>>,
    kind: &CodeBlockKind<'a>,
) -> (Code, usize) {
    let language = match kind {
        CodeBlockKind::Indented => String::new(),
        CodeBlockKind::Fenced(info) => info
            .split(whitespace)
            .find(|part| !part.is_empty())
            .unwrap_or("")
            .into(),
    };
    let mut source = String::new();
    let mut consumed = 0;
    for event in events {
        consumed += 1;
        match event {
            Event::End(TagEnd::CodeBlock) => break,
            Event::Text(text) => source.push_str(text),
            _ => {}
        }
    }
    if source.ends_with('\n') {
        source.pop();
    }
    (Code { source, language }, consumed)
}

fn task_label<'a>(events: impl Iterator<Item = &'a Event<'a>>) -> String {
    let mut label = String::new();
    for event in events {
        match event {
            Event::End(TagEnd::Item) | Event::Start(Tag::List(_)) => break,
            Event::Text(text) | Event::Code(text) => label.push_str(text),
            Event::SoftBreak | Event::HardBreak => label.push(' '),
            _ => {}
        }
    }
    label
}

pub(super) fn render(source: &str) -> Message {
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut marker = "\u{e000}".to_owned();
    while source.contains(&marker) {
        marker.push('\u{e001}');
    }
    let (markdown, formulas) = protect_math(&source, &marker);
    let events: Vec<_> = Parser::new_ext(&markdown, options()).collect();
    let mut html = String::new();
    let mut codes = Vec::new();
    let mut links = Vec::new();
    let mut alignments = Vec::new();
    let mut header = false;
    let mut column = 0;
    let mut index = 0;
    while let Some(event) = events.get(index) {
        index += 1;
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => html.push_str("<p>"),
                Tag::Heading { level, .. } => {
                    write!(html, "<h{}>", (*level as u8 + 1).min(6)).unwrap()
                }
                Tag::BlockQuote => html.push_str("<blockquote>"),
                Tag::CodeBlock(kind) => {
                    let (code, consumed) = code_block(events[index..].iter(), kind);
                    index += consumed;
                    write!(html, "<div data-chat-code-slot=\"{}\"></div>", codes.len()).unwrap();
                    codes.push(code);
                }
                Tag::HtmlBlock => {}
                Tag::List(Some(n)) => write!(html, "<ol start=\"{n}\">").unwrap(),
                Tag::List(None) => html.push_str("<ul>"),
                Tag::Item => {
                    let marker_index = index
                        + usize::from(matches!(
                            events.get(index),
                            Some(Event::Start(Tag::Paragraph))
                        ));
                    if matches!(events.get(marker_index), Some(Event::TaskListMarker(_))) {
                        html.push_str("<li class=\"chat-task-list-item\">");
                    } else {
                        html.push_str("<li>");
                    }
                }
                Tag::Table(align) => {
                    alignments.clone_from(align);
                    html.push_str("<div class=\"chat-markdown-table\" tabindex=\"0\"><table>");
                }
                Tag::TableHead => {
                    header = true;
                    column = 0;
                    html.push_str("<thead><tr>");
                }
                Tag::TableRow => {
                    column = 0;
                    html.push_str("<tr>");
                }
                Tag::TableCell => {
                    html.push_str(if header { "<th scope=\"col\"" } else { "<td" });
                    let alignment = match alignments.get(column) {
                        Some(Alignment::Left) => "left",
                        Some(Alignment::Center) => "center",
                        Some(Alignment::Right) => "right",
                        _ => "",
                    };
                    if !alignment.is_empty() {
                        write!(html, " align=\"{alignment}\"").unwrap();
                    }
                    html.push('>');
                    column += 1;
                }
                Tag::Emphasis => html.push_str("<em>"),
                Tag::Strong => html.push_str("<strong>"),
                Tag::Strikethrough => html.push_str("<del>"),
                Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                } => {
                    let href = links.is_empty().then(|| safe_link(dest_url)).flatten();
                    links.push(href.is_some());
                    if let Some(href) = href {
                        write_link(&mut html, href, title);
                    }
                }
                Tag::FootnoteDefinition(_) | Tag::MetadataBlock(_) => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => html.push_str("</p>"),
                TagEnd::Heading(level) => {
                    write!(html, "</h{}>", (*level as u8 + 1).min(6)).unwrap()
                }
                TagEnd::BlockQuote => html.push_str("</blockquote>"),
                TagEnd::List(true) => html.push_str("</ol>"),
                TagEnd::List(false) => html.push_str("</ul>"),
                TagEnd::Item => html.push_str("</li>"),
                TagEnd::Table => html.push_str("</tbody></table></div>"),
                TagEnd::TableHead => {
                    header = false;
                    html.push_str("</tr></thead><tbody>");
                }
                TagEnd::TableRow => html.push_str("</tr>"),
                TagEnd::TableCell => html.push_str(if header { "</th>" } else { "</td>" }),
                TagEnd::Emphasis => html.push_str("</em>"),
                TagEnd::Strong => html.push_str("</strong>"),
                TagEnd::Strikethrough => html.push_str("</del>"),
                TagEnd::Link | TagEnd::Image => {
                    if links.pop().unwrap_or(false) {
                        html.push_str("</a>");
                    }
                }
                TagEnd::CodeBlock
                | TagEnd::HtmlBlock
                | TagEnd::FootnoteDefinition
                | TagEnd::MetadataBlock(_) => {}
            },
            Event::Text(text) => write_text(&mut html, &marker, text, !links.is_empty()),
            Event::Code(text) => write!(
                html,
                "<code class=\"chat-inline-code\">{}</code>",
                escape(text)
            )
            .unwrap(),
            Event::Html(text) | Event::InlineHtml(text) => {
                write!(
                    html,
                    "<span class=\"chat-literal-html\">{}</span>",
                    escape(text)
                )
                .unwrap();
            }
            Event::SoftBreak | Event::HardBreak => html.push_str("<br>"),
            Event::Rule => html.push_str("<hr>"),
            Event::TaskListMarker(checked) => {
                let label = task_label(events[index..].iter());
                write!(
                    html,
                    "<input type=\"checkbox\"{} disabled aria-label=\"{}\">",
                    if *checked { " checked" } else { "" },
                    escape(&label)
                )
                .unwrap();
            }
            Event::FootnoteReference(label) => html.push_str(&escape(label)),
        }
    }
    Message {
        html,
        formulas,
        codes,
    }
}
