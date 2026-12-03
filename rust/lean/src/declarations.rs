//! Lean declaration headers and source regions shared by verification, projections and retrieval.
//! Offsets here are byte offsets into the original UTF-8 text.
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

macro_rules! re {
    ($s:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*RE
    }};
}

pub fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hidden {
    String,
    Comment,
}
pub struct Text<'a> {
    pub raw: &'a str,
    pub masked: String,
    hidden: Vec<(Range<usize>, Hidden)>,
    pub docs: Vec<Range<usize>>,
}
impl<'a> Text<'a> {
    pub fn new(raw: &'a str) -> Self {
        let mut hidden = Vec::new();
        let mut docs = Vec::new();
        let mut masked = raw.as_bytes().to_vec();
        let bytes = raw.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let start = i;
            let kind;
            if bytes[i..].starts_with(b"--") {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                kind = Hidden::Comment;
            } else if bytes[i..].starts_with(b"/-") {
                i += 2;
                let mut depth = 1;
                while i < bytes.len() && depth > 0 {
                    if bytes[i..].starts_with(b"/-") {
                        depth += 1;
                        i += 2;
                    } else if bytes[i..].starts_with(b"-/") {
                        depth -= 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                if depth == 0 && bytes[start..].starts_with(b"/--") {
                    docs.push(start..i);
                }
                kind = Hidden::Comment;
            } else if bytes[i] == b'"' {
                i += 1;
                while i < bytes.len() {
                    let b = bytes[i];
                    i += 1;
                    if b == b'\\' && i < bytes.len() {
                        i += 1;
                    } else if b == b'"' {
                        break;
                    }
                }
                kind = Hidden::String;
            } else {
                i += 1;
                continue;
            }
            for b in &mut masked[start..i] {
                if !matches!(*b, b'\n' | b'\r') {
                    *b = b' ';
                }
            }
            hidden.push((start..i, kind));
        }
        Self {
            raw,
            masked: String::from_utf8(masked).unwrap(),
            hidden,
            docs,
        }
    }
    fn parts(&self, range: Range<usize>, mut append: impl FnMut(&str, Option<Hidden>)) {
        let mut pos = range.start;
        let first = self.hidden.partition_point(|(r, _)| r.end <= pos);
        for (r, kind) in &self.hidden[first..] {
            if r.start >= range.end {
                break;
            }
            if pos < r.start {
                append(&self.raw[pos..r.start], None);
            }
            let end = r.end.min(range.end);
            append(&self.raw[r.start.max(pos)..end], Some(*kind));
            pos = end;
        }
        if pos < range.end {
            append(&self.raw[pos..range.end], None);
        }
    }
    /// Preserve the JavaScript mask's UTF-16 width when exporting variable/open context.
    pub fn context(&self, range: Range<usize>) -> String {
        let mut result = String::new();
        self.parts(range, |s, kind| {
            if kind.is_none() {
                result.push_str(s);
            } else {
                for c in s.chars() {
                    if matches!(c, '\r' | '\n') {
                        result.push(c);
                    } else {
                        for _ in 0..c.len_utf16() {
                            result.push(' ');
                        }
                    }
                }
            }
        });
        result
    }
    fn header(&self, range: Range<usize>) -> String {
        let mut result = String::new();
        let mut space = false;
        self.parts(range, |s, kind| {
            if kind == Some(Hidden::Comment) {
                space = true;
                return;
            }
            for c in s.chars() {
                if kind.is_none() && whitespace(c) {
                    space = true;
                    continue;
                }
                if space && !result.is_empty() {
                    result.push(' ');
                }
                space = false;
                result.push(c);
            }
        });
        result
    }
    fn skip_trivia(&self, mut i: usize) -> usize {
        while i < self.raw.len() {
            let before = i;
            i = self.raw.len() - self.raw[i..].trim_start_matches(whitespace).len();
            let span = self.hidden.partition_point(|(r, _)| r.end <= i);
            if let Some((r, Hidden::Comment)) = self.hidden.get(span)
                && r.start == i
            {
                i = r.end;
                continue;
            }
            if before == i {
                break;
            }
        }
        i
    }
}

pub(crate) fn name_char(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || "_'.!?".contains(c);
    }
    re!(r"^[\p{L}\p{M}\p{N}]$").is_match(c.encode_utf8(&mut [0; 4]))
}
fn word(text: &str, i: usize, word: &str) -> bool {
    text[i..].starts_with(word)
        && !text[..i].chars().next_back().is_some_and(name_char)
        && !text[i + word.len()..].chars().next().is_some_and(name_char)
}
/// A prepared task must index every theorem and lemma, even when a header was malformed.
pub fn all_theorems_indexed(source: &str, regions: &[Region<'_>]) -> bool {
    let masked = masked(source);
    let offsets: std::collections::HashSet<_> = regions
        .iter()
        .filter(|r| r.kind == "theorem")
        .map(|r| r.start)
        .collect();
    re!(r"theorem|lemma")
        .find_iter(&masked)
        .all(|m| !word(&masked, m.start(), m.as_str()) || offsets.contains(&m.start()))
}
pub(crate) fn starts_command(text: &str) -> bool {
    if text.starts_with("@[") || text.starts_with('#') {
        return true;
    }
    re!(r"^(?:theorem|lemma|def|abbrev|opaque|instance|example|class|structure|inductive|coinductive|axiom|constants?|variables?|universes?|namespace|section|end|mutual|open|export|include|omit|set_option|attribute|local|scoped|noncomputable|private|protected|public|unsafe|partial|nonrec|meta|syntax|macro|elab|notation|infix[lr]?|prefix|postfix|initialize|builtin_initialize|import)").find(text)
       .is_some_and(|m|!text[m.end()..].chars().next().is_some_and(name_char))
}
fn instance_attribute(raw: &str, pos: usize) -> bool {
    let mut units = 0;
    let start = raw[..pos]
        .char_indices()
        .rev()
        .find_map(|(i, c)| {
            units += c.len_utf16();
            (units >= 256).then_some(i)
        })
        .unwrap_or(0);
    let before = &raw[start..pos];
    let spaced = before.trim_end_matches(whitespace);
    if spaced.len() != before.len()
        && spaced.ends_with("deriving")
        && word(spaced, spaced.len() - 8, "deriving")
    {
        return true;
    }
    let Some(open) = before.rfind('[') else {
        return false;
    };
    let prefix = before[..open].trim_end_matches(whitespace);
    let attribute = prefix.ends_with("attribute") && word(prefix, prefix.len() - 9, "attribute");
    (prefix.ends_with('@') || attribute)
        && re!(r#"^\[(?:[^\[\]"]*,)?\s*(?:(?:local|scoped)\s*|-\s*)?$"#).is_match(&before[open..])
}
fn equation_arrow(text: &Text<'_>, start: usize) -> bool {
    let mut stack = Vec::new();
    let clean = &text.masked;
    let mut i = start + 1;
    while i < clean.len() {
        let c = clean[i..].chars().next().unwrap();
        if c == '\''
            && !clean[..i].chars().next_back().is_some_and(name_char)
            && let Some(m) = re!(
                r"^'(?:\\(?:u\{[\da-fA-F]+\}|u[\da-fA-F]{4}|x[\da-fA-F]{2}|[^\r\n])|[^'\\\r\n])'"
            )
            .find(&clean[i..])
        {
            i += m.end();
            continue;
        }
        if stack.is_empty() {
            if clean[i..].starts_with("=>") {
                return true;
            }
            if clean[i..].starts_with(":=")
                || clean[i..].starts_with("->")
                || "=→≤≥≠∧∨↔∈∉".contains(c)
                || ["fun", "λ", "match"].iter().any(|w| word(clean, i, w))
            {
                return false;
            }
        }
        match c {
            '(' => stack.push(')'),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            ')' | ']' | '}' if stack.pop() != Some(c) => return false,
            _ => (),
        }
        i += c.len_utf8();
    }
    false
}

fn header_end(text: &Text<'_>, start: usize, instance: bool, mode: Mode) -> Option<usize> {
    let clean = &text.masked;
    let mut depths = [0u32; 3];
    let mut local_bindings = 0;
    let mut match_type = false;
    let mut i = start;
    while i < clean.len() {
        let c = clean[i..].chars().next().unwrap();
        if depths == [0; 3] {
            if matches!(c, 'l' | 'h')
                && let Some(w) = ["letI", "haveI", "let", "have"]
                    .into_iter()
                    .find(|w| word(clean, i, w))
            {
                local_bindings += 1;
                i += w.len();
                continue;
            }
            if c == 'm' && word(clean, i, "match") {
                match_type = true;
            }
            if clean[i..].starts_with(":=") {
                if local_bindings == 0 {
                    return Some(i);
                }
                local_bindings -= 1;
                i += 2;
                continue;
            }
            if instance && c == 'w' && word(clean, i, "where") {
                let next = text.skip_trivia(i + 5);
                if mode == Mode::Projection
                    || (mode == Mode::Named
                        && (next == clean.len()
                            || (clean[i..next].contains('\n')
                                && starts_command(&text.raw[next..]))))
                {
                    return Some(i);
                }
            }
            if c == '|'
                && !match_type
                && !clean[i..].starts_with("||")
                && !clean[i..].starts_with("|>")
                && text.raw[..i]
                    .rsplit('\n')
                    .next()
                    .is_some_and(|s| s.chars().all(whitespace))
                && equation_arrow(text, i)
            {
                return Some(i);
            }
        }
        match c {
            '(' => depths[0] += 1,
            '[' => depths[1] += 1,
            '{' => depths[2] += 1,
            ')' => depths[0] = depths[0].saturating_sub(1),
            ']' => depths[1] = depths[1].saturating_sub(1),
            '}' => depths[2] = depths[2].saturating_sub(1),
            _ => (),
        }
        i += c.len_utf8();
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Named,
    Projection,
    LegacyWhere,
}

pub struct Header<'a> {
    pub start: usize,
    pub name: &'a str,
    pub kind: &'static str,
    pub declaration_type: String,
    parameters: usize,
    body: usize,
    first_term: usize,
    where_body: bool,
}

pub fn named_headers<'a>(text: &Text<'a>) -> Vec<Header<'a>> {
    headers(text, Mode::Named)
}

