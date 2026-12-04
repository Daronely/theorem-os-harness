//! Locate quoted Lean in its original declaration. Internally positions are UTF-8 byte offsets.
use super::text;
use crate::knowledge::archive::arr;
use serde_json::{Value, json};
use std::ops::Range;
use theoremos_lean::declarations::whitespace;
pub(super) type Span = Range<usize>;
pub(super) fn normalized(s: &str) -> String {
    s.split(whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
pub(super) fn u(v: &Value) -> usize {
    v.as_f64().unwrap_or_default() as usize
}
pub(super) fn count(s: &str, at: usize) -> usize {
    s.as_bytes()[..at].iter().filter(|&&b| b == b'\n').count()
}
pub(super) fn line_start(s: &str, at: usize) -> usize {
    s.as_bytes()[..at]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1)
}
pub(super) fn id(c: char) -> bool {
    // The TypeScript aligner checks one UTF-16 code unit next to each name.
    c.len_utf16() == 1
        && crate::terms::re!(r"^[\p{L}\p{N}_'!?₀-ₜᵢ-ᵪ]$").is_match(c.encode_utf8(&mut [0; 4]))
}
pub(super) fn masked(s: &str) -> String {
    let mut out = s.as_bytes().to_vec();
    let mut chars = s.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let next = &s[i..];
        let end = if next.starts_with("--") {
            s[i..].find('\n').map_or(s.len(), |n| i + n)
        } else if next.starts_with("/-") {
            let mut at = i + 2;
            let mut depth = 1;
            while at < s.len() && depth > 0 {
                if s[at..].starts_with("/-") {
                    depth += 1;
                    at += 2;
                } else if s[at..].starts_with("-/") {
                    depth -= 1;
                    at += 2;
                } else {
                    at += s[at..].chars().next().unwrap().len_utf8();
                }
            }
            at
        } else if c == '"' {
            let mut escaped = false;
            let mut end = s.len();
            for (j, t) in s[i + 1..].char_indices() {
                if !escaped && t == '"' {
                    end = i + 2 + j;
                    break;
                }
                escaped = !escaped && t == '\\';
            }
            end
        } else if c == '\'' && !s[..i].chars().next_back().is_some_and(id) {
            let Some(literal) = crate::terms::re!(r"^'(?:\\.|[^\\'\n])'")
                .find(next)
                .filter(|m| next[..m.end()].encode_utf16().count() <= 4)
            else {
                continue;
            };
            i + literal.end()
        } else {
            continue;
        };
        for b in &mut out[i..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        while chars.peek().is_some_and(|(j, _)| *j < end) {
            chars.next();
        }
    }
    String::from_utf8(out).unwrap()
}
pub(super) fn signature(code: &str) -> usize {
    let mut depth = 0usize;
    for (at, c) in code.char_indices() {
        if "([{⦃⟨".contains(c) {
            depth += 1;
        } else if ")]}⦄⟩".contains(c) {
            depth = depth.saturating_sub(1);
        } else if depth == 0
            && (code[at..].starts_with(":=")
                || code[at..].starts_with("where")
                    && !code[..at].chars().next_back().is_some_and(id)
                    && !code[at + 5..].chars().next().is_some_and(id)
                || c == '|'
                    && crate::trim(&code[line_start(code, at)..at]).is_empty()
                    && code[at..].split('\n').next().unwrap().contains("=>"))
        {
            return at;
        }
    }
    code.len()
}
pub(super) struct Quoted {
    value: String,
    offsets: Vec<usize>,
}
impl Quoted {
    pub fn new(source: &str) -> Self {
        let mut value = String::new();
        let mut offsets = Vec::new();
        let mut space = false;
        for (i, c) in source.char_indices() {
            if whitespace(c) {
                space = !value.is_empty();
                continue;
            }
            if space {
                value.push(' ');
                offsets.push(i);
                space = false;
            }
            value.push(c);
            offsets.extend(i..i + c.len_utf8());
        }
        Self { value, offsets }
    }
    fn matches<'a>(&'a self, q: &'a str) -> impl Iterator<Item = (usize, Span)> + 'a {
        let mut cursor = 0;
        std::iter::from_fn(move || {
            if q.is_empty() {
                return None;
            }
            let at = self.value.get(cursor..)?.find(q)? + cursor;
            cursor = at + self.value[at..].chars().next()?.len_utf8();
            Some((at, self.offsets[at]..self.offsets[at + q.len() - 1] + 1))
        })
    }
    pub fn within(&self, q: &str, spans: &[Span]) -> Option<Span> {
        self.matches(&normalized(q))
            .map(|(_, s)| s)
            .find(|s| spans.iter().any(|p| p.start <= s.start && p.end >= s.end))
    }
    pub fn place(&self, steps: &Value) -> (Vec<Vec<Span>>, usize) {
        let mut cursor = 0;
        let mut ambiguous = 0;
        let places = arr(steps)
            .iter()
            .map(|step| {
                let mut first = None;
                let places = arr(&step["lean"])
                    .iter()
                    .filter_map(|v| {
                        let q = normalized(text(v));
                        let mut positions = self.matches(&q);
                        let earliest = positions.next()?;
                        let second = positions.next();
                        if second.is_some() {
                            ambiguous += 1;
                        }
                        let (at, span) = if earliest.0 >= cursor {
                            earliest
                        } else {
                            second
                                .into_iter()
                                .chain(positions)
                                .find(|(at, _)| *at >= cursor)
                                .unwrap_or(earliest)
                        };
                        first = Some(first.map_or(at, |n: usize| n.min(at)));
                        Some(span)
                    })
                    .collect();
                if let Some(at) = first {
                    cursor = at + 1;
                }
                places
            })
            .collect();
        (places, ambiguous)
    }
}
pub(super) fn cp_byte(s: &str, n: usize) -> usize {
    s.char_indices().nth(n).map_or(s.len(), |(at, _)| at)
}
pub(super) fn goals(unit: &Value, source: &str, places: &[Span], block_heads: bool) -> Value {
    if places.is_empty() || arr(&unit["goals"]["tactics"]).is_empty() {
        return Value::Null;
    }
    let mut at = 0;
    let mut lines = Vec::new();
    for line in source.split('\n') {
        lines.push((at, line));
        at += line.len() + 1;
    }
    let first_line = u(&unit["range"]["line"]);
    let offset = |line: usize, col: usize| {
        line.checked_sub(first_line)
            .and_then(|index| {
                lines.get(index).map(|(start, line)| {
                    start
                        + cp_byte(
                            line,
                            col.saturating_sub(if index == 0 {
                                u(&unit["range"]["column"])
                            } else {
                                0
                            }),
                        )
                })
            })
            .unwrap_or(source.len())
    };
    let tactics: Vec<_> = arr(&unit["goals"]["tactics"])
        .iter()
        .map(|t| {
            let r = &t["range"];
            (
                t,
                offset(u(&r["line"]), u(&r["column"]))
                    ..offset(u(&r["endLine"]), u(&r["endColumn"])),
            )
        })
        .collect();
    let contains = |a: &Span, b: &Span| a.start <= b.start && a.end >= b.end;
    let overlaps = |a: &Span, b: &Span| a.start < b.end && b.start < a.end;
    let outer = |indices: Vec<usize>| {
        indices
            .iter()
            .copied()
            .filter(|&i| {
                !indices.iter().any(|&j| {
                    contains(&tactics[j].1, &tactics[i].1)
                        && tactics[j].1.len() > tactics[i].1.len()
                })
            })
            .collect::<Vec<_>>()
    };
    let mut chosen = outer(
        (0..tactics.len())
            .filter(|&i| {
                !tactics[i].1.is_empty() && places.iter().any(|p| contains(p, &tactics[i].1))
            })
            .collect(),
    );
    if chosen.is_empty() {
        let Some(index) = (0..tactics.len())
            .filter(|&i| places.iter().any(|p| overlaps(p, &tactics[i].1)))
            .min_by_key(|&i| tactics[i].1.len())
        else {
            return Value::Null;
        };
        let (item, block) = &tactics[index];
        chosen.push(index);
        if block_heads
            && unit["goals"]["truncated"] != true
            && places.iter().any(|p| p.contains(&block.start))
        {
            let mut inner = outer(
                (0..tactics.len())
                    .filter(|&i| contains(block, &tactics[i].1) && tactics[i].1.len() < block.len())
                    .collect(),
            );
            inner.sort_by_key(|&i| tactics[i].1.start);
            if !inner.is_empty() {
                let mut open = 0i64;
                let mut after = Vec::new();
                let mut total = u(&item["afterCount"]);
                for i in inner {
                    let t = tactics[i].0;
                    let before = u(&t["beforeCount"]) as i64;
                    if open == 0 {
                        after.extend_from_slice(arr(&t["before"]));
                        total += before as usize;
                    } else {
                        open -= before;
                    }
                    open += u(&t["afterCount"]) as i64;
                    if open < 0 {
                        break;
                    }
                }
                if open == 0 {
                    after.extend_from_slice(arr(&item["after"]));
                    after.truncate(4);
                    let end = places
                        .iter()
                        .filter(|p| overlaps(p, block))
                        .map(|p| p.end)
                        .max()
                        .unwrap()
                        .min(block.end);
                    return json!({"before":item["before"],"beforeCount":item["beforeCount"],"after":after,"afterCount":total,"lines":{"start":item["range"]["line"],"end":first_line+count(source,end.saturating_sub(1))}});
                }
            }
        }
    }
    chosen.sort_by_key(|&i| tactics[i].1.start);
    let first = tactics[chosen[0]].0;
    let last = tactics[*chosen.last().unwrap()].0;
    json!({"before":first["before"],"beforeCount":first["beforeCount"],"after":last["after"],"afterCount":last["afterCount"],"lines":{"start":first["range"]["line"],"end":chosen.iter().map(|&i|u(&tactics[i].0["range"]["endLine"])).max()}})
}
