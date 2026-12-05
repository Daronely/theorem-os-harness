//! A lexical index for browser navigation over saved Lean source.
use super::{block_comment, identifier_start, identifier_tail, letter, string};
use unicode_general_category::get_general_category;

#[derive(Debug, PartialEq, Eq)]
pub struct Heading {
    pub line: usize,
    pub name: String,
    pub qualified_name: String,
    pub theorem: bool,
    pub placeholder: bool,
}

/// Mask comments and strings without moving the original UTF-8 line or byte offsets.
pub fn mask_comments_and_strings(source: &str) -> String {
    let mut masked = source.as_bytes().to_vec();
    let mut cursor = 0;
    while cursor < source.len() {
        let rest = &source[cursor..];
        let size = if rest.starts_with("--") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/-") {
            block_comment(rest)
        } else if rest.starts_with('"') {
            string(rest)
        } else {
            cursor += rest.chars().next().unwrap().len_utf8();
            continue;
        };
        for byte in &mut masked[cursor..cursor + size] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
        cursor += size;
    }
    String::from_utf8(masked).unwrap()
}

fn horizontal_trim(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

fn first_word(text: &str) -> (&str, &str) {
    let end = text.find([' ', '\t']).unwrap_or(text.len());
    (&text[..end], horizontal_trim(&text[end..]))
}

fn identifier(text: &str) -> Option<usize> {
    if let Some(quoted) = text.strip_prefix('«') {
        let end = quoted.find('»')?;
        return (end > 0).then_some(end + '«'.len_utf8() + '»'.len_utf8());
    }
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    if !identifier_start(first) {
        return None;
    }
    Some(
        chars
            .find(|&(_, ch)| ch == '.' || !identifier_tail(ch))
            .map_or(text.len(), |(end, _)| end),
    )
}

fn qualified_name(text: &str) -> Option<&str> {
    let mut end = identifier(text)?;
    while let Some(rest) = text[end..].strip_prefix('.') {
        let Some(size) = identifier(rest) else { break };
        end += 1 + size;
    }
    Some(&text[..end])
}

fn command(text: &str) -> Option<(&str, &str)> {
    let mut text = horizontal_trim(text);
    loop {
        let (word, rest) = first_word(text);
        if matches!(word, "noncomputable" | "public" | "private" | "meta") {
            text = rest;
        } else {
            return matches!(word, "namespace" | "section" | "mutual" | "end")
                .then_some((word, rest.trim()));
        }
    }
}

fn after_keyword(mut rest: &str) -> Option<&str> {
    if let Some(params) = horizontal_trim(rest).strip_prefix('(') {
        rest = params.split_once(')')?.1;
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    qualified_name(horizontal_trim(rest))
}

fn declaration(text: &str) -> Option<(&str, bool)> {
    let mut text = horizontal_trim(text);
    while let Some(attribute) = text.strip_prefix("@[") {
        text = horizontal_trim(attribute.split_once(']')?.1);
    }
    loop {
        let (word, rest) = first_word(text);
        if matches!(
            word,
            "private"
                | "protected"
                | "public"
                | "noncomputable"
                | "partial"
                | "unsafe"
                | "nonrec"
                | "scoped"
                | "local"
        ) {
            text = rest;
        } else {
            break;
        }
    }
    let end = text
        .find(|ch: char| !ch.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (keyword, rest) = text.split_at(end);
    let theorem = matches!(keyword, "theorem" | "lemma");
    if !theorem
        && !matches!(
            keyword,
            "def"
                | "abbrev"
                | "opaque"
                | "structure"
                | "class"
                | "inductive"
                | "instance"
                | "axiom"
        )
    {
        return None;
    }
    if keyword == "class"
        && rest.starts_with([' ', '\t'])
        && let Some(suffix) = horizontal_trim(rest).strip_prefix("inductive")
        && let Some(name) = after_keyword(suffix)
    {
        return Some((name, theorem));
    }
    Some((after_keyword(rest)?, theorem))
}

fn word(ch: char) -> bool {
    letter(get_general_category(ch)) || ch.is_numeric() || matches!(ch, '_' | '\'')
}

fn has_placeholder(text: &str) -> bool {
    ["sorry", "admit"].into_iter().any(|key| {
        text.match_indices(key).any(|(start, _)| {
            !text[..start]
                .chars()
                .next_back()
                .is_some_and(|ch| word(ch) || ch == '.')
                && !text[start + key.len()..]
                    .chars()
                    .next()
                    .is_some_and(|ch| word(ch) || matches!(ch, '!' | '?'))
        })
    })
}

pub fn headings(source: &str) -> Vec<Heading> {
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    let masked = mask_comments_and_strings(&source);
    let mut scopes = Vec::new();
    let mut result: Vec<Heading> = Vec::new();
    let mut body_start = None;
    let mut start = 0;
    for (line, text) in masked.split_inclusive('\n').enumerate() {
        let command = command(text.trim_end_matches('\n'));
        let declaration = declaration(text.trim_end_matches('\n'));
        let boundary =
            command.is_some_and(|(keyword, _)| keyword != "mutual") || declaration.is_some();
        if boundary && let Some(previous) = body_start.take() {
            result.last_mut().unwrap().placeholder = has_placeholder(&masked[previous..start]);
        }
        if let Some((keyword, name)) = command {
            match keyword {
                "namespace" => scopes.push(Some(name)),
                "end" => {
                    scopes.pop();
                }
                _ => scopes.push(None),
            }
        }
        if let Some((name, theorem)) = declaration {
            if result.len() == 400 {
                break;
            }
            let qualified_name = if let Some(rooted) = name.strip_prefix("_root_.") {
                rooted.to_owned()
            } else {
                scopes
                    .iter()
                    .flatten()
                    .copied()
                    .chain(std::iter::once(name))
                    .collect::<Vec<_>>()
                    .join(".")
            };
            result.push(Heading {
                line: line + 1,
                name: name.to_owned(),
                qualified_name,
                theorem,
                placeholder: false,
            });
            body_start = Some(start);
        }
        start += text.len();
    }
    if let Some(previous) = body_start {
        result.last_mut().unwrap().placeholder = has_placeholder(&masked[previous..]);
    }
    result
}

pub fn file_name(source: &str, suffix: &str) -> String {
    let headings = headings(source);
    let heading = headings
        .iter()
        .find(|entry| entry.theorem && entry.placeholder)
        .or_else(|| headings.iter().find(|entry| entry.theorem));
    let mut safe = String::new();
    let mut length = 0;
    let mut separating = false;
    for ch in heading.map_or("", |heading| heading.name.as_str()).chars() {
        if letter(get_general_category(ch)) || ch.is_numeric() || matches!(ch, '_' | '.' | '-') {
            if length + ch.len_utf16() > 80 {
                break;
            }
            length += ch.len_utf16();
            safe.push(ch);
            separating = false;
        } else if !separating && length < 80 {
            separating = true;
            length += 1;
            safe.push('_');
        }
    }
    if safe.is_empty() {
        safe.push_str("Submission");
    }
    format!("{safe}{suffix}.lean")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_qualified_names_and_chooses_the_first_real_placeholder() {
        let source = "\
/- theorem hidden : True := sorry -/\r\n\
namespace A\r\n\
@[simp] lemma shown : True := by /- sorry -/ trivial\r\n\
section\r\n\
private axiom evidence : True\r\n\
theorem _root_.«new claim» : True := by sorry\r\n\
end\r\n\
end A\r\n";
        let declarations = headings(source);
        let names: Vec<_> = declarations
            .iter()
            .map(|item| (item.line, item.qualified_name.as_str(), item.placeholder))
            .collect();
        assert_eq!(
            names,
            [
                (3, "A.shown", false),
                (5, "A.evidence", false),
                (6, "«new claim»", true)
            ]
        );
        assert_eq!(
            file_name(source, "-problem"),
            "_root_._new_claim_-problem.lean"
        );
    }
}
