//! Locate review quotations on the original statement and in the Lean source using UTF-16 offsets.
use super::{Value, arr, json, text};
use crate::terms::re;
use std::collections::HashMap;
use theoremos_lean::declarations::whitespace;

const ASPECTS: &[&str] = &[
    "domains",
    "assumptions",
    "conclusions",
    "definitions",
    "quantifierScope",
    "instanceCoherence",
];
const RELATIONS: &[&str] = &["direct", "equivalent", "unresolved", "mismatch"];
fn rank(order: &[&str], value: &Value) -> usize {
    order
        .iter()
        .position(|&name| name == value)
        .unwrap_or(usize::MAX)
}
fn collapsed(input: &str) -> (String, Vec<usize>) {
    let mut string = String::new();
    let mut offsets = Vec::new();
    let mut space = false;
    for (at, ch) in input.char_indices() {
        if whitespace(ch) {
            space = !string.is_empty();
            continue;
        }
        if space {
            string.push(' ');
            offsets.push(at);
            space = false
        }
        string.push(ch);
        offsets.extend(at..at + ch.len_utf8());
    }
    (string, offsets)
}
fn identifier(ch: Option<char>) -> bool {
    ch.is_some_and(|v| re!(r"^[\p{L}\p{N}_'!?₀-ₜᵢ-ᵪ]$").is_match(v.encode_utf8(&mut [0; 4])))
}
struct Lines<'a> {
    masked: &'a str,
    original: Vec<u16>,
    compact: String,
    offsets: Vec<usize>,
    // Byte to UTF-16 offsets agree in the original and masked strings, including comments.
    units: Vec<usize>,
    starts: Vec<usize>,
}
impl<'a> Lines<'a> {
    fn new(source: &str, masked: &'a str) -> Self {
        let (compact, offsets) = collapsed(masked);
        let mut units = vec![0];
        let mut offset = 0;
        for c in masked.chars() {
            offset += c.len_utf16();
            units.extend(std::iter::repeat_n(offset, c.len_utf8()));
        }
        let original = source.encode_utf16().collect::<Vec<_>>();
        let starts = std::iter::once(0)
            .chain(
                original
                    .iter()
                    .enumerate()
                    .filter(|(_, unit)| **unit == 10)
                    .map(|(i, _)| i + 1),
            )
            .collect();
        Self {
            masked,
            compact,
            offsets,
            units,
            original,
            starts,
        }
    }
    fn spans(&self, start: usize, end: usize, out: &mut Vec<Value>) {
        let mut at = self.units[start];
        let end = self.units[end];
        while at < end {
            let line = self.starts.partition_point(|&s| s <= at);
            let first = self.starts[line - 1];
            let stop = end.min(self.starts.get(line).map_or(end, |next| next - 1));
            let mut a = at;
            let mut b = stop;
            let blank = |i: usize| char::from_u32(self.original[i] as u32).is_some_and(whitespace);
            while a < b && blank(a) {
                a += 1
            }
            while b > a && blank(b - 1) {
                b -= 1
            }
            if a < b {
                out.push(json!({"line":line,"start":a-first,"end":b-first}));
            }
            at = stop + 1;
        }
    }
    fn written(&self, needle: &str, regions: &[std::ops::Range<usize>]) -> Vec<Value> {
        let (needle, _) = collapsed(needle);
        let mut out = Vec::new();
        if needle.is_empty() {
            return out;
        }
        let mut from = 0;
        let mut accepted = 0;
        while let Some(offset) = self.compact[from..].find(&needle) {
            let index = from + offset;
            let start = self.offsets[index];
            let end = self.offsets[index + needle.len() - 1] + 1;
            if regions.iter().any(|r| r.start <= start && end <= r.end)
                && !(identifier(self.masked[start..].chars().next())
                    && identifier(self.masked[..start].chars().next_back())
                    || identifier(self.masked[..end].chars().next_back())
                        && identifier(self.masked[end..].chars().next()))
            {
                self.spans(start, end, &mut out);
                accepted += 1;
                if accepted == 64 {
                    break;
                }
                from = index + needle.len();
            } else {
                from = index + self.compact[index..].chars().next().unwrap().len_utf8()
            }
        }
        out
    }
}
fn unit_offset(s: &str, at: usize) -> usize {
    s[..at].encode_utf16().count()
}
fn overlaps(first: &Value, second: &Value) -> bool {
    arr(first).iter().any(|a| {
        arr(second).iter().any(|b| {
            a["line"] == b["line"]
                && a["start"].as_u64() < b["end"].as_u64()
                && b["start"].as_u64() < a["end"].as_u64()
        })
    })
}
fn place_repeats(original: &str, items: &mut [Value]) {
    let starts = items
        .iter()
        .map(|v| v["originalStart"].as_u64())
        .collect::<Vec<_>>();
    for i in 0..items.len() {
        let quote = text(&items[i]["original"]);
        let length = quote.encode_utf16().count() as u64;
        if quote.is_empty() {
            continue;
        }
        let mut copies = Vec::new();
        let mut from = 0;
        while let Some(delta) = original[from..].find(quote) {
            let pos = from + delta;
            copies.push(unit_offset(original, pos) as u64);
            if copies.len() == 16 {
                break;
            }
            from = pos + original[pos..].chars().next().unwrap().len_utf8();
        }
        if copies.len() < 2 {
            continue;
        }
        let agreed = copies.iter().copied().find(|&copy| {
            items.iter().enumerate().any(|(j, other)| {
                let Some(start) = starts[j] else { return false };
                if i == j || !overlaps(&items[i]["lean"], &other["lean"]) {
                    return false;
                }
                let end = start + text(&other["original"]).encode_utf16().count() as u64;
                let inside = |at: u64| start <= at && at + length <= end;
                inside(copy) && copies.iter().filter(|&&at| inside(at)).count() == 1
            })
        });
        if let Some(at) = agreed {
            items[i]["originalStart"] = at.into();
            items[i]["originalEnd"] = (at + length).into();
        }
    }
}
pub(super) fn collect(
    original: &str,
    source: &str,
    masked: &str,
    reviews: &[(&str, &Value)],
    regions: &[std::ops::Range<usize>],
) -> Vec<Value> {
    let lines = Lines::new(source, masked);
    let mut merged = Vec::<Value>::new();
    let mut positions = HashMap::new();
    for (_, review) in reviews {
        for item in arr(&review["correspondences"]) {
            let quote = text(&item["originalFragment"]);
            let candidate = text(&item["candidateFragment"]);
            let key = (text(&item["aspect"]), quote, candidate);
            let explanation = text(&item["explanation"]).trim_matches(whitespace);
            if let Some(&i) = positions.get(&key) {
                let row: &mut Value = &mut merged[i];
                row["reviewers"] = (row["reviewers"].as_u64().unwrap() + 1).into();
                if rank(RELATIONS, &item["relation"]) > rank(RELATIONS, &row["relation"]) {
                    row["relation"] = item["relation"].clone()
                }
                let reasons = row["explanations"].as_array_mut().unwrap();
                if !explanation.is_empty() && !reasons.iter().any(|r| r == explanation) {
                    reasons.push(explanation.into())
                }
                continue;
            }
            let start = original.find(quote).map(|at| unit_offset(original, at));
            let mut lean = lines.written(candidate, regions);
            if lean.is_empty() {
                let header =
                    re!(r"[\s\u{feff}]*:=[\s\u{feff}]*(?:by[\s\u{feff}]+)?sorry[\s\u{feff}]*$")
                        .replace(candidate, "");
                if header != candidate {
                    lean = lines.written(&header, regions)
                }
            }
            positions.insert(key, merged.len());
            merged.push(json!({"aspect":item["aspect"],"relation":item["relation"],"original":quote,"originalStart":start,"originalEnd":start.map(|i|i+quote.encode_utf16().count()),"leanText":candidate,"lean":lean,"reviewers":1,"explanations":(!explanation.is_empty()).then_some(explanation).into_iter().collect::<Vec<_>>() }));
        }
    }
    place_repeats(original, &mut merged);
    merged.sort_by_key(|v| {
        (
            rank(ASPECTS, &v["aspect"]),
            v["originalStart"].as_u64().unwrap_or(u64::MAX),
        )
    });
    merged
}
