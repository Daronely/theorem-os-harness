//! Render conditional Lean checks and index the source references used by full projections.
use super::{IDENTIFIER, lookup::Reference};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;
use theoremos_lean::declarations::{Text, whitespace};

pub const PRELUDE: &str = include_str!("../../../../resources/lean/ConditionalProjection.lean");
pub fn conditional_source(input: &Value) -> Result<String, String> {
    let invalid = "math_task_conditional_header_unsupported";
    let declaration = input["declaration"].as_str().ok_or(invalid)?;
    let text = declaration.trim_start_matches(whitespace);
    let kind = text
        .strip_prefix("noncomputable")
        .filter(|tail| tail.starts_with(whitespace))
        .map_or(text, |tail| tail.trim_start_matches(whitespace));
    let prefix = &text[..text.len() - kind.len()];
    let kind = kind
        .split(whitespace)
        .next()
        .filter(|name| {
            name.len() < kind.len() && matches!(*name, "def" | "abbrev" | "theorem" | "lemma")
        })
        .ok_or(invalid)?;
    let written = input["writtenName"].as_str().ok_or(invalid)?;
    let payload =
        json!(json!({"declaration":declaration,"dependencies":input["dependencies"]}).to_string());
    Ok(format!(
        "{prefix}{kind} {written} : theorem_os_conditional_type% {payload} :=\n  @(theorem_os_conditional_proof% {payload})\n"
    ))
}
pub fn conditional_expected(theorem: &str, task_type: &str, dependencies: &Value) -> String {
    format!(
        "theorem_os_conditional_expected% {} {} {}",
        json!(theorem),
        json!(task_type),
        json!(dependencies.to_string())
    )
}

pub fn tokens(source: &str, base: usize) -> Vec<Reference> {
    let text = Text::new(source);
    let mut previous = 0;
    let mut offset = base;
    IDENTIFIER
        .find_iter(&text.masked)
        .map(|hit| {
            offset += source[previous..hit.start()].encode_utf16().count();
            previous = hit.start();
            Reference {
                name: hit.as_str().to_owned(),
                offset,
                receiver_field: text.masked[..previous].ends_with('.'),
            }
        })
        .collect()
}

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*").unwrap());
static NAMES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*([\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\s+[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*)\s*(?::|$)",
    )
    .unwrap()
});
static RESULT_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?::=|(?-u:\b)where)\s*$").unwrap());
fn closing(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '⦃' => Some('⦄'),
        _ => None,
    }
}
/// Parameters shadow declarations only after the complete binder, not inside its type.
pub fn binding_info(header: &str, relative: u32, start: u32) -> Result<Value, String> {
    let text = Text::new(header);
    // This mask retains the JS UTF-16 length of every masked character for the
    // returned parameter and result strings, including comments and literals.
    let clean = text.context(0..header.len());
    let mut cursor = 0;
    let mut units = 0;
    while units < relative {
        let c = clean[cursor..]
            .chars()
            .next()
            .ok_or("math_task_source_offset_invalid")?;
        units += c.len_utf16() as u32;
        cursor += c.len_utf8();
    }
    let first = cursor;
    let offset = |byte: usize| start as usize + clean[..byte].encode_utf16().count();
    let mut bound = Vec::new();
    while let Some(c) = clean[cursor..].chars().next() {
        if c == ':' {
            break;
        }
        let begin = cursor;
        if let Some(close) = closing(c) {
            let mut stack = vec![close];
            cursor += c.len_utf8();
            let mut last = cursor;
            while let Some(next) = clean[cursor..].chars().next() {
                last = cursor;
                cursor += next.len_utf8();
                if let Some(close) = closing(next) {
                    stack.push(close)
                } else if stack.last() == Some(&next) {
                    stack.pop();
                    if stack.is_empty() {
                        break;
                    }
                }
            }
            if clean[..begin].ends_with('.') {
                continue;
            }
            if let Some(captures) = NAMES.captures(&clean[begin + c.len_utf8()..last])
                && (c != '[' || captures[0].ends_with(':'))
            {
                let names = captures.get(1).unwrap();
                for item in IDENTIFIER.find_iter(names.as_str()) {
                    bound.push(json!({"name":item.as_str(),"offset":offset(begin+c.len_utf8()+names.start()+item.start()),"scope":offset(cursor)}));
                }
            }
        } else if let Some(name) = NAME.find(&clean[cursor..]) {
            cursor += name.len();
            bound.push(json!({"name":name.as_str(),"offset":offset(begin),"scope":offset(cursor)}));
        } else {
            cursor += c.len_utf8();
        }
    }
    Ok(
        json!({"resultOffset":offset(cursor)+1,"parameters":&clean[first..cursor],"resultType":RESULT_END.replace(clean.get(cursor+1..).unwrap_or(""),""),"bound":bound}),
    )
}
