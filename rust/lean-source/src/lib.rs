//! Lexical highlighting for Lean source readers.
use std::ops::Range;
use unicode_general_category::{GeneralCategory as Category, get_general_category};

pub mod outline;

const TOKEN_LIMIT: usize = 8_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Kind {
    Comment,
    Keyword,
    Tactic,
    Placeholder,
    String,
    Number,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Comment => "comment",
            Self::Keyword => "keyword",
            Self::Tactic => "tactic",
            Self::Placeholder => "placeholder",
            Self::String => "string",
            Self::Number => "number",
        }
    }
}

#[derive(Debug)]
struct Token {
    bytes: Range<usize>,
    kind: Kind,
}

fn classify(word: &str) -> Option<Kind> {
    Some(match word {
        "sorry" | "admit" => Kind::Placeholder,
        "import" | "namespace" | "end" | "section" | "variable" | "variables" | "theorem"
        | "lemma" | "def" | "abbrev" | "opaque" | "axiom" | "constant" | "example" | "instance"
        | "class" | "structure" | "inductive" | "deriving" | "where" | "extends" | "open"
        | "export" | "scoped" | "attribute" | "set_option" | "universe" | "universes"
        | "noncomputable" | "private" | "protected" | "mutual" | "partial" | "unsafe"
        | "termination_by" | "decreasing_by" | "macro" | "syntax" | "elab" | "by" | "fun"
        | "forall" | "exists" | "let" | "in" | "if" | "then" | "else" | "match" | "with" | "do"
        | "return" | "have" | "show" | "from" | "suffices" | "Prop" | "Type" | "Sort" | "true"
        | "false" => Kind::Keyword,
        "intro" | "intros" | "exact" | "apply" | "refine" | "constructor" | "cases" | "rcases"
        | "obtain" | "induction" | "simp" | "simp_all" | "simpa" | "simp?" | "dsimp" | "rfl"
        | "rw" | "rwa" | "ring" | "ring_nf" | "linarith" | "nlinarith" | "norm_num" | "omega"
        | "aesop" | "tauto" | "trivial" | "decide" | "native_decide" | "assumption"
        | "contradiction" | "ext" | "congr" | "convert" | "change" | "calc" | "unfold"
        | "specialize" | "subst" | "use" | "left" | "right" | "repeat" | "first" | "all_goals"
        | "any_goals" | "try" | "done" => Kind::Tactic,
        _ => return None,
    })
}

fn letter(category: Category) -> bool {
    matches!(
        category,
        Category::LowercaseLetter
            | Category::ModifierLetter
            | Category::OtherLetter
            | Category::TitlecaseLetter
            | Category::UppercaseLetter
    )
}

fn identifier_start(c: char) -> bool {
    c == '_'
        || if c.is_ascii() {
            c.is_ascii_alphabetic()
        } else {
            letter(get_general_category(c))
        }
}

fn identifier_tail(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || matches!(c, '_' | '\'' | '.' | '!' | '?');
    }
    let category = get_general_category(c);
    letter(category)
        || matches!(
            category,
            Category::DecimalNumber
                | Category::LetterNumber
                | Category::OtherNumber
                | Category::NonspacingMark
                | Category::SpacingMark
                | Category::EnclosingMark
        )
}

fn count_ascii(source: &str, matches: impl FnMut(&u8) -> bool) -> usize {
    source.bytes().take_while(matches).count()
}

fn number(source: &str) -> usize {
    if let Some(hex) = source
        .strip_prefix("0x")
        .or_else(|| source.strip_prefix("0X"))
    {
        let count = count_ascii(hex, u8::is_ascii_hexdigit);
        if count > 0 {
            return 2 + count;
        }
    }
    let head = count_ascii(source, u8::is_ascii_digit);
    if let Some(fraction) = source[head..].strip_prefix('.') {
        let count = count_ascii(fraction, u8::is_ascii_digit);
        if count > 0 {
            return head + 1 + count;
        }
    }
    head
}

fn block_comment(source: &str) -> usize {
    let bytes = source.as_bytes();
    let mut cursor = 2;
    let mut depth = 1;
    while let Some(pair) = bytes.get(cursor..cursor + 2) {
        match pair {
            b"/-" => {
                depth += 1;
                cursor += 2;
            }
            b"-/" => {
                depth -= 1;
                cursor += 2;
                if depth == 0 {
                    return cursor;
                }
            }
            _ => cursor += 1,
        }
    }
    source.len()
}

fn string(source: &str) -> usize {
    let mut chars = source[1..].char_indices();
    while let Some((index, ch)) = chars.next() {
        if ch == '\\' {
            chars.next();
        } else if ch == '"' {
            return index + 2;
        }
    }
    source.len()
}

fn character(source: &str) -> Option<usize> {
    let literal = &source[1..];
    let width = if let Some(escaped) = literal.strip_prefix('\\') {
        let char_end = |size: usize| escaped.as_bytes().get(size) == Some(&b'\'');
        if let Some(digits) = escaped.strip_prefix("u{") {
            let n = count_ascii(digits, u8::is_ascii_hexdigit);
            if n > 0 && digits[n..].starts_with("}'") && n + 6 <= 16 {
                return Some(n + 6);
            }
        } else if let Some(hex) = escaped.strip_prefix('x')
            && count_ascii(hex, u8::is_ascii_hexdigit) >= 2
            && char_end(3)
        {
            return Some(6);
        }
        let next = escaped.chars().next()?;
        if matches!(next, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
            return None;
        }
        1 + next.len_utf8()
    } else {
        let next = literal.chars().next()?;
        if matches!(next, '\'' | '\r' | '\n') {
            return None;
        }
        next.len_utf8()
    };
    literal[width..].starts_with('\'').then_some(width + 2)
}

