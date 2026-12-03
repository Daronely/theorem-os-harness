//! Compare explicit hypotheses after aligning locals with the conclusion.
use super::{headers::re, syntax::*};
use regex::Regex;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::LazyLock,
};

type Substitution = BTreeMap<String, Vec<String>>;
pub(super) type Locals = HashMap<String, String>;
fn scopes(t: &str) -> bool {
    matches!(
        t,
        "→" | "->"
            | "↔"
            | "<->"
            | "∨"
            | "∀"
            | "forall"
            | "∃"
            | "exists"
            | "∃!"
            | "fun"
            | "λ"
            | "let"
            | "if"
            | "match"
            | "by"
            | "show"
            | ":"
            | ","
    )
}
fn key(raw: &[String], locals: &Locals, sub: Option<&Substitution>) -> Option<String> {
    let terms = unwrap(raw);
    if terms.len() < 2 {
        return None;
    }
    let quantified = if matches!(terms[0].as_str(), "∀" | "forall") {
        let name = &terms[1];
        if !simple(name)
            || name.contains('.')
            || !terms
                .get(2)
                .is_some_and(|t| matches!(t.as_str(), "," | "∈"))
        {
            return None;
        }
        Some(name.as_str())
    } else {
        None
    };
    let mut shared = false;
    let mut pattern = Vec::new();
    for (index, token) in terms.iter().enumerate() {
        if index == 0 && quantified.is_some() {
            pattern.push("∀".into());
            continue;
        }
        let token = match token.as_str() {
            "->" => "→",
            "<=" => "≤",
            ">=" => "≥",
            t => t,
        };
        let (name, suffix) = token.find('.').map_or((token, ""), |i| token.split_at(i));
        if quantified == Some(name) && index >= 1 {
            pattern.push(format!("$q{suffix}"));
            continue;
        }
        let Some(local) = locals.get(name) else {
            pattern.push(token.to_owned());
            continue;
        };
        shared = true;
        match sub.and_then(|s| s.get(local)) {
            None => pattern.push(format!("{local}{suffix}")),
            Some(term) if term.len() == 1 => pattern.push(format!("{}{suffix}", term[0])),
            Some(term) => {
                if !suffix.is_empty() {
                    return None;
                }
                let wrapped = index > 0
                    && terms[index - 1] == "("
                    && terms.get(index + 1).is_some_and(|s| s == ")");
                if !wrapped {
                    pattern.push("(".into());
                }
                pattern.extend_from_slice(term);
                if !wrapped {
                    pattern.push(")".into());
                }
            }
        }
    }
    if !shared {
        return None;
    }
    if quantified.is_none() {
        let outer = top(&pattern);
        let relations: Vec<_> = outer
            .iter()
            .copied()
            .filter(|i| {
                matches!(
                    pattern[*i].as_str(),
                    "=" | "≠" | "<" | "≤" | "∈" | "∉" | "⊆" | "⊂" | "∣"
                ) || reversed(&pattern[*i]).is_some()
            })
            .collect();
        if let [rel] = relations[..]
            && !outer
                .iter()
                .any(|i| scopes(&pattern[*i]) || matches!(pattern[*i].as_str(), "∧" | "¬"))
        {
            let lhs = unwrap(&pattern[..rel]);
            let rhs = unwrap(&pattern[rel + 1..]);
            let (a, relation, b) = reversed(&pattern[rel])
                .map_or((lhs, pattern[rel].as_str(), rhs), |r| (rhs, r, lhs));
            return Some(
                a.iter()
                    .map(String::as_str)
                    .chain([relation])
                    .chain(b.iter().map(String::as_str))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }
    Some(pattern.join(" "))
}
pub fn keys(context: &str, locals: &Locals) -> HashSet<String> {
    let declarations: Vec<_> =
        re!(r"(?m)^[ \t]*([\p{L}\p{M}\p{N}_'†✝]+(?:[ \t]+[\p{L}\p{M}\p{N}_'†✝]+)*)[ \t]*:[ \t]*")
            .captures_iter(context)
            .collect();
    let mut keys = HashSet::new();
    for (index, d) in declarations.iter().enumerate() {
        if d[1].split_whitespace().any(|n| locals.contains_key(n)) {
            continue;
        }
        let ty = &context[d.get(0).unwrap().end()
            ..declarations
                .get(index + 1)
                .map_or(context.len(), |n| n.get(0).unwrap().start())];
        let words = tokens(ty);
        let mut pending = vec![words.as_slice()];
        while let Some(piece) = pending.pop() {
            let term = unwrap(piece);
            if let Some(key) = key(term, locals, None) {
                keys.insert(key);
            }
            let outer = top(term);
            if outer.iter().any(|i| scopes(&term[*i])) {
                continue;
            }
            let mut from = 0;
            for i in outer {
                if term[i] == "∧" {
                    pending.push(&term[from..i]);
                    from = i + 1;
                }
            }
            if from > 0 {
                pending.push(&term[from..]);
            }
        }
    }
    keys
}
pub fn matched(
    header: &str,
    locals: &Locals,
    available: &HashSet<String>,
    sub: Option<&Substitution>,
) -> usize {
    let mut matched = HashSet::new();
    let mut record = |terms: &[String]| {
        if let Some(key) = key(terms, locals, sub)
            && available.contains(&key)
        {
            matched.insert(key);
        }
    };
    let mut accept = |binder: bool, terms: &[String]| {
        if !binder {
            record(terms);
            return;
        }
        let mut positions = top(terms).into_iter();
        while let Some(start) = positions.next() {
            if !matches!(terms[start].as_str(), "(" | "{" | "⦃") {
                continue;
            }
            let Some(end) = positions.next() else { break };
            let body = &terms[start + 1..end];
            if let Some(colon) = body.iter().position(|s| s == ":")
                && colon > 0
                && body[..colon]
                    .iter()
                    .all(|n| simple(n) && !locals.contains_key(n))
            {
                record(&body[colon + 1..]);
            }
        }
    };
    let terms = tokens(header);
    if let Some(colon) = top(&terms).iter().copied().find(|i| terms[*i] == ":") {
        accept(true, &terms[..colon]);
        conclusion(&terms[colon + 1..], &mut accept);
    }
    matched.len()
}