fn after_priority(text: &Text<'_>, start: usize) -> usize {
    let clean = &text.masked;
    if !clean[start..].starts_with('(') {
        return start;
    }
    let priority = text.skip_trivia(start + 1);
    if !clean[priority..].starts_with("priority")
        || !clean[text.skip_trivia(priority + 8)..].starts_with(":=")
    {
        return start;
    }
    let mut depth = 0;
    for (i, c) in clean[start..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return text.skip_trivia(start + i + 1);
                }
            }
            _ => (),
        }
    }
    clean.len()
}

fn headers<'a>(text: &Text<'a>, mode: Mode) -> Vec<Header<'a>> {
    let mut result = Vec::new();
    let clean = &text.masked;
    let mut cursor = 0;
    while let Some(m) = re!(r"theorem|lemma|def|instance|opaque|abbrev").find_at(clean, cursor) {
        let keyword = m.as_str();
        cursor = m.end();
        if !word(clean, m.start(), keyword)
            || (keyword == "instance" && instance_attribute(text.raw, m.start()))
        {
            continue;
        }
        let mut start = text.skip_trivia(cursor);
        let projection_instance = mode == Mode::Projection && keyword == "instance";
        if projection_instance {
            start = after_priority(text, start);
        }
        let name = re!(r"^[\p{L}\p{M}\p{N}_'][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}\p{M}\p{N}_'][\p{L}\p{M}\p{N}_'?!]*)*").find(&text.raw[start..]).map_or("", |m| m.as_str());
        if name.is_empty() && !projection_instance {
            continue;
        }
        let parameters = start + name.len();
        cursor = parameters;
        let Some(end) = header_end(text, cursor, keyword == "instance", mode) else {
            continue;
        };
        let where_body = clean[end..].starts_with("where");
        let assignment = clean[end..].starts_with(":=");
        let body = end
            + if where_body {
                5
            } else if assignment {
                2
            } else {
                0
            };
        result.push(Header {
            start: m.start(),
            name,
            parameters,
            body,
            where_body,
            kind: match keyword {
                "instance" => "instance",
                "theorem" | "lemma" => "theorem",
                _ => "definition",
            },
            declaration_type: text.header(start..end),
            first_term: if assignment {
                text.skip_trivia(body)
            } else {
                body
            },
        });
        cursor = body.max(end + 1);
    }
    result
}