fn tokens(source: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut start = 0;
    while start < source.len() && tokens.len() < TOKEN_LIMIT {
        let rest = &source[start..];
        let ch = rest.chars().next().unwrap();
        let (size, kind) = if rest.starts_with("--") {
            (rest.find('\n').unwrap_or(rest.len()), Some(Kind::Comment))
        } else if rest.starts_with("/-") {
            (block_comment(rest), Some(Kind::Comment))
        } else if ch == '"' {
            (string(rest), Some(Kind::String))
        } else if ch == '«' {
            (
                rest.find('»').map_or(rest.len(), |i| i + '»'.len_utf8()),
                None,
            )
        } else if ch == '\'' {
            character(rest).map_or((1, None), |size| (size, Some(Kind::String)))
        } else if identifier_start(ch) {
            let size = rest
                .char_indices()
                .skip(1)
                .find(|(_, next)| !identifier_tail(*next))
                .map_or(rest.len(), |(index, _)| index);
            (size, classify(&rest[..size]))
        } else if ch.is_ascii_digit() {
            (number(rest), Some(Kind::Number))
        } else {
            (ch.len_utf8(), None)
        };
        let end = start + size;
        if let Some(kind) = kind {
            tokens.push(Token {
                bytes: start..end,
                kind,
            });
        }
        start = end;
    }
    tokens
}

pub struct Segment<'a> {
    pub text: &'a str,
    pub kind: Option<Kind>,
}

pub struct Line<'a> {
    pub raw: &'a str,
    pub terminated: bool,
    pub segments: Vec<Segment<'a>>,
}

/// Split highlighted source at line breaks while keeping each line's original bytes.
pub fn lines(source: &str) -> impl Iterator<Item = Line<'_>> {
    let tokens = tokens(source);
    let mut next = 0;
    let mut start = 0;
    source
        .split_terminator('\n')
        .chain(source.is_empty().then_some(""))
        .map(move |raw| {
            let end = start + raw.len();
            let mut written = start;
            let mut segments = Vec::new();
            while let Some(token) = tokens.get(next).filter(|token| token.bytes.start < end) {
                let from = token.bytes.start.max(start);
                let to = token.bytes.end.min(end);
                if from > written {
                    segments.push(Segment {
                        text: &source[written..from],
                        kind: None,
                    });
                }
                if to > from {
                    segments.push(Segment {
                        text: &source[from..to],
                        kind: Some(token.kind),
                    });
                    written = to;
                }
                if token.bytes.end > end {
                    break;
                }
                next += 1;
            }
            if written < end {
                segments.push(Segment {
                    text: &source[written..end],
                    kind: None,
                });
            }
            let terminated = source.as_bytes().get(end) == Some(&b'\n');
            start = end + usize::from(terminated);
            Line {
                raw,
                terminated,
                segments,
            }
        })
}

// DOM ranges and String.slice consume UTF-16 positions. Rust keeps byte ranges internally.
pub fn utf16_token_offsets(source: &str) -> Vec<u32> {
    let mut ranges = Vec::new();
    let mut byte = 0;
    let mut unit = 0;
    for token in tokens(source) {
        unit += source[byte..token.bytes.start].encode_utf16().count() as u32;
        let start = unit;
        unit += source[token.bytes.clone()].encode_utf16().count() as u32;
        ranges.extend([start, unit, token.kind as u32]);
        byte = token.bytes.end;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_comments_literals_and_qualified_names_intact() {
        let source = concat!(
            "😀 /- outer\n/- sorry -/ exact -/\n",
            "def «theorem sorry» := \"exact \\\" sorry\"\n",
            "def é : Char := '\\u{1F600}'\nfoo.sorry exact' sorry\n",
            "theorem α₂ : 42 = 0x2a := by norm_num",
        );
        let parts: Vec<_> = tokens(source)
            .into_iter()
            .map(|t| (&source[t.bytes], t.kind))
            .collect();
        assert_eq!(
            parts,
            [
                ("/- outer\n/- sorry -/ exact -/", Kind::Comment),
                ("def", Kind::Keyword),
                ("\"exact \\\" sorry\"", Kind::String),
                ("def", Kind::Keyword),
                ("'\\u{1F600}'", Kind::String),
                ("sorry", Kind::Placeholder),
                ("theorem", Kind::Keyword),
                ("42", Kind::Number),
                ("0x2a", Kind::Number),
                ("by", Kind::Keyword),
                ("norm_num", Kind::Tactic),
            ]
        );
    }

    #[test]
    fn bounds_output_and_keeps_incomplete_tokens() {
        assert_eq!(tokens(&"theorem ".repeat(9000)).len(), TOKEN_LIMIT);
        for (text, kind) in [
            ("/- unfinished /- exact", Kind::Comment),
            ("\"unfinished sorry", Kind::String),
        ] {
            let result = tokens(text);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].bytes, 0..text.len());
            assert_eq!(result[0].kind, kind);
        }
    }
}
