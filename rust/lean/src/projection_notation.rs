//! Recognize notation commands that may need to be removed with a projected declaration.
use crate::{
    declarations::{self, Text, whitespace},
    offsets::Offsets,
    projection_scope,
};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, ops::Range, sync::LazyLock};

static HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]*(?:(local|scoped)[ \t]+)?(notation|infixl|infixr|infix|prefix|postfix)")
        .unwrap()
});
static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*").unwrap());
static OPTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\(\s*(?:name|priority)\s*:=\s*[^()]*\)").unwrap());
static PRIORITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r":\s*(?:[0-9]+|max|arg|lead|min)").unwrap());
static SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?-u:\b)in\s*$").unwrap());
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[ \t]*(?:open|set_option)(?-u:\b)[^\n]*(?-u:\b)in[ \t]*\r?\n?$").unwrap()
});

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRegion {
    start_offset: usize,
    end_offset: usize,
}
struct Notation {
    start: usize,
    command: usize,
    body: usize,
    end: usize,
    local_end: Option<usize>,
    local: bool,
    scoped: bool,
    tokens: Vec<String>,
    bound: Vec<String>,
}
struct Line<'a> {
    start: usize,
    end: usize,
    indentation: usize,
    text: &'a str,
}
fn before_name(rest: &str) -> bool {
    !rest.chars().next().is_some_and(declarations::name_char)
}
fn command(text: &str) -> bool {
    declarations::starts_command(text) || text.strip_prefix("run_cmd").is_some_and(before_name)
}
fn closing(c: char) -> Option<char> {
    match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '⦃' => Some('⦄'),
        '⟨' => Some('⟩'),
        '‹' => Some('›'),
        _ => None,
    }
}
/// Unsupported continuation lines or unbalanced brackets leave the original command intact.
fn body(lines: &[Line], index: usize, keyword_end: usize) -> Option<(usize, usize)> {
    let mut stack = Vec::new();
    let mut arrow = None;
    let mut end = lines[index].end;
    for (j, line) in lines[index..].iter().enumerate() {
        if j > 0
            && !line.text.trim_matches(whitespace).is_empty()
            && stack.is_empty()
            && line.indentation <= lines[index].indentation
        {
            if !command(line.text.trim_start_matches(whitespace)) {
                return None;
            }
            break;
        }
        let skip = if j == 0 { keyword_end } else { 0 };
        for (cursor, c) in line.text[skip..].char_indices() {
            let pos = cursor + skip;
            if let Some(close) = closing(c) {
                stack.push(close)
            } else if ")]}⦄⟩›".contains(c) {
                if stack.pop() != Some(c) {
                    return None;
                }
            } else if c == '='
                && arrow.is_none()
                && stack.is_empty()
                && line.text[pos..].starts_with("=>")
            {
                arrow = Some(line.start + pos)
            }
        }
        end = line.end;
    }
    if !stack.is_empty() {
        return None;
    }
    Some((arrow?, end))
}
fn binders(clean: &str, is_notation: bool) -> Option<Vec<String>> {
    let lhs = OPTION.replace_all(clean, " ");
    let mut cleaned = String::new();
    let mut position = 0;
    for token in PRIORITY.find_iter(&lhs) {
        if before_name(&lhs[token.end()..]) {
            cleaned.push_str(&lhs[position..token.start()]);
            cleaned.push(' ');
            position = token.end();
        }
    }
    cleaned.push_str(&lhs[position..]);
    let mut seen = HashSet::new();
    let mut bound = Vec::new();
    if is_notation {
        for name in NAME.find_iter(&cleaned) {
            if seen.insert(name.as_str()) {
                bound.push(name.as_str().to_owned())
            }
        }
        if !NAME
            .replace_all(&cleaned, " ")
            .trim_matches(whitespace)
            .is_empty()
        {
            return None;
        }
    } else if !cleaned.trim_matches(whitespace).is_empty() {
        return None;
    }
    Some(bound)
}
fn literals(raw: &str) -> Option<Vec<String>> {
    let text = declarations::without_comments(raw);
    let mut remaining = text.as_str();
    let mut tokens = Vec::new();
    while let Some((_, quoted)) = remaining.split_once('"') {
        let end = quoted.find(['"', '\\'])?;
        if quoted.as_bytes()[end] != b'"' {
            return None;
        }
        let token = quoted[..end].trim_matches(whitespace);
        if !token.is_empty() {
            tokens.push(token.to_owned())
        }
        remaining = &quoted[end + 1..];
    }
    Some(tokens)
}
pub fn index(source: &str, regions: &[SourceRegion]) -> Result<Vec<Value>, String> {
    let offsets = Offsets::new(source);
    let regions: Vec<Range<usize>> = regions
        .iter()
        .map(|region| Ok(offsets.byte(region.start_offset)?..offsets.byte(region.end_offset)?))
        .collect::<Result<_, String>>()?;
    let inside = |pos| regions.iter().any(|r| r.contains(&pos));
    let text = Text::new(source);
    let mut cursor = 0;
    let lines: Vec<_> = text
        .masked
        .split_inclusive('\n')
        .map(|line| {
            let start = cursor;
            cursor += line.len();
            Line {
                start,
                end: cursor,
                indentation: line.len() - line.trim_start_matches([' ', '\t']).len(),
                text: line,
            }
        })
        .collect();
    let mut parsed = Vec::new();
    let mut covered = 0;
    for (index, line) in lines.iter().enumerate() {
        if line.start < covered {
            continue;
        }
        let Some(head) = HEAD.captures(line.text) else {
            continue;
        };
        let keyword = head.get(2).unwrap();
        if !before_name(&line.text[keyword.end()..]) || inside(line.start + keyword.start()) {
            continue;
        }
        let Some((arrow, end)) = body(&lines, index, keyword.end()) else {
            continue;
        };
        let rhs = arrow + 2..end;
        if declarations::without_comments(&source[rhs.clone()])
            .trim_matches(whitespace)
            .is_empty()
        {
            continue;
        }
        let local_end = if SUFFIX.is_match(&text.masked[rhs]) {
            let Some(next) = regions.iter().find(|r| {
                r.start >= end
                    && text.masked[end..r.start]
                        .trim_matches(whitespace)
                        .is_empty()
            }) else {
                continue;
            };
            Some(next.end)
        } else {
            None
        };
        let lhs = line.start + keyword.end()..arrow;
        let Some(bound) = binders(&text.masked[lhs.clone()], keyword.as_str() == "notation") else {
            continue;
        };
        let Some(tokens) = literals(&source[lhs]) else {
            continue;
        };
        let mut start = index;
        while let Some(previous) = (0..start)
            .rev()
            .find(|&j| !lines[j].text.trim_matches(whitespace).is_empty())
        {
            let line = &lines[previous];
            if inside(line.start) || !PREFIX.is_match(line.text) {
                break;
            }
            start = previous;
        }
        let modifier = head.get(1).map(|m| m.as_str());
        parsed.push(Notation {
            start: lines[start].start,
            command: line.start,
            body: arrow + 2,
            end,
            local_end,
            local: modifier == Some("local") || local_end.is_some(),
            scoped: modifier == Some("scoped"),
            tokens,
            bound,
        });
        covered = end;
    }
    if parsed.is_empty() {
        return Ok(vec![]);
    }
    let mut markers: Vec<_> = regions
        .iter()
        .map(|r| (r.start, None))
        .chain(parsed.iter().enumerate().map(|(i, n)| (n.command, Some(i))))
        .collect();
    markers.sort_by_key(|(pos, _)| *pos);
    let mut excluded = regions;
    excluded.extend(parsed.iter().map(|n| n.command..n.end));
    let contexts = projection_scope::contexts(
        &text,
        &offsets,
        excluded,
        &markers.iter().map(|(pos, _)| *pos).collect::<Vec<_>>(),
    );
    let mut result = Vec::new();
    for ((_, index), ctx) in markers.into_iter().zip(contexts) {
        let Some(index) = index else { continue };
        let n = &parsed[index];
        let end = if n.local {
            ctx.end.min(n.local_end.unwrap_or(source.len()))
        } else {
            source.len()
        };
        let mut item = json!({"startOffset":offsets.units(n.start),"bodyOffset":offsets.units(n.body),"endOffset":offsets.units(n.end),
            "namespace":ctx.namespace,"opens":ctx.opens,"bound":n.bound,"tokens":n.tokens,"scopeEnd":offsets.units(end),"local":n.local,"scoped":n.scoped});
        if let [token] = n.tokens.as_slice()
            && NAME.find(token).is_some_and(|m| m.as_str() == token)
        {
            item["alias"] = json!(token);
        }
        result.push(item);
    }
    Ok(result)
}
