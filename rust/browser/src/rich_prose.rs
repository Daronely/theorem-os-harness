mod bare_math;

use bare_math::bare_math;
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

pub(crate) fn whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'..='\u{000d}' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Text,
    Code,
    Strong,
    Math,
    Display,
}

struct Atom<'a> {
    end: usize,
    kind: Kind,
    text: &'a str,
}

fn supported_environment(name: &str) -> bool {
    matches!(
        name,
        "aligned"
            | "align"
            | "align*"
            | "equation"
            | "equation*"
            | "gather"
            | "gather*"
            | "gathered"
            | "split"
            | "alignat"
            | "alignat*"
            | "alignedat"
            | "array"
            | "darray"
            | "subarray"
            | "smallmatrix"
            | "matrix"
            | "matrix*"
            | "pmatrix"
            | "pmatrix*"
            | "bmatrix"
            | "bmatrix*"
            | "Bmatrix"
            | "Bmatrix*"
            | "vmatrix"
            | "vmatrix*"
            | "Vmatrix"
            | "Vmatrix*"
            | "cases"
            | "dcases"
            | "rcases"
            | "drcases"
    )
}

fn marker<'a>(text: &'a str, prefix: &str) -> Option<(&'a str, usize)> {
    let suffix = text.strip_prefix(prefix)?;
    let letters = suffix.bytes().take_while(u8::is_ascii_alphabetic).count();
    if letters == 0 {
        return None;
    }
    let end = letters + usize::from(suffix.as_bytes().get(letters) == Some(&b'*'));
    (suffix.as_bytes().get(end) == Some(&b'}')).then(|| (&suffix[..end], prefix.len() + end + 1))
}

#[derive(Serialize)]
pub(crate) struct Environment<'a> {
    pub(crate) end: usize,
    pub(crate) text: &'a str,
    pub(crate) complete: bool,
    pub(crate) supported: bool,
}

pub(crate) fn environment(text: &str) -> Option<Environment<'_>> {
    let (first, opening) = marker(text, r"\begin{")?;
    let mut stack = vec![first];
    let mut supported = supported_environment(first);
    let mut complete = true;
    let mut end = text.len();
    for (offset, _) in text[opening..].match_indices('\\') {
        let offset = offset + opening;
        let rest = &text[offset..];
        let escapes = text.as_bytes()[..offset]
            .iter()
            .rev()
            .take_while(|&&c| c == b'\\')
            .count();
        if escapes % 2 != 0 {
            continue;
        }
        if let Some((name, _)) = marker(rest, r"\begin{") {
            stack.push(name);
            supported &= supported_environment(name);
        } else if let Some((name, length)) = marker(rest, r"\end{") {
            if stack.last() == Some(&name) {
                stack.pop();
                if stack.is_empty() {
                    end = offset + length;
                    break;
                }
            } else {
                complete = false;
            }
        }
    }
    Some(Environment {
        end,
        text: &text[..end],
        complete: complete && stack.is_empty(),
        supported,
    })
}

const DELIMITERS: [(&str, &str, Kind); 4] = [
    ("$$", "$$", Kind::Display),
    (r"\[", r"\]", Kind::Display),
    (r"\(", r"\)", Kind::Math),
    ("$", "$", Kind::Math),
];

fn closing(text: &str, close: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    while let Some((index, character)) = chars.next() {
        if text[index..].starts_with(close) {
            return Some(index);
        }
        if character == '\\' {
            chars.next();
        }
    }
    None
}

fn atoms(text: &str) -> Vec<Atom<'_>> {
    let mut atoms = Vec::new();
    let mut start = 0;
    let mut unclosed = false;
    while start < text.len() {
        let rest = &text[start..];
        let push = |atoms: &mut Vec<_>, kind, content, end| {
            atoms.push(Atom {
                end,
                kind,
                text: content,
            });
            end
        };
        if rest.starts_with(r"\$") {
            start = push(&mut atoms, Kind::Text, "$", start + 2);
            continue;
        }
        let ticks = rest.bytes().take_while(|&c| c == b'\x60').count();
        if ticks > 0 {
            if let Some(end) = rest[ticks..].find(&rest[..ticks]) {
                let code = rest[ticks..ticks + end].trim_matches(whitespace);
                start = push(&mut atoms, Kind::Code, code, start + end + ticks * 2);
            } else {
                start = push(&mut atoms, Kind::Text, &rest[..ticks], start + ticks);
            }
            continue;
        }
        if !unclosed && let Some(env) = environment(rest) {
            let kind = if env.complete && env.supported {
                Kind::Display
            } else {
                Kind::Text
            };
            start = push(&mut atoms, kind, env.text, start + env.end);
            continue;
        }
        if let Some(body) = rest.strip_prefix("**")
            && let Some(end) = body.find("**").filter(|&end| end > 0)
        {
            start = push(&mut atoms, Kind::Strong, &body[..end], start + end + 4);
            continue;
        }
        if !unclosed
            && let Some((open, close, kind)) = DELIMITERS
                .into_iter()
                .find(|(open, _, _)| rest.starts_with(open))
        {
            let body = &rest[open.len()..];
            if let Some(end) = closing(body, close).filter(|&end| end > 0) {
                start = push(
                    &mut atoms,
                    kind,
                    &body[..end],
                    start + open.len() + end + close.len(),
                );
                continue;
            }
            // Hold unfinished input as text until its closing delimiter arrives.
            unclosed = true;
        }
        if !unclosed && let Some((end, is_math)) = bare_math(text, start) {
            if is_math {
                start = push(&mut atoms, Kind::Math, &text[start..end], end);
            } else {
                while start < end {
                    let next = start + text[start..].chars().next().unwrap().len_utf8();
                    start = push(&mut atoms, Kind::Text, &text[start..next], next);
                }
            }
            continue;
        }
        let length = rest.chars().next().unwrap().len_utf8();
        start = push(&mut atoms, Kind::Text, &rest[..length], start + length);
    }
    atoms
}