pub struct Region<'a> {
    pub start: usize,
    pub body: usize,
    pub end: usize,
    pub first_term: usize,
    pub parameters: usize,
    pub name: &'a str,
    pub kind: &'static str,
    pub declaration_type: String,
}

fn indentation(s: &str) -> usize {
    s.chars()
        .take_while(|c| whitespace(*c))
        .map(char::len_utf16)
        .sum()
}

pub fn masked(source: &str) -> String {
    Text::new(source).masked
}

pub fn scan(source: &str, mode: Mode) -> Vec<Region<'_>> {
    let text = Text::new(source);
    headers(&text, mode)
        .into_iter()
        .map(|header| {
            let line_start = source[..header.start].rfind('\n').map_or(0, |i| i + 1);
            let indent = indentation(&source[line_start..header.start]);
            let term = if mode == Mode::LegacyWhere {
                header.body
            } else {
                header.first_term
            };
            let mut end = source.len();
            let mut cursor = term;
            while let Some(nl) = source[cursor..].find('\n') {
                let start = cursor + nl + 1;
                let line_end = source[start..]
                    .find('\n')
                    .map_or(source.len(), |i| start + i);
                let line = &source[start..line_end];
                let boundary = if header.where_body {
                    &text.masked[start..line_end]
                } else {
                    line
                };
                let trimmed = boundary.trim_matches(whitespace);
                if !trimmed.is_empty()
                    && !trimmed.starts_with("--")
                    && indentation(line) <= indent
                    && (!header.where_body || starts_command(trimmed))
                {
                    end = start;
                    break;
                }
                cursor = line_end;
            }
            Region {
                start: header.start,
                body: header.body,
                parameters: header.parameters,
                first_term: header.first_term,
                end,
                name: header.name,
                kind: header.kind,
                declaration_type: header.declaration_type,
            }
        })
        .collect()
}

