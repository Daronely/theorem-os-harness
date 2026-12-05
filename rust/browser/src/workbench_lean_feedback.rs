use crate::{
    archive_markup::escape_html, browser_translate::translated, workbench_trajectory_page::field,
};
use js_sys::{Array, Function, RegExp};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};
use wasm_bindgen::prelude::*;

thread_local! {
    static HEADER: RegExp = RegExp::new(
        r"^(?:(error|warning|info)(?:\([^)\n]*\))?: )?((?:\./)*[^\s:]+\.lean):(\d+):(\d+):(?: (error|warning|info)(?:\([^)\n]*\))?:)?",
        "u",
    );
    static CHECK_MARKER: RegExp = RegExp::new(
        r"^(?:DEEPSCIENTIST_(?:DECL|AXIOMS)_(?:BEGIN|END)_[0-9a-f]{16}|DS_(?:DECL_REFERENCES|PROOF_DEPENDENCIES)_[0-9a-f]{32}:.*)$",
        "u",
    );
}

const MAX_DIAGNOSTIC_UNITS: usize = 4_000;
const INLINE_ROWS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "error" => Some(Self::Error),
            "warning" => Some(Self::Warning),
            "info" => Some(Self::Info),
            _ => None,
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Message {
    pub(crate) file: String,
    pub(crate) line: u64,
    pub(crate) column: u64,
    pub(crate) severity: Severity,
    pub(crate) text: String,
    // Offsets in UTF-16, as used by DOM strings.
    start: usize,
    end: usize,
}

fn js_whitespace(character: char) -> bool {
    character == '\u{feff}' || (character != '\u{85}' && character.is_whitespace())
}

fn message_header(line: &str, offset: usize) -> Option<(Message, String)> {
    let groups = HEADER.with(|header| header.exec(line))?;
    let prefix = groups.get(1).as_string();
    let suffix = groups.get(5).as_string();
    let severity = Severity::parse(prefix.as_deref().or(suffix.as_deref())?)?;
    let file = groups.get(2).as_string()?;
    let row = groups.get(3).as_string()?;
    let column = groups.get(4).as_string()?;
    let start = offset
        + if prefix.is_some() {
            let location = line.find(&file)?;
            line[..location].encode_utf16().count()
        } else {
            0
        };
    let end = start + file.encode_utf16().count() + row.len() + column.len() + 2;
    let first_line = line
        .strip_prefix(&groups.get(0).as_string()?)?
        .trim_start_matches(js_whitespace)
        .to_owned();
    Some((
        Message {
            file,
            line: row.parse().unwrap_or(u64::MAX),
            column: column.parse().unwrap_or(u64::MAX),
            severity,
            text: String::new(),
            start,
            end,
        },
        first_line,
    ))
}

pub(crate) fn read_messages(output: &str) -> Vec<Message> {
    fn close(open: Option<Message>, messages: &mut Vec<Message>) {
        if let Some(mut message) = open {
            message.text = message.text.trim_matches(js_whitespace).to_owned();
            messages.push(message);
        }
    }
    let mut messages = Vec::new();
    let mut open = None::<Message>;
    let mut offset = 0;
    for line in output.split('\n') {
        if let Some((mut message, first_line)) = message_header(line, offset) {
            close(open.take(), &mut messages);
            message.text = first_line;
            open = Some(message);
        } else if ["error: ", "warning: ", "info: "]
            .iter()
            .any(|prefix| line.starts_with(prefix))
        {
            close(open.take(), &mut messages);
        } else if let Some(message) = &mut open {
            message.text.push('\n');
            message.text.push_str(line);
        }
        offset += line.encode_utf16().count() + 1;
    }
    close(open, &mut messages);
    messages
}

fn normalize(file: &str) -> String {
    file.replace('\\', "/").trim_start_matches("./").to_owned()
}

#[wasm_bindgen]
pub fn workbench_lean_same_file(named: &str, file: &str) -> bool {
    let named = normalize(named);
    let file = normalize(file);
    named == file
        || named
            .strip_suffix(&file)
            .is_some_and(|prefix| prefix.ends_with('/'))
}

