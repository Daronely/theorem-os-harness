//! Convert pasted Lean declaration signatures to closed terms for helper checks.
use crate::declarations::{self, whitespace};
use regex::Regex;
use serde_json::{Value, json};
use std::sync::LazyLock;

static UNIVERSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*$").unwrap());
pub fn parse(source: &str, names: &[&str]) -> Value {
    let original = || json!({"type":source});
    let masked = declarations::masked(source);
    let Some(first) = masked.find(|c| !whitespace(c)) else {
        return original();
    };
    let without_root = masked[first..]
        .strip_prefix("_root_.")
        .unwrap_or(&masked[first..]);
    let candidate = names.iter().find_map(|n| {
        let unrooted = n.strip_prefix("_root_.").unwrap_or(n);
        let tail = without_root.strip_prefix(unrooted)?;
        (tail.starts_with(".{") || tail.starts_with(|c: char| whitespace(c) || ":([{⦃".contains(c)))
            .then_some(tail)
    });
    let mut start = candidate.map_or(first, |tail| masked.len() - tail.len());
    let mut universes = None;
    if candidate.is_some() && masked[start..].starts_with(".{") {
        let Some(end) = masked[start + 2..].find('}').map(|n| n + start + 2) else {
            return original();
        };
        let levels: Vec<_> = masked[start + 2..end]
            .split(',')
            .map(|s| s.trim_matches(whitespace))
            .collect();
        if !levels.iter().all(|name| UNIVERSE.is_match(name)) {
            return original();
        }
        universes = Some(levels);
        start = end + 1;
    }
    let mut closes = Vec::new();
    for (i, c) in masked[start..].char_indices() {
        let offset = start + i;
        if closes.is_empty() && c == ':' && !masked[offset..].starts_with(":=") {
            let binders = declarations::without_comments(&source[start..offset]);
            let binders = binders.trim_matches(whitespace);
            let raw = source[offset + 1..].trim_end_matches(whitespace);
            if raw.is_empty() {
                return original();
            }
            let multiline = raw.contains(['\r', '\n']);
            let body = if multiline {
                raw
            } else {
                raw.trim_start_matches(whitespace)
            };
            let term = if binders.is_empty() {
                body.into()
            } else {
                format!("∀ {binders},{}{body}", if multiline { "" } else { " " })
            };
            let mut result = json!({"type":term});
            if let Some(levels) = universes {
                result["universes"] = json!(levels);
            }
            return result;
        }
        if closes.last() == Some(&c) {
            closes.pop();
            continue;
        }
        let close = match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '⦃' => Some('⦄'),
            '⟨' if !closes.is_empty() => Some('⟩'),
            _ => None,
        };
        if let Some(close) = close {
            closes.push(close);
        } else if closes.is_empty() && !whitespace(c) {
            return original();
        }
    }
    original()
}
