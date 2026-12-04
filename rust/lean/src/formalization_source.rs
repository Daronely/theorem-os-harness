//! Admit the statement subset supported by formalization and erase all theorem proofs before compilation.
use crate::declarations::{
    Mode, Region, masked, qualified_names, scan, whitespace, without_comments,
};
use crate::image::hash;
use regex::Regex;
use serde_json::{Value, json};
use std::{collections::HashSet, ops::Range, sync::LazyLock};

pub const MAX_BYTES: usize = 128 * 1024;
const UNSUPPORTED: &str = "formalization_unsupported_declaration";
const FLATTENED: &str = "formalization_unsupported_declaration: multiple Lean declarations share one physical line. Restore the original line breaks and indentation before resubmitting.";
const WS: &str = r"[\p{Zs}\t\n\x0b\x0c\r\x{2028}\x{2029}\x{feff}]";
const NAME: &str = r"[\p{L}_][\p{L}\p{M}\p{N}_']*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_']*)*";

macro_rules! re {
    ($s:literal) => {{
        static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*RE
    }};
}

fn name_char(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || matches!(c, '_' | '\'');
    }
    re!(r"^[\p{L}\p{M}\p{N}]$").is_match(c.encode_utf8(&mut [0; 4]))
}

fn words(s: &str) -> impl Iterator<Item = regex::Match<'_>> {
    re!(r"[\p{L}\p{M}\p{N}_']+").find_iter(s)
}

fn admission_text(statement: &str) -> String {
    let mut clean = masked(statement).into_bytes();
    let text = std::str::from_utf8(&clean).unwrap();
    let mut ranges = Vec::new();
    let mut pos = 0;
    while let Some(literal) =
        re!(r"'(?:\\(?:u\{[0-9a-fA-F]+\}|u[0-9a-fA-F]{4}|x[0-9a-fA-F]{2}|[^\r\n])|[^'\\\r\n])'")
            .find_at(text, pos)
    {
        if text[..literal.start()]
            .chars()
            .next_back()
            .is_some_and(name_char)
        {
            pos = literal.start() + 1;
        } else {
            pos = literal.end();
            ranges.push(literal.range());
        }
    }
    for range in ranges {
        clean[range].fill(b' ')
    }
    String::from_utf8(clean).unwrap()
}

fn forbidden(clean: &str, statement: &str) -> bool {
    clean.contains('#')
        || words(clean).any(|token| {
            matches!(
                token.as_str(),
                "axiom"
                    | "constant"
                    | "sorryAx"
                    | "unsafe"
                    | "partial"
                    | "partial_fixpoint"
                    | "initialize"
                    | "builtin_initialize"
                    | "macro"
                    | "macro_rules"
                    | "elab"
                    | "elab_rules"
                    | "syntax"
                    | "example"
                    | "opaque"
                    | "set_option"
                    | "run_cmd"
                    | "run_elab"
                    | "run_tac"
                    | "run_meta"
                    | "deriving"
            )
        })
        || re!(r"(?-u:\b)[smf]!").find_iter(clean).any(|m| {
            statement[m.end()..]
                .trim_start_matches(whitespace)
                .starts_with('"')
        })
}

// Commands can be more deeply indented than the declaration whose proof precedes them.
fn command_lines(clean: &str) -> Vec<usize> {
    let command = re!(
        r"^[ \t]*(?:(?:noncomputable|public|private|protected|nonrec|unsafe|scoped|local|partial)[ \t]+)*(?:namespace|section|end|variables?|universes?|import|include|omit|open|attribute|structure|inductive|class|mutual|instance|theorem|lemma|def|abbrev|constant|axiom|opaque|syntax|macro|elab|run_cmd|run_elab|deriving)"
    );
    let starts = std::iter::once(0).chain(clean.char_indices().filter_map(|(i, c)| {
        matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}').then_some(i + c.len_utf8())
    }));
    starts
        .filter(|&start| {
            command.find(&clean[start..]).is_some_and(|m| {
                clean[start + m.end()..]
                    .chars()
                    .next()
                    .is_none_or(whitespace)
            })
        })
        .collect()
}

