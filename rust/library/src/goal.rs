//! Lexical shapes of closed Lean statements and residual goal displays, for ranking.
use super::terms::{mask, re};
use std::collections::{HashMap, HashSet};

const OPEN: &str = "([{⟨⦃";
const CLOSE: &str = ")]}⟩⦄";
fn name_char(c: char) -> bool {
    c == '.' || re!(r"^[\p{L}\p{N}_'!?ₐ-ₜ]$").is_match(&c.to_string())
}
fn scope(s: &str, i: usize) -> bool {
    [
        "∀", "∃", "Σ", "Π", "λ", "∑", "∏", "⋃", "⋂", "⨆", "⨅", "fun", "let", "have", "show",
        "forall", "exists",
    ]
    .iter()
    .any(|word| {
        s[i..].starts_with(word)
            && (!word.chars().next().unwrap().is_alphabetic()
                || !(s[..i].chars().next_back().is_some_and(name_char)
                    || s[i + word.len()..].chars().next().is_some_and(name_char)))
    })
}
fn top(s: &str, token: char, from: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, c) in s[from..].char_indices() {
        let i = i + from;
        if OPEN.contains(c) {
            depth += 1
        } else if CLOSE.contains(c) {
            depth -= 1;
            if depth < 0 {
                return None;
            }
        } else if depth == 0 {
            if scope(s, i) {
                return None;
            }
            if c == token {
                return Some(i);
            }
        }
    }
    None
}
fn closing(s: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        if OPEN.contains(c) {
            depth += 1
        } else if CLOSE.contains(c) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}