/// Namespaces at each named declaration, in lexical order. Historical region
/// checks also resolve names against the current named declaration index.
pub fn qualified_names(source: &str, regions: &[Region<'_>]) -> Vec<String> {
    scoped_names(source, regions)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}
pub fn scoped_names(source: &str, regions: &[Region<'_>]) -> Vec<(String, String)> {
    let text = Text::new(source);
    let mut scopes: Vec<Option<String>> = Vec::new();
    let mut commands = re!(r"(?m)^[ \t]*(?:(?:noncomputable|public|private|meta)[ \t]+)*(namespace|section|mutual|end)(?:[ \t]+([^\n]*))?[ \t]*\r?$")
        .captures_iter(&text.masked).peekable();
    regions
        .iter()
        .map(|region| {
            while commands
                .peek()
                .is_some_and(|c| c.get(0).unwrap().start() < region.start)
            {
                let c = commands.next().unwrap();
                match &c[1] {
                    "namespace" => scopes.push(Some(
                        c.get(2)
                            .map(|s| text.context(s.range()).trim_matches(whitespace).to_owned())
                            .unwrap_or_default(),
                    )),
                    "end" => {
                        scopes.pop();
                    }
                    _ => scopes.push(None),
                }
            }
            let namespace = scopes
                .iter()
                .flatten()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(".");
            let qualified = if let Some(name) = region.name.strip_prefix("_root_.") {
                name.to_owned()
            } else if namespace.is_empty() {
                region.name.to_owned()
            } else {
                format!("{namespace}.{}", region.name)
            };
            (namespace, qualified)
        })
        .collect()
}

pub fn without_comments(source: &str) -> String {
    let text = Text::new(source);
    let mut out = String::with_capacity(source.len());
    text.parts(0..source.len(), |part, kind| {
        if kind != Some(Hidden::Comment) {
            out.push_str(part);
            return;
        }
        for c in part.chars() {
            if matches!(c, '\r' | '\n') {
                out.push(c);
            } else {
                out.extend(std::iter::repeat_n(' ', c.len_utf16()));
            }
        }
    });
    out
}