fn consume_binders(line: &str, stack: &mut Vec<char>) -> Result<(), String> {
    for c in line.chars() {
        match c {
            '(' => stack.push(')'),
            '[' => stack.push(']'),
            '{' => stack.push('}'),
            '⦃' => stack.push('⦄'),
            ')' | ']' | '}' | '⦄' => match stack.pop() {
                Some(expected) if expected == c => (),
                _ => return Err(UNSUPPORTED.into()),
            },
            _ if stack.is_empty() && !whitespace(c) => return Err(UNSUPPORTED.into()),
            _ => (),
        }
    }
    Ok(())
}

fn exterior_commands(clean: &str, regions: &[Region<'_>]) -> Result<(), String> {
    let mut exterior = String::new();
    let mut cursor = 0;
    for r in regions {
        let start = clean[..r.start].rfind('\n').map_or(0, |i| i + 1);
        if start < cursor
            || !re!(r"^(?:(?:noncomputable|public|protected|nonrec)[ \t]+)*$")
                .is_match(clean[start..r.start].trim_start_matches(whitespace))
        {
            return Err(UNSUPPORTED.into());
        }
        exterior.push_str(&clean[cursor..start]);
        exterior.push('\x01');
        // Preserve line breaks and put a marker between neighboring variable continuations.
        exterior.extend(
            clean[start..r.end]
                .chars()
                .skip(1)
                .map(|c| if matches!(c, '\r' | '\n') { c } else { ' ' }),
        );
        cursor = r.end;
    }
    exterior.push_str(&clean[cursor..]);
    static ORDINARY: LazyLock<Regex> = LazyLock::new(|| {
        let names = format!(r"{NAME}(?:[ \t]+{NAME})*");
        Regex::new(&format!(r"^(?:(?:import|universes?|include|omit){WS}+{names}|namespace{WS}+{NAME}|(?:(?:noncomputable|public){WS}+)?section(?:{WS}+{NAME})?|end(?:{WS}+{NAME})?|open{WS}+(?:scoped{WS}+)?{names})$")).unwrap()
    });
    let mut stack = Vec::new();
    let mut variable = false;
    for line in exterior
        .split('\n')
        .map(|s| s.trim_matches(whitespace))
        .filter(|s| !s.is_empty())
    {
        if line == "\x01" {
            if !stack.is_empty() {
                return Err(UNSUPPORTED.into());
            }
            variable = false;
        } else if !stack.is_empty() {
            consume_binders(line, &mut stack)?;
        } else if let Some(binders) = line
            .strip_prefix("variables")
            .or_else(|| line.strip_prefix("variable"))
            .filter(|s| s.starts_with(whitespace) && !s.trim_start_matches(whitespace).is_empty())
        {
            variable = true;
            consume_binders(binders.trim_start_matches(whitespace), &mut stack)?;
        } else if variable && line.starts_with(['(', '[', '{', '⦃']) {
            consume_binders(line, &mut stack)?;
        } else {
            variable = false;
            if !ORDINARY.is_match(line)
                || (line.starts_with("open") && words(line).any(|w| w.as_str() == "in"))
            {
                return Err(UNSUPPORTED.into());
            }
        }
    }
    if stack.is_empty() {
        Ok(())
    } else {
        Err(UNSUPPORTED.into())
    }
}

fn check_holes(statement: &str, clean: &str, bodies: &[Range<usize>]) -> Result<(), String> {
    let explicit = words(clean)
        .filter(|t| matches!(t.as_str(), "sorry" | "admit"))
        .map(|m| m.range());
    let inferred = clean.match_indices(['_', '?']).filter_map(|(i, hole)| {
        let prev = clean[..i].chars().next_back();
        if prev.is_some_and(name_char) {
            return None;
        }
        if hole == "_"
            && (prev == Some('.')
                || clean[i + 1..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '.' || name_char(c)))
        {
            return None;
        }
        Some(i..i + 1)
    });
    for hole in explicit.chain(inferred) {
        let i = bodies.partition_point(|r| r.end <= hole.start);
        if bodies.get(i).is_none_or(|r| !r.contains(&hole.start)) {
            let prefix = &statement[..hole.start];
            let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
            let column = prefix.rsplit('\n').next().unwrap().encode_utf16().count() + 1;
            return Err(format!(
                "formalization_placeholder_outside_proof: {:?} at line {line}, column {column} (UTF-16)",
                &clean[hole]
            ));
        }
    }
    Ok(())
}

struct Inspection {
    statement: String,
    targets: Vec<(String, String)>,
    bodies: Vec<Range<usize>>,
}

fn inspect(source: &str) -> Result<Inspection, String> {
    if source.is_empty()
        || source.len() > MAX_BYTES
        || source
            .bytes()
            .any(|b| matches!(b, 0..=8 | 11..=12 | 14..=31 | 127))
    {
        return Err("formalization_source_invalid".into());
    }
    // The JS source contract masks comments to their UTF-16 width. Scan that statement in UTF-8 bytes.
    let statement = without_comments(source);
    let clean = admission_text(&statement);
    if forbidden(&clean, &statement) {
        return Err(UNSUPPORTED.into());
    }
    let mut regions = scan(&statement, Mode::Named);
    if regions.len() > 256 || !regions.iter().any(|r| r.kind == "theorem") {
        return Err("formalization_targets_missing".into());
    }
    let qualified = qualified_names(&statement, &regions);
    let mut basenames = HashSet::new();
    for (r, name) in regions.iter().zip(&qualified) {
        if !basenames.insert(r.name.rsplit('.').next().unwrap())
            || !re!(r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$")
                .is_match(name)
        {
            return Err("formalization_declarations_ambiguous".into());
        }
    }
    let offsets = words(&clean)
        .filter(|w| {
            matches!(
                w.as_str(),
                "theorem" | "lemma" | "def" | "abbrev" | "instance"
            )
        })
        .map(|w| w.start());
    if !offsets.eq(regions.iter().map(|r| r.start)) {
        return Err(UNSUPPORTED.into());
    }
    let commands = command_lines(&clean);
    let mut previous: Option<(usize, usize)> = None;
    for r in &mut regions {
        if let Some(&next) = commands.get(commands.partition_point(|&i| i <= r.body)) {
            r.end = r.end.min(next);
        }
        if let Some((start, end)) = previous
            && end > r.start
        {
            let line = clean[..r.start].rfind('\n').map_or(0, |i| i + 1);
            return Err(if start >= line {
                FLATTENED
            } else {
                UNSUPPORTED
            }
            .into());
        }
        if r.body > r.end {
            return Err(UNSUPPORTED.into());
        }
        previous = Some((r.start, r.end));
    }
    exterior_commands(&clean, &regions)?;
    let mut targets = Vec::new();
    let mut bodies = Vec::new();
    for (r, name) in regions.into_iter().zip(qualified) {
        if r.kind == "theorem" {
            bodies.push(r.body..r.end);
            targets.push((name, r.declaration_type));
        }
    }
    check_holes(&statement, &clean, &bodies)?;
    Ok(Inspection {
        statement,
        targets,
        bodies,
    })
}

pub fn targets(source: &str) -> Result<Value, String> {
    Ok(Value::Array(
        inspect(source)?
            .targets
            .into_iter()
            .map(|(name, header)| json!({ "name": name, "declarationHash": hash(header) }))
            .collect(),
    ))
}

pub fn erase(source: &str) -> Result<String, String> {
    let Inspection {
        statement, bodies, ..
    } = inspect(source)?;
    let mut result = String::with_capacity(statement.len());
    let mut cursor = 0;
    for body in bodies {
        result.push_str(&statement[cursor..body.start]);
        if !statement[..body.start].ends_with(":=") {
            result.push_str(":=")
        }
        result.push_str(" by sorry\n");
        cursor = body.end;
    }
    result.push_str(&statement[cursor..]);
    Ok(result)
}

pub fn has_erased(source: &str) -> Result<bool, String> {
    let Inspection {
        statement, bodies, ..
    } = inspect(source)?;
    static ERASED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("^{WS}+by{WS}+sorry{WS}*$")).unwrap());
    Ok(source == statement
        && bodies
            .into_iter()
            .all(|body| source[..body.start].ends_with(":=") && ERASED.is_match(&source[body])))
}
