//! Lean surface terms used to compare a printed goal with a declaration.
use super::headers::re;
use regex::Regex;
use std::sync::LazyLock;

pub fn simple(s: &str) -> bool {
    re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$").is_match(s)
}
pub fn number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}
pub fn tokens(value: &str) -> Vec<String> {
    re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'.]*|[0-9]+|⁻¹'|''|<->|->|<=|>=|\S")
        .find_iter(&value.replace('ᶜ', " ᶜ "))
        .map(|m| m.as_str().to_owned())
        .collect()
}
pub fn opening(token: &str) -> bool {
    matches!(token, "(" | "[" | "{" | "⟨" | "⦃")
}
pub fn closing(token: &str) -> bool {
    matches!(token, ")" | "]" | "}" | "⟩" | "⦄")
}
pub fn top(tokens: &[String]) -> Vec<usize> {
    let mut depth = 0;
    let mut indexes = Vec::new();
    for (i, t) in tokens.iter().enumerate() {
        if opening(t) {
            if depth == 0 {
                indexes.push(i);
            }
            depth += 1;
        } else if closing(t) {
            depth -= 1;
            if depth == 0 {
                indexes.push(i);
            }
        } else if depth == 0 {
            indexes.push(i);
        }
    }
    indexes
}
pub fn conclusion(
    mut terms: &[String],
    mut prefix: impl FnMut(bool, &[String]),
) -> (&[String], usize) {
    let mut start = 0;
    while !terms.is_empty() {
        let outer = top(terms);
        if terms[0] == "(" && terms.last().is_some_and(|s| s == ")") && outer.len() == 2 {
            terms = &terms[1..terms.len() - 1];
            start += 1;
            continue;
        }
        if matches!(terms[0].as_str(), "∀" | "forall") {
            let Some(end) = outer.iter().copied().find(|i| terms[*i] == ",") else {
                break;
            };
            prefix(true, &terms[1..end]);
            terms = &terms[end + 1..];
            start += end + 1;
            continue;
        }
        if matches!(terms[0].as_str(), "∃" | "exists")
            || outer
                .iter()
                .any(|i| matches!(terms[*i].as_str(), "↔" | "<->"))
        {
            break;
        }
        let Some(end) = outer
            .iter()
            .copied()
            .find(|i| matches!(terms[*i].as_str(), "→" | "->"))
        else {
            break;
        };
        prefix(false, &terms[..end]);
        terms = &terms[end + 1..];
        start += end + 1;
    }
    (terms, start)
}
pub fn unwrap(mut tokens: &[String]) -> &[String] {
    while tokens.first().is_some_and(|t| t == "(")
        && tokens.last().is_some_and(|t| t == ")")
        && top(tokens).len() == 2
    {
        tokens = &tokens[1..tokens.len() - 1];
    }
    tokens
}
pub fn reversed(t: &str) -> Option<&'static str> {
    match t {
        ">" => Some("<"),
        "≥" | ">=" => Some("≤"),
        "⊇" => Some("⊆"),
        "⊃" => Some("⊂"),
        _ => None,
    }
}
