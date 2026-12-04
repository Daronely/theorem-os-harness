//! Normalize the supported Lean notations without crossing an operand boundary.
use super::syntax::{closing, number, opening, simple, top};
use std::collections::{HashMap, HashSet};
pub(super) const ABS: &str = "|·|";
fn boundary(t: &str) -> bool {
    matches!(
        t,
        "=" | "≠"
            | "⊆"
            | "⊇"
            | "⊂"
            | "⊃"
            | "∈"
            | "∉"
            | "∪"
            | "∩"
            | "\\"
            | "↔"
            | "<->"
            | "∧"
            | "∨"
            | ","
    )
}
fn scalar(t: &str) -> bool {
    matches!(t, "+" | "-" | "*" | "/" | "^")
}
fn scalar_boundary(t: &str) -> bool {
    scalar(t) || boundary(t) || matches!(t, "<" | ">" | "≤" | "≥" | "<=" | ">=")
}
fn paren_end(terms: &[String], start: usize) -> usize {
    let mut depth = 0;
    for (i, t) in terms.iter().enumerate().skip(start) {
        match t.as_str() {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => (),
        }
    }
    start
}
fn simple_operand(mut side: &[String]) -> &[String] {
    let original = side;
    while side.first().is_some_and(|t| t == "(")
        && side.last().is_some_and(|t| t == ")")
        && paren_end(side, 0) == side.len()
    {
        side = &side[1..side.len() - 1];
    }
    if !side.is_empty()
        && top(side).into_iter().all(|i| {
            let t = side[i].as_str();
            if simple(t) {
                !matches!(
                    t,
                    "fun"
                        | "let"
                        | "if"
                        | "match"
                        | "by"
                        | "do"
                        | "show"
                        | "forall"
                        | "exists"
                        | "λ"
                )
            } else {
                number(t)
                    || scalar(t)
                    || matches!(
                        t,
                        "(" | ")" | "∩" | "∪" | "\\" | "ᶜ" | "‖" | "|" | "√" | "•"
                    )
            }
        })
    {
        side
    } else {
        original
    }
}
fn comparison(terms: Vec<String>) -> Vec<String> {
    if terms.first().is_none_or(|t| t != "(") && terms.last().is_none_or(|t| t != ")") {
        return terms;
    }
    let indexes: Vec<_> = top(&terms)
        .into_iter()
        .filter(|i| {
            matches!(
                terms[*i].as_str(),
                "=" | "≠"
                    | "<"
                    | ">"
                    | "<="
                    | ">="
                    | "≤"
                    | "≥"
                    | "⊆"
                    | "⊇"
                    | "⊂"
                    | "⊃"
                    | "∈"
                    | "∉"
                    | "∣"
            )
        })
        .collect();
    let [i] = indexes[..] else { return terms };
    [
        simple_operand(&terms[..i]),
        &terms[i..i + 1],
        simple_operand(&terms[i + 1..]),
    ]
    .concat()
}
fn composition(terms: Vec<String>) -> Vec<String> {
    if !terms.iter().any(|t| t == "∘") {
        return terms;
    }
    let mut result = Vec::new();
    let mut i = 0;
    while i < terms.len() {
        if i + 5 < terms.len()
            && terms[i] == "("
            && terms[i + 2] == "∘"
            && terms[i + 4] == ")"
            && simple(&terms[i + 1])
            && simple(&terms[i + 3])
            && (i == 0 || terms[i - 1] == "(" || boundary(&terms[i - 1]))
        {
            let start = i + 5;
            let end = if terms[start] == "(" {
                paren_end(&terms, start)
            } else if simple(&terms[start]) || number(&terms[start]) {
                start + 1
            } else {
                start
            };
            if end > start && (end == terms.len() || terms[end] == ")" || boundary(&terms[end])) {
                result.extend([terms[i + 1].clone(), "(".into(), terms[i + 3].clone()]);
                result.extend_from_slice(&terms[start..end]);
                result.push(")".into());
                i = end;
                continue;
            }
        }
        result.push(terms[i].clone());
        i += 1;
    }
    result
}
fn set_images(terms: &mut [String]) {
    for i in 0..terms.len().saturating_sub(2) {
        let operator = match terms[i].as_str() {
            "Set.image" => "''",
            "Set.preimage" => "⁻¹'",
            _ => continue,
        };
        if !simple(&terms[i + 1]) || (i > 0 && terms[i - 1] != "(" && !boundary(&terms[i - 1])) {
            continue;
        }
        let start = i + 2;
        let end = if terms[start] == "(" {
            paren_end(terms, start)
        } else if simple(&terms[start]) || terms[start] == "∅" {
            start + 1
        } else {
            start
        };
        if end == start || (end < terms.len() && terms[end] != ")" && !boundary(&terms[end])) {
            continue;
        }
        terms[i] = terms[i + 1].clone();
        terms[i + 1] = operator.into();
    }
}
fn absolute_values(terms: Vec<String>, named: bool) -> Vec<String> {
    if !terms
        .iter()
        .any(|t| matches!(t.as_str(), "|" | "_root_.abs") || (named && t == "abs"))
        || terms.iter().any(|t| {
            matches!(
                t.as_str(),
                "match" | "fun" | "λ" | "let" | "∑" | "∏" | "∫" | "{"
            )
        })
    {
        return terms;
    }
    let mut result = Vec::new();
    let mut i = 0;
    while i < terms.len() {
        let t = &terms[i];
        if (matches!(t.as_str(), "|" | "_root_.abs") || (named && t == "abs"))
            && (i == 0 || terms[i - 1] == "(" || scalar_boundary(&terms[i - 1]))
        {
            let start = i + 1;
            let mut end = start;
            if t == "|" {
                let mut depth = 0;
                while end < terms.len() {
                    let part = &terms[end];
                    if part == "(" {
                        depth += 1;
                    } else if part == ")" && depth > 0 {
                        depth -= 1;
                    } else if !(simple(part) || number(part) || scalar(part)) {
                        break;
                    }
                    end += 1;
                }
                if depth != 0 || terms.get(end).is_none_or(|t| t != "|") {
                    end = start;
                }
            } else if let Some(first) = terms.get(start) {
                if first == "(" {
                    end = paren_end(&terms, start);
                } else if simple(first) || number(first) {
                    end += 1;
                }
            }
            let next = end + usize::from(t == "|");
            if end > start
                && (next == terms.len()
                    || terms
                        .get(next)
                        .is_some_and(|t| t == ")" || scalar_boundary(t)))
            {
                let operand = if terms[start] == "(" && paren_end(&terms, start) == end {
                    &terms[start + 1..end - 1]
                } else {
                    &terms[start..end]
                };
                result.extend([ABS.into(), "(".into()]);
                result.extend_from_slice(operand);
                result.push(")".into());
                i = next;
                continue;
            }
        }
        result.push(t.clone());
        i += 1;
    }
    result
}
pub(super) fn normalize(terms: Vec<String>, shadowed_set: bool, shadowed_abs: bool) -> Vec<String> {
    let mut terms = composition(comparison(terms));
    if !shadowed_set {
        set_images(&mut terms);
    }
    absolute_values(terms, !shadowed_abs)
}
pub(super) fn normalize_union(terms: Vec<String>) -> Vec<String> {
    if !terms.iter().any(|t| t == "∪") || !terms.iter().any(|t| t == "∩") {
        return terms;
    }
    let mut remove = HashSet::new();
    for i in 0..terms.len().saturating_sub(4) {
        let t = &terms[i..i + 5];
        if t[0] != "("
            || t[2] != "∩"
            || t[4] != ")"
            || !t[1].strip_prefix('$').is_some_and(number)
            || !t[3].strip_prefix('$').is_some_and(number)
        {
            continue;
        }
        let before = i
            .checked_sub(1)
            .and_then(|n| terms.get(n))
            .map(String::as_str);
        let after = terms.get(i + 5).map(String::as_str);
        if (before == Some("∪") || after == Some("∪"))
            && matches!(before, None | Some("(" | "∪" | "=" | "⊆"))
            && matches!(after, None | Some(")" | "∪" | "=" | "⊆"))
        {
            remove.insert(i);
            remove.insert(i + 4);
        }
    }
    terms
        .into_iter()
        .enumerate()
        .filter_map(|(i, term)| (!remove.contains(&i)).then_some(term))
        .collect()
}
#[derive(Clone)]
pub(super) struct Binder {
    pub name: String,
    pub body_start: usize,
    pub local: String,
}
pub(super) fn binders(terms: &[String]) -> (HashMap<usize, Binder>, HashSet<usize>) {
    let mut bindings = HashMap::new();
    let mut memberships = HashSet::new();
    for i in 0..terms.len().saturating_sub(2) {
        let op = terms[i].as_str();
        let name = &terms[i + 1];
        if !matches!(op, "∫" | "∑" | "∏") || !simple(name) || name.contains('.') {
            continue;
        }
        let mut comma = i + 2;
        if op != "∫" && terms[comma] == "∈" {
            let member = comma;
            comma += 1;
            let mut depth = 0;
            while comma < terms.len() {
                let t = terms[comma].as_str();
                if depth == 0 && matches!(t, "," | "∫" | "∑" | "∏" | "=" | "≤" | "≥" | "↔")
                {
                    break;
                }
                if opening(t) {
                    depth += 1;
                } else if closing(t) {
                    depth -= 1;
                    if depth < 0 {
                        break;
                    }
                }
                comma += 1;
            }
            if terms.get(comma).is_some_and(|t| t == ",") {
                memberships.insert(member);
            }
        }
        if terms.get(comma).is_some_and(|t| t == ",") {
            bindings.insert(
                i + 1,
                Binder {
                    name: name.clone(),
                    body_start: comma + 1,
                    local: format!("$i{}", bindings.len()),
                },
            );
        }
    }
    (bindings, memberships)
}