fn unwrap(mut s: &str) -> &str {
    s = s.trim();
    while s.starts_with('(') && closing(s) == Some(s.len() - 1) {
        s = s[1..s.len() - 1].trim()
    }
    s
}
fn squash(s: &str) -> String {
    let s = re!(r"\s+").replace_all(s, " ");
    let s = re!(r"([(\[\{⟨⦃]) ").replace_all(&s, "$1");
    re!(r" ([)\]\}⟩⦄])").replace_all(&s, "$1").trim().into()
}
fn names_match(name: &str, s: &str) -> bool {
    s.match_indices(name).any(|(i, _)| {
        !s[..i].chars().next_back().is_some_and(name_char)
            && !s[i + name.len()..]
                .chars()
                .next()
                .is_some_and(|c| c != '.' && name_char(c))
    })
}
fn group(inner: &str, bracket: &str, rest: &str, names: &mut Vec<String>) -> bool {
    let binder_names = if let Some(i) = top(inner, ':', 0) {
        inner[..i].split_whitespace().collect::<Vec<_>>()
    } else if bracket == "[" {
        return true;
    } else {
        let parts = inner.split_whitespace().collect::<Vec<_>>();
        if bracket != "{"
            && parts
                .iter()
                .all(|n| re!(r"^[\p{L}_][\p{L}\p{N}_'!?ₐ-ₜ]*$").is_match(n))
        {
            parts
        } else {
            let Some(m) = re!(r"(?s)^(\S+?)\s*(?:∈|∉|<|≤|>|≥|≠|⊆|⊂)\s*(\S.*)$")
                .captures(inner.trim())
                .filter(|_| bracket.is_empty())
            else {
                return false;
            };
            vec![m.get(1).unwrap().as_str()]
        }
    };
    if binder_names.is_empty()
        || binder_names
            .iter()
            .any(|n| !re!(r"^[\p{L}_][\p{L}\p{N}_'!?ₐ-ₜ]*$").is_match(n))
    {
        return false;
    }
    for name in binder_names {
        if name != "_" && names_match(name, rest) && !names.iter().any(|s| s == name) {
            names.push(name.into())
        }
    }
    true
}
fn conclusion_key(value: &str) -> Option<String> {
    if value.encode_utf16().count() > 20000
        || re!(r"[∀∃][\p{Lm}\p{M}\p{No}]").is_match(&mask(value, true))
    {
        return None;
    }
    let normalized = value.replace("<->", "↔").replace("->", "→");
    let mut body = normalized.trim();
    let mut names = Vec::new();
    for _ in 0..256 {
        body = body.trim();
        if let Some(q) = re!(r"^(?:∀|forall(?-u:\b))").find(body) {
            let comma = top(body, ',', q.end())?;
            let mut binders = body[q.end()..comma].trim();
            let rest = &body[comma + 1..];
            while !binders.is_empty() {
                let first = binders.chars().next().unwrap();
                if !OPEN.contains(first) {
                    if !group(binders, "", rest, &mut names) {
                        return None;
                    }
                    break;
                }
                let end = closing(binders)?;
                let tail = &binders[end + binders[end..].chars().next().unwrap().len_utf8()..];
                if !group(
                    &binders[first.len_utf8()..end],
                    &first.to_string(),
                    &format!("{tail}{rest}"),
                    &mut names,
                ) {
                    return None;
                }
                binders = tail.trim()
            }
            body = rest;
            continue;
        }
        if top(body, '↔', 0).is_some() {
            break;
        }
        let Some(arrow) = top(body, '→', 0) else {
            break;
        };
        let head = body[..arrow].trim();
        let tail = &body[arrow + '→'.len_utf8()..];
        if head.starts_with('(')
            && closing(head) == Some(head.len() - 1)
            && top(&head[1..head.len() - 1], ':', 0).is_some()
        {
            group(&head[1..head.len() - 1], "(", tail, &mut names);
        }
        body = tail
    }
    let mut body = unwrap(body).to_string();
    for (index, name) in names.iter().enumerate() {
        let mut end = 0;
        let mut result = String::new();
        for (i, _) in body.match_indices(name) {
            if body[..i].chars().next_back().is_some_and(name_char)
                || body[i + name.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c != '.' && name_char(c))
            {
                continue;
            }
            result.push_str(&body[end..i]);
            result.push_str(&format!("_b{index}"));
            end = i + name.len()
        }
        result.push_str(&body[end..]);
        body = result
    }
    Some(squash(&body))
}
pub struct Conclusion {
    pub text: String,
    pub key: Option<String>,
    pub fits: Vec<String>,
}
impl Conclusion {
    pub fn from(s: &str) -> Self {
        let Some(key) = conclusion_key(s) else {
            return Self {
                text: s.into(),
                key: None,
                fits: vec![],
            };
        };
        let bound = re!(r"(?-u:\b)_b([0-9]+)(?-u:\b)");
        let start = bound
            .captures_iter(&key)
            .filter_map(|m| m[1].parse::<u32>().ok())
            .min()
            .unwrap_or(0);
        let shifted = bound
            .replace_all(&key, |m: &regex::Captures<'_>| {
                format!("_b{}", m[1].parse::<u32>().unwrap() - start)
            })
            .into_owned();
        let mut shapes = vec![key.as_str()];
        let bare = unwrap(&key);
        let sides;
        if let Some(i) = top(bare, '↔', 0)
            && top(bare, '↔', i + 3).is_none()
        {
            sides = [squash(unwrap(&bare[..i])), squash(unwrap(&bare[i + 3..]))];
            if sides.iter().all(|v| !v.is_empty()) {
                shapes.extend(sides.iter().map(String::as_str))
            }
        }
        let fits = shapes
            .into_iter()
            .map(|s| {
                let mut seen = HashMap::new();
                bound
                    .replace_all(s, |m: &regex::Captures<'_>| {
                        let len = seen.len();
                        let id = seen.entry(m[0].to_string()).or_insert(len);
                        format!("_b{id}")
                    })
                    .into_owned()
            })
            .collect();
        Self {
            text: bound.replace_all(&key, "").into_owned(),
            key: Some(shifted),
            fits,
        }
    }
}
pub fn residual(value: &str) -> (String, Option<String>) {
    if !value.contains('⊢') && !value.contains("|-") {
        return (value.into(), Some(value.into()));
    }
    let mut blocks = vec![];
    let mut current = String::new();
    for line in value.lines() {
        if re!(r"^\s*case\s+\S").is_match(line) && !current.trim().is_empty() {
            blocks.push(std::mem::take(&mut current))
        }
        current.push_str(line);
        current.push('\n')
    }
    if !current.trim().is_empty() {
        blocks.push(current)
    }
    let mut targets: Vec<String> = vec![];
    let mut goals = vec![];
    for block in blocks {
        let block = block.trim();
        let markers: Vec<_> = re!(r"⊢|\|-").find_iter(block).collect();
        if markers.len() != 1 {
            targets.push(block.into());
            goals.push(block.into());
            continue;
        }
        let marker = &markers[0];
        let target = block[marker.end()..].trim();
        let mut binders = Vec::new();
        let mut names = HashSet::new();
        let mut supported = true;
        for (i, line) in block[..marker.start()]
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .enumerate()
        {
            if i == 0 && line.starts_with("case ") {
                continue;
            }
            let Some(c) = re!(r"^([\p{L}_][\p{L}\p{M}\p{N}_' \t]*)\s*:\s*(.+)$").captures(line)
            else {
                supported = false;
                break;
            };
            let declared = c[1].split_whitespace().collect::<Vec<_>>();
            let ty = c[2].trim();
            if re!(r":=|[✝†]|\.{3}|…").is_match(line)
                || ty.is_empty()
                || declared.iter().any(|s| {
                    !re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_']*$").is_match(s)
                        || *s == "_"
                        || !names.insert(s.to_string())
                })
            {
                supported = false;
                break;
            }
            let mut stack = vec![];
            for c in ty.chars() {
                if "([{".contains(c) {
                    stack.push(c)
                } else if let Some(i) = ")]}".find(c)
                    && stack.pop() != "([{".chars().nth(i)
                {
                    supported = false;
                    break;
                }
            }
            if !stack.is_empty() || !supported {
                supported = false;
                break;
            }
            binders.push(format!("({} : {ty})", declared.join(" ")))
        }
        targets.push(target.into());
        goals.push(if supported && !binders.is_empty() {
            format!("∀ {}, {target}", binders.join(" "))
        } else {
            target.into()
        })
    }
    (
        targets.join("\n"),
        if goals.len() == 1 { goals.pop() } else { None },
    )
}