#[derive(Serialize)]
pub(crate) struct Mark {
    pub(crate) severity: Severity,
    column: u64,
    pub(crate) lines: Vec<String>,
    pub(crate) more: usize,
}

#[derive(Default, Serialize)]
pub(crate) struct Marks {
    pub(crate) lines: BTreeMap<u64, Vec<Mark>>,
    pub(crate) elsewhere: usize,
}

fn marks<'a>(
    messages: impl Iterator<Item = &'a Message>,
    file: &str,
    line_count: u64,
    maximum_lines: usize,
) -> Marks {
    let mut seen = HashSet::new();
    let mut messages = messages
        .filter(|message| {
            message.severity != Severity::Info
                && seen.insert((
                    normalize(&message.file),
                    message.line,
                    message.column,
                    message.severity,
                    &message.text,
                ))
        })
        .collect::<Vec<_>>();
    let severity = if messages.iter().any(|item| item.severity == Severity::Error) {
        Severity::Error
    } else {
        Severity::Warning
    };
    messages.sort_by_key(|message| (message.line, message.column));
    let mut result = Marks::default();
    for message in messages
        .into_iter()
        .filter(|item| item.severity == severity)
    {
        if !workbench_lean_same_file(&message.file, file)
            || !(1..=line_count).contains(&message.line)
        {
            if severity == Severity::Error {
                result.elsewhere += 1;
            }
            continue;
        }
        let mut lines = message
            .text
            .split('\n')
            .filter(|_| !message.text.is_empty());
        let preview = lines
            .by_ref()
            .take(maximum_lines)
            .map(str::to_owned)
            .collect();
        result.lines.entry(message.line).or_default().push(Mark {
            severity,
            column: message.column,
            lines: preview,
            more: lines.count(),
        });
    }
    result
}

fn to_json(value: &impl Serialize) -> Result<String, JsValue> {
    serde_json::to_string(value).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub fn workbench_lean_messages(output: &str) -> Result<String, JsValue> {
    to_json(&read_messages(output))
}

#[wasm_bindgen]
pub fn workbench_lean_marks(
    outputs: Vec<String>,
    file: &str,
    line_count: u32,
    maximum_lines: usize,
) -> Result<String, JsValue> {
    let messages = outputs
        .iter()
        .flat_map(|output| read_messages(output))
        .collect::<Vec<_>>();
    to_json(&marks(
        messages.iter(),
        file,
        u64::from(line_count),
        maximum_lines,
    ))
}

pub(crate) struct Diagnostic {
    pub(crate) label: &'static str,
    theorem: Option<String>,
    pub(crate) text: String,
    pub(crate) truncated: bool,
}

pub(crate) fn diagnostic_output(
    read: impl Fn(&str) -> Result<Option<String>, JsValue>,
) -> Result<Vec<Diagnostic>, JsValue> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for (name, label, strip_markers) in [
        ("error", "错误", false),
        ("stdoutPreview", "标准输出", true),
        ("stderrPreview", "标准错误", true),
    ] {
        let Some(raw) = read(name)? else {
            continue;
        };
        let filtered;
        let value = if strip_markers {
            filtered = raw
                .split('\n')
                .filter(|line| {
                    !CHECK_MARKER.with(|marker| marker.test(line.trim_matches(js_whitespace)))
                })
                .collect::<Vec<_>>()
                .join("\n");
            filtered.trim_matches(js_whitespace)
        } else {
            raw.trim_matches(js_whitespace)
        };
        if value.is_empty() || !seen.insert(value.to_owned()) {
            continue;
        }
        let mut units = 0;
        let end = value.char_indices().find_map(|(index, character)| {
            units += character.len_utf16();
            (units > MAX_DIAGNOSTIC_UNITS).then_some(index)
        });
        entries.push(Diagnostic {
            label,
            theorem: None,
            text: value[..end.unwrap_or(value.len())].to_owned(),
            truncated: end.is_some(),
        });
    }
    Ok(entries)
}