fn utf16_offsets(text: &str, atoms: &[Atom<'_>]) -> Vec<usize> {
    let mut end = 0;
    let mut offset = 0;
    let mut offsets = vec![0];
    for atom in atoms {
        offset += text[end..atom.end].encode_utf16().count();
        offsets.push(offset);
        end = atom.end;
    }
    offsets
}

#[cfg(any(feature = "workbench", feature = "formalization-report"))]
pub(crate) fn atom_ends(text: &str) -> Vec<usize> {
    utf16_offsets(text, &atoms(text))
        .into_iter()
        .skip(1)
        .collect()
}

#[derive(Serialize)]
pub(crate) struct Segment {
    pub kind: Kind,
    pub text: String,
}

pub(crate) fn segments(text: &str) -> Vec<Segment> {
    join(&atoms(text))
}

fn join(atoms: &[Atom<'_>]) -> Vec<Segment> {
    let mut segments: Vec<Segment> = Vec::new();
    for atom in atoms {
        if atom.kind == Kind::Text
            && let Some(last) = segments.last_mut().filter(|last| last.kind == Kind::Text)
        {
            last.text.push_str(atom.text);
        } else if !atom.text.is_empty() {
            segments.push(Segment {
                kind: atom.kind,
                text: atom.text.into(),
            });
        }
    }
    segments
}

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct Range {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Serialize)]
pub(crate) struct Run {
    pub(crate) segments: Vec<Segment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) link: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) marked: Option<bool>,
}

pub(crate) fn linked(text: &str, links: &[Range], marks: &[Range]) -> Vec<Run> {
    let atoms = atoms(text);
    let offsets = utf16_offsets(text, &atoms);

    let touched = |range: &Range| {
        let start = offsets[1..].partition_point(|&end| end <= range.start);
        let end = offsets[..atoms.len()].partition_point(|&start| start < range.end);
        (range.start < range.end && start < end).then_some((start, end))
    };

    let mut spans: Vec<_> = links
        .iter()
        .enumerate()
        .filter_map(|(index, range)| touched(range).map(|(start, end)| (start, index, end)))
        .collect();
    spans.sort_unstable_by_key(|&(start, index, _)| (start, index));
    let mut end = 0;
    spans.retain(|&(start, _, next)| {
        if start < end {
            return false;
        }
        end = next;
        true
    });
    // Marks may overlap anything, and an intersection with an atom marks the atom in full.
    let mut marked = vec![false; atoms.len()];
    for range in marks {
        if let Some((start, end)) = touched(range) {
            marked[start..end].fill(true);
        }
    }

    let mut runs = Vec::new();
    let mut span = 0;
    let mut run_start = 0;
    let mut current = (None, false);
    for (index, &mark) in marked.iter().enumerate() {
        while spans.get(span).is_some_and(|&(_, _, end)| end <= index) {
            span += 1;
        }
        let link = spans
            .get(span)
            .filter(|&&(start, _, _)| start <= index)
            .map(|&(_, index, _)| index);
        if (link, mark) != current {
            if let Some(run) = run(&atoms[run_start..index], current) {
                runs.push(run);
            }
            current = (link, mark);
            run_start = index;
        }
    }
    if let Some(run) = run(&atoms[run_start..], current) {
        runs.push(run);
    }
    runs
}

fn run(atoms: &[Atom<'_>], (link, marked): (Option<usize>, bool)) -> Option<Run> {
    let segments = join(atoms);
    (!segments.is_empty()).then_some(Run {
        segments,
        link,
        marked: marked.then_some(true),
    })
}

fn encode(value: impl Serialize) -> Result<String, JsValue> {
    serde_json::to_string(&value).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub fn rich_prose_segments(text: &str) -> Result<String, JsValue> {
    encode(segments(text))
}

#[wasm_bindgen]
pub fn rich_prose_linked(text: &str, links: &str, marks: &str) -> Result<String, JsValue> {
    let parse = |ranges| {
        serde_json::from_str::<Vec<Range>>(ranges)
            .map_err(|error| JsValue::from_str(&error.to_string()))
    };
    encode(linked(text, &parse(links)?, &parse(marks)?))
}

#[wasm_bindgen]
pub fn rich_prose_environment(text: &str, start_utf16: u32) -> Result<String, JsValue> {
    let mut offset = 0;
    for (start, c) in text.char_indices() {
        if offset == start_utf16 as usize {
            return encode(environment(&text[start..]).map(|mut env| {
                env.end = offset + env.text.encode_utf16().count();
                env
            }));
        }
        offset += c.len_utf16();
    }
    encode(Option::<Environment>::None)
}
