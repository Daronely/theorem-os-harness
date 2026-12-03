use super::vocabulary::{BOILERPLATE, LOW_INFORMATION};
use std::{borrow::Cow, collections::HashSet, sync::LazyLock};

macro_rules! re {
    ($s:literal) => {{
        static RE: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($s).unwrap());
        &*RE
    }};
}
pub(super) use re;
static BOILER: LazyLock<HashSet<&str>> = LazyLock::new(|| BOILERPLATE.split_whitespace().collect());
static LOW: LazyLock<HashSet<&str>> =
    LazyLock::new(|| LOW_INFORMATION.split_whitespace().collect());
pub fn informative(s: &str) -> bool {
    !LOW.contains(s) && !re!(r"^(?:[0-9]+|b[0-9]+)$").is_match(s)
}
pub fn mask(value: &str, strings: bool) -> String {
    let mut chars = value.chars().peekable();
    let mut output = String::new();
    let (mut line, mut block, mut string, mut escape) = (false, 0u32, false, false);
    while let Some(c) = chars.next() {
        if line {
            output.push(if c == '\n' { '\n' } else { ' ' });
            line = c != '\n';
            continue;
        }
        if block > 0 {
            output.push(if c == '\n' { '\n' } else { ' ' });
            if c == '/' && chars.next_if_eq(&'-').is_some() {
                output.push(' ');
                block += 1
            } else if c == '-' && chars.next_if_eq(&'/').is_some() {
                output.push(' ');
                block -= 1
            }
            continue;
        }
        if string {
            output.push(if strings && c != '\n' { ' ' } else { c });
            if escape {
                escape = false
            } else if c == '\\' {
                escape = true
            } else if c == '"' {
                string = false
            }
            continue;
        }
        if c == '-' && chars.next_if_eq(&'-').is_some() {
            output.push_str("  ");
            line = true
        } else if c == '/' && chars.next_if_eq(&'-').is_some() {
            output.push_str("  ");
            block = 1
        } else if c == '"' {
            output.push(if strings { ' ' } else { c });
            string = true
        } else {
            output.push(c)
        }
    }
    output
}
pub fn lean_text(value: &str) -> String {
    let value = if value.contains("--") || value.contains("/-") || value.contains('"') {
        Cow::Owned(mask(value, true))
    } else {
        Cow::Borrowed(value)
    };
    let value = re!(r"(?-u:\b)_root_\.").replace_all(&value, "");
    re!(r"ℝ≥0∞|ℝ≥0|[ℝℕℤℚℂ∀∃↔→¬∧∨≤≥≠∈∑∏]|<->|->|<=|>=|!=")
        .replace_all(&value, |c: &regex::Captures<'_>| match &c[0] {
            "ℝ≥0∞" => "ENNReal",
            "ℝ≥0" => "NNReal",
            "ℝ" => "Real",
            "ℕ" => "Nat",
            "ℤ" => "Int",
            "ℚ" => "Rat",
            "ℂ" => "Complex",
            "∀" => "forall ",
            "∃" => "exists ",
            "↔" | "<->" => " iff ",
            "→" | "->" => " arrow ",
            "¬" => " not ",
            "∧" => " and ",
            "∨" => " or ",
            "≤" | "<=" => " le ",
            "≥" | ">=" => " ge ",
            "≠" | "!=" => " ne ",
            "∈" => " mem ",
            "∑" => " sum ",
            "∏" => " prod ",
            _ => unreachable!(),
        })
        .into_owned()
}
pub fn canonical(s: &str) -> String {
    lean_text(s)
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\u{feff}')
        .collect()
}
pub fn interface(s: &str) -> String {
    re!(r"[\p{L}_][\p{L}\p{M}\p{N}_']*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_']*)+")
        .replace_all(s, |c: &regex::Captures<'_>| {
            c[0].rsplit('.').next().unwrap().to_owned()
        })
        .into_owned()
}
pub fn camel(s: &str) -> Cow<'_, str> {
    let first = re!(r"([a-z])([A-Z])").replace_all(s, "$1 $2");
    let next = re!(r"([A-Z]+)([A-Z][a-z])").replace_all(&first, "$1 $2");
    if let Cow::Owned(v) = next {
        Cow::Owned(v)
    } else {
        first
    }
}
pub fn terms(value: &str, binders: bool) -> Vec<String> {
    let text = lean_text(value);
    let mut bound = HashSet::new();
    if binders {
        for c in re!(r"(?:[\(\[\{]|(?-u:\b)forall(?-u:\b)|(?-u:\b)exists(?-u:\b)|^|\n)\s*([\p{L}_][\p{L}\p{M}\p{N}_' \t]*?)\s*:").captures_iter(&text){bound.extend(c.get(1).unwrap().as_str().split_whitespace());}
    }
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    for m in re!(r"[\p{L}\p{N}_][\p{L}\p{M}\p{N}_'.]*").find_iter(&text) {
        for part in m.as_str().split('.').filter(|p| !bound.contains(p)) {
            let camel = camel(part);
            let mut pieces = camel
                .split(|c: char| c == '_' || c.is_whitespace())
                .collect::<Vec<_>>();
            if pieces.len() > 1 && !part.contains('_') {
                pieces.push(part)
            }
            for piece in pieces {
                let token = piece.to_lowercase();
                if !token.is_empty()
                    && !BOILER.contains(token.as_str())
                    && (token.len() > 1
                        || !token.is_ascii()
                        || token.bytes().all(|c| c.is_ascii_digit()))
                    && seen.insert(token.clone())
                {
                    output.push(token.clone());
                    if token == "pderiv" {
                        for alias in ["partial", "derivative", "derivatives"] {
                            if seen.insert(alias.into()) {
                                output.push(alias.into())
                            }
                        }
                    }
                }
            }
        }
    }
    output
}
pub fn groups(value: &str, binders: bool) -> Vec<Vec<String>> {
    let text = interface(value);
    let available = terms(&text, binders).into_iter().collect::<HashSet<_>>();
    let mut result = Vec::new();
    for m in re!(r"[\p{L}_][\p{L}\p{M}\p{N}_']*").find_iter(&lean_text(&text)) {
        let mut group = Vec::new();
        for piece in camel(m.as_str()).split(|c: char| c == '_' || c.is_whitespace()) {
            let p = piece.to_lowercase();
            if available.contains(&p) && informative(&p) && !group.contains(&p) {
                group.push(p)
            }
        }
        if !group.is_empty() && !result.contains(&group) {
            result.push(group)
        }
    }
    result
}
pub fn reference(query: &str) -> Option<(&str, bool)> {
    let mut q = query.trim();
    if let Some(m) = re!(r"^#check\s+").find(q) {
        q = &q[m.end()..]
    }
    let q = q.strip_prefix('@').unwrap_or(q);
    if !re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$").is_match(q) {
        return None;
    }
    Some((
        q.strip_prefix("_root_.").unwrap_or(q),
        q.starts_with("_root_."),
    ))
}
pub fn named(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    for m in
        re!(r"[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)+").find_iter(text)
    {
        let prev = text[..m.start()].chars().next_back();
        if prev
            .is_some_and(|c| c == '.' || re!(r"^[\p{L}\p{M}\p{N}_'?!]$").is_match(&c.to_string()))
        {
            continue;
        }
        let name = m.as_str().strip_prefix("_root_.").unwrap_or(m.as_str());
        if !result.contains(&name) {
            result.push(name)
        }
    }
    result
}
pub fn expression(ty: &str) -> String {
    let source = re!(r"^(?:theorem|lemma|def|abbrev|opaque)\s+").replace(ty, "");
    let prefix = re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'.?!]*").find(&source);
    let universe =
        prefix.is_some_and(|p| p.as_str().ends_with('.') && source[p.end()..].starts_with('{'));
    let header = if universe {
        let prefix = prefix.unwrap();
        let Some(last) = source[prefix.end()..].find('}') else {
            return ty.into();
        };
        &source[prefix.end() + last + 1..]
    } else {
        &source[re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'.]*\s*")
            .find(&source)
            .map_or(0, |m| m.end())..]
    };
    let mut depth = 0;
    for (i, c) in header.char_indices() {
        if "([{".contains(c) {
            depth += 1
        } else if ")]}".contains(c) {
            depth -= 1
        } else if c == ':' && depth == 0 {
            let binders = header[..i].trim();
            let body = header[i + 1..].trim();
            return if binders.is_empty() {
                body.into()
            } else {
                format!(
                    "{} {binders}, {body}",
                    if universe { "∀" } else { "forall" }
                )
            };
        }
    }
    ty.into()
}