fn extract_diagnostics(checks: &Array, ids: &[String]) -> Result<Vec<Diagnostic>, JsValue> {
    let mut records = Vec::new();
    for check in checks.iter() {
        if ids.is_empty()
            || field(&check, "id")?
                .as_string()
                .is_some_and(|id| ids.contains(&id))
        {
            let record = field(&check, "record")?;
            let passed = field(&record, "passed")?.as_bool() == Some(true);
            records.push((passed, record));
        }
    }
    records.sort_by_key(|(passed, _)| *passed);
    let mut all_seen = HashSet::new();
    let mut entries = Vec::new();
    for (_, record) in records {
        let theorem = field(&record, "theoremName")?
            .as_string()
            .filter(|name| !name.is_empty())
            .map(|name| {
                if let Some((_, short)) = name.rsplit_once('.')
                    && !short.is_empty()
                {
                    return short.to_owned();
                }
                name
            });
        for mut entry in diagnostic_output(|name| Ok(field(&record, name)?.as_string()))? {
            if all_seen.insert(entry.text.clone()) {
                entry.theorem = theorem.clone();
                entries.push(entry);
            }
        }
    }
    Ok(entries)
}

#[wasm_bindgen]
pub fn workbench_trajectory_check_marks(
    checks: &Array,
    ids: Vec<String>,
    file: &str,
    line_count: u32,
) -> Result<String, JsValue> {
    to_json(&trajectory_check_marks(checks, &ids, file, line_count)?)
}

pub(crate) fn trajectory_check_marks(
    checks: &Array,
    ids: &[String],
    file: &str,
    line_count: u32,
) -> Result<Marks, JsValue> {
    let entries = extract_diagnostics(checks, ids)?;
    let messages = entries
        .iter()
        .flat_map(|entry| read_messages(&entry.text))
        .collect::<Vec<_>>();
    Ok(marks(
        messages.iter(),
        file,
        u64::from(line_count),
        INLINE_ROWS,
    ))
}

#[wasm_bindgen]
pub fn workbench_trajectory_feedback(
    checks: &Array,
    ids: Vec<String>,
    file: Option<String>,
    line_count: u32,
    translator: &Function,
) -> Result<String, JsValue> {
    let entries = extract_diagnostics(checks, &ids)?;
    let messages = entries
        .iter()
        .map(|entry| read_messages(&entry.text))
        .collect::<Vec<_>>();
    let marks = file.as_ref().map(|file| {
        marks(
            messages.iter().flatten(),
            file,
            u64::from(line_count),
            INLINE_ROWS,
        )
    });
    let mut html = String::new();
    for (entry, messages) in entries.iter().zip(messages) {
        let label = translated(translator, entry.label, &[]);
        let title = entry
            .theorem
            .as_ref()
            .map_or(label.clone(), |theorem| format!("{label} · {theorem}"));
        let _ = write!(
            html,
            r#"<div class="diagnostic-entry"><h5>{}</h5><pre class="diagnostic-output" tabindex="0">"#,
            escape_html(&title)
        );
        let text: Vec<u16> = entry.text.encode_utf16().collect();
        let mut offset = 0;
        if let Some((file, marks)) = file.as_ref().zip(marks.as_ref()) {
            for message in messages.iter().filter(|message| {
                marks.lines.contains_key(&message.line)
                    && workbench_lean_same_file(&message.file, file)
            }) {
                html.push_str(&escape_html(&String::from_utf16_lossy(
                    &text[offset..message.start],
                )));
                let line = message.line.to_string();
                let title = translated(translator, "在代码里看第 {0} 行", &[&line]);
                let _ = write!(
                    html,
                    r#"<button type="button" class="lean-location" data-location-line="{line}" title="{}">{}</button>"#,
                    escape_html(&title),
                    escape_html(&String::from_utf16_lossy(&text[message.start..message.end]))
                );
                offset = message.end;
            }
        }
        html.push_str(&escape_html(&String::from_utf16_lossy(&text[offset..])));
        html.push_str("</pre>");
        if entry.truncated {
            let _ = write!(
                html,
                r#"<p class="diagnostic-limit">{}</p>"#,
                escape_html(&translated(translator, "仅显示前 4000 字符", &[]))
            );
        }
        html.push_str("</div>");
    }
    Ok(html)
}