struct Surface<'a> {
    tokens: Vec<&'a str>,
    close: HashMap<usize, usize>,
    next: usize,
}
fn binder(token: &str) -> Option<&'static str> {
    match token {
        "∀" | "forall" => Some("forall"),
        "∑" => Some("sum"),
        "∏" => Some("prod"),
        _ => None,
    }
}
impl Surface<'_> {
    fn find(&self, mut i: usize, end: usize, needle: &str) -> Option<usize> {
        while i < end {
            if self.tokens[i] == needle {
                return Some(i);
            }
            i = self.close.get(&i).copied().unwrap_or(i) + 1
        }
        None
    }
    fn normalize(
        &mut self,
        start: usize,
        end: usize,
        scope: &HashMap<String, usize>,
        depth: usize,
        sum: bool,
    ) -> Option<Vec<String>> {
        if depth > 64 {
            return None;
        }
        let mut output = vec![];
        let mut i = start;
        while i < end {
            let s = self.tokens[i];
            if sum
                && (binder(s) == Some("forall")
                    || matches!(
                        s,
                        "=" | "≠"
                            | "<"
                            | ">"
                            | "≤"
                            | "≥"
                            | "∧"
                            | "∨"
                            | "→"
                            | "->"
                            | "↔"
                            | "<->"
                            | "∈"
                            | "∉"
                            | "⊆"
                            | "⊂"
                            | "⊇"
                            | "⊃"
                            | ","
                            | ";"
                            | ":"
                    ))
            {
                return None;
            }
            if let Some(binding) = binder(s) {
                let mut local = scope.clone();
                let mut declared = false;
                let mut cursor = i + 1;
                let mut header = vec![binding.into()];
                if binding == "forall" {
                    while cursor < end && matches!(self.tokens[cursor], "(" | "[" | "{") {
                        let close = *self.close.get(&cursor)?;
                        if close >= end {
                            return None;
                        }
                        let open = self.tokens[cursor];
                        let stop = self.tokens[close];
                        if let Some(colon) = self.find(cursor + 1, close, ":") {
                            self.declare(
                                (cursor + 1, colon, close),
                                &mut local,
                                depth,
                                (open, stop),
                                &mut header,
                            )?;
                            declared = true;
                        } else {
                            if open != "[" || cursor + 1 == close {
                                return None;
                            }
                            header.push("[".into());
                            header.extend(self.normalize(
                                cursor + 1,
                                close,
                                &local,
                                depth + 1,
                                false,
                            )?);
                            header.push("]".into());
                        }
                        cursor = close + 1;
                    }
                }
                if self.tokens.get(cursor) != Some(&",") {
                    let comma = self.find(cursor, end, ",")?;
                    let colon = self.find(cursor, comma, ":")?;
                    if binding != "forall" && colon != cursor + 1 {
                        return None;
                    }
                    let mut i = colon + 1;
                    while i < comma {
                        if let Some(end) = self.close.get(&i) {
                            i = end + 1;
                        } else {
                            if binder(self.tokens[i]).is_some() {
                                return None;
                            }
                            i += 1
                        }
                    }
                    self.declare(
                        (cursor, colon, comma),
                        &mut local,
                        depth,
                        ("(", ")"),
                        &mut header,
                    )?;
                    declared = true;
                    cursor = comma;
                }
                if !declared || cursor + 1 >= end {
                    return None;
                }
                output.append(&mut header);
                output.push(",".into());
                output.extend(self.normalize(
                    cursor + 1,
                    end,
                    &local,
                    depth + 1,
                    binding != "forall",
                )?);
                return Some(output);
            }
            if let Some(close) = self.close.get(&i).copied() {
                if self.find(i + 1, close, ":").is_some()
                    && matches!(self.tokens.get(close + 1), Some(&"→" | &"->"))
                {
                    return None;
                }
                output.push(s.into());
                output.extend(self.normalize(i + 1, close, scope, depth + 1, false)?);
                output.push(self.tokens[close].into());
                i = close + 1;
            } else {
                let (head, fields) = s.split_once('.').unwrap_or((s, ""));
                output.push(match scope.get(head) {
                    Some(n) => format!("@bound{n}.{fields}"),
                    None => match s {
                        "ℕ" => "Nat",
                        "ℤ" => "Int",
                        "ℚ" => "Rat",
                        "ℝ" => "Real",
                        "ℂ" => "Complex",
                        "→" => "->",
                        "↔" => "<->",
                        _ => s,
                    }
                    .into(),
                });
                i += 1
            }
        }
        Some(output)
    }
    fn declare(
        &mut self,
        (begin, colon, end): (usize, usize, usize),
        local: &mut HashMap<String, usize>,
        depth: usize,
        (open, close): (&str, &str),
        header: &mut Vec<String>,
    ) -> Option<()> {
        if begin == colon || colon + 1 >= end {
            return None;
        }
        let types = self.normalize(colon + 1, end, local, depth + 1, false)?;
        header.push(open.into());
        for &name in &self.tokens[begin..colon] {
            if name == "_root_"
                || local.contains_key(name)
                || !re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_']*$").is_match(name)
            {
                return None;
            }
            let n = self.next;
            self.next += 1;
            local.insert(name.into(), n);
            header.push(format!("@bound{n}."))
        }
        header.push(":".into());
        header.extend(types);
        header.push(close.into());
        Some(())
    }
}
pub fn surface(s: &str) -> Option<Vec<String>> {
    if mask(s, false).contains('"') {
        return None;
    }
    let source = mask(s, true);
    if re!(r"[∀∃][\p{Lm}\p{M}\p{No}]").is_match(&source) {
        return None;
    }
    let tokens:Vec<_>=re!(r"[\p{L}_][\p{L}\p{M}\p{N}_']*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_']*)*|[0-9]+|<->|->|=>|:=|//|[^\s]").find_iter(&source).map(|m|m.as_str()).collect();
    if tokens.is_empty()
        || tokens.len() > 8192
        || tokens.iter().any(|s| {
            matches!(
                *s,
                "∃" | "exists"
                    | "∫"
                    | "Σ"
                    | "Π"
                    | "⨆"
                    | "⨅"
                    | "fun"
                    | "λ"
                    | "let"
                    | "letI"
                    | "have"
                    | "haveI"
                    | "match"
                    | "by"
                    | "where"
                    | "do"
                    | "if"
                    | "then"
                    | "else"
                    | "↦"
                    | "=>"
                    | ":="
                    | "//"
                    | "|"
                    | "?"
                    | "_"
                    | "⊢"
                    | "'"
                    | "«"
                    | "»"
                    | "\u{60}"
                    | "$"
            )
        })
    {
        return None;
    }
    let mut stack = vec![];
    let mut close = HashMap::new();
    for (i, &t) in tokens.iter().enumerate() {
        if matches!(t, "(" | "[" | "{") {
            stack.push(i)
        } else if matches!(t, ")" | "]" | "}") {
            let start = stack.pop()?;
            if !matches!((tokens[start], t), ("(", ")") | ("[", "]") | ("{", "}")) {
                return None;
            }
            close.insert(start, i);
        }
    }
    if !stack.is_empty() {
        return None;
    }
    let end = tokens.len();
    let mut shape = Surface {
        tokens,
        close,
        next: 0,
    };
    let out = shape.normalize(0, end, &HashMap::new(), 0, false)?;
    (shape.next != 0).then_some(out)
}
