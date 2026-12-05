use crate::rich_prose::{atom_ends, whitespace};
use js_sys::RegExp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use wasm_bindgen::prelude::*;

thread_local! {
    static WORD: RegExp = RegExp::new(r"[^\s\p{P}]", "u");
    static WIDE: RegExp =
        RegExp::new(r"[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\p{Script=Hangul}]", "u");
}

fn meaningful(text: &str) -> bool {
    WORD.with(|word| word.test(text))
}

fn collapse(text: &str) -> String {
    text.split(whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[wasm_bindgen]
pub fn covers_all(whole: &str, quote: &str) -> bool {
    let whole = collapse(whole);
    let quote = collapse(quote);
    whole
        .find(&quote)
        .is_some_and(|at| !meaningful(&whole[..at]) && !meaningful(&whole[at + quote.len()..]))
}

#[wasm_bindgen]
pub fn whole_quotes(whole: &str, values: &str) -> Result<Vec<u32>, JsValue> {
    let quotes: Vec<Option<String>> = parse(values)?;
    Ok(
        whole_quote_indices(whole, quotes.iter().map(Option::as_deref))
            .into_iter()
            .map(|index| index as u32)
            .collect(),
    )
}

pub(crate) fn whole_quote_indices<'a>(
    whole: &str,
    quotes: impl Iterator<Item = Option<&'a str>>,
) -> Vec<usize> {
    let mut contains_part = false;
    let mut complete = Vec::new();
    for (index, quote) in quotes.enumerate() {
        if let Some(quote) = quote {
            if covers_all(whole, quote) {
                complete.push(index);
            } else {
                contains_part = true;
            }
        }
    }
    if !contains_part {
        complete.clear();
    }
    complete
}

fn edge(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(|c| {
        whitespace(c)
            || matches!(
                c,
                '.' | ',' | ';' | ':' | '!' | '?' | '。' | '，' | '；' | '：' | '！' | '？' | '、'
            )
    })
}

fn tiny(words: &str) -> bool {
    WIDE.with(|wide| {
        let mut width = 0;
        for c in words.chars().filter(|&c| !whitespace(c) && c != '$') {
            width += if wide.test(c.encode_utf8(&mut [0; 4])) {
                2
            } else {
                1
            };
            if width > 2 {
                return false;
            }
        }
        true
    })
}

#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Range {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

impl Range {
    fn len(self) -> usize {
        self.end - self.start
    }

    fn contains(self, other: Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

/// Coordinates stay in UTF-16 to match browser selections and the saved review evidence.
pub(crate) struct Source {
    text: Vec<u16>,
    atoms: Vec<Range>,
    boundaries: Vec<bool>,
}

impl Source {
    pub(crate) fn new(text: &str) -> Self {
        let offsets = atom_ends(text);
        let text: Vec<_> = text.encode_utf16().collect();
        let mut boundaries = vec![false; text.len() + 1];
        let mut atoms = Vec::new();
        let mut start = 0;
        boundaries[0] = true;
        for end in offsets {
            boundaries[end] = true;
            atoms.push(Range { start, end });
            start = end;
        }
        Self {
            text,
            atoms,
            boundaries,
        }
    }

    fn trim(&self, mut range: Range) -> Range {
        while range.start < range.end
            && edge(self.text[range.start])
            && self.boundaries[range.start + 1]
        {
            range.start += 1;
        }
        while range.end > range.start
            && edge(self.text[range.end - 1])
            && self.boundaries[range.end - 1]
        {
            range.end -= 1;
        }
        range
    }

    pub(crate) fn snap(&self, start: usize, end: usize) -> Option<Range> {
        if start >= end {
            return None;
        }
        let first = self.atoms.partition_point(|atom| atom.end <= start);
        let last = self.atoms.partition_point(|atom| atom.start < end);
        if first >= last {
            return None;
        }
        let range = self.trim(Range {
            start: self.atoms[first].start,
            end: self.atoms[last - 1].end,
        });
        (range.len() > 0).then_some(range)
    }
}

#[derive(Deserialize)]
pub(crate) struct Quote {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) placed: bool,
    #[serde(default)]
    pub(crate) hidden: bool,
}

#[derive(Default)]
struct Group {
    range: Range,
    members: Vec<usize>,
    shown: bool,
    placed: bool,
}

impl Group {
    fn lead(&self, quotes: &[Option<Quote>]) -> usize {
        let shown = |placed: bool| {
            self.members.iter().copied().find(|&i| {
                quotes[i]
                    .as_ref()
                    .is_some_and(|quote| !quote.hidden && (!placed || quote.placed))
            })
        };
        shown(true)
            .or_else(|| shown(false))
            .unwrap_or(self.members[0])
    }

    fn listed(&self, quotes: &[Option<Quote>]) -> impl Iterator<Item = usize> + '_ {
        let lead = self.lead(quotes);
        std::iter::once(lead).chain(self.members.iter().copied().filter(move |&i| i != lead))
    }
}

struct Run {
    range: Range,
    owner: usize,
    merged: BTreeSet<usize>,
}

#[derive(Serialize)]
pub(crate) struct Piece {
    #[serde(flatten)]
    pub(crate) range: Range,
    pub(crate) quote: usize,
    pub(crate) quotes: Vec<usize>,
    pub(crate) wider: Vec<Vec<usize>>,
}

pub(crate) fn pieces(source: &Source, quotes: &[Option<Quote>]) -> Vec<Piece> {
    let mut groups = BTreeMap::<Range, Group>::new();
    for (index, quote) in quotes.iter().enumerate() {
        let Some(quote) = quote else {
            continue;
        };
        let Some(range) = source.snap(quote.start, quote.end) else {
            continue;
        };
        let group = groups.entry(range).or_insert_with(|| Group {
            range,
            ..Group::default()
        });
        group.members.push(index);
        if !quote.hidden {
            group.shown = true;
            group.placed |= quote.placed;
        }
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    groups.sort_by_key(|group| (group.range.len(), group.range.start));

    let mut runs: Vec<Run> = Vec::new();
    for &atom in &source.atoms {
        let around: Vec<_> = groups
            .iter()
            .enumerate()
            .filter(|(_, group)| group.shown && group.range.contains(atom))
            .map(|(index, _)| index)
            .collect();
        let Some(&first) = around.first() else {
            continue;
        };
        let owner = around
            .iter()
            .copied()
            .find(|&i| groups[i].placed)
            .unwrap_or(first);
        let merged = around.into_iter().take_while(|&index| index != owner);
        if let Some(last) = runs
            .last_mut()
            .filter(|last| last.range.end == atom.start && last.owner == owner)
        {
            last.range.end = atom.end;
            last.merged.extend(merged);
        } else {
            runs.push(Run {
                range: atom,
                owner,
                merged: merged.collect(),
            });
        }
    }

    runs.into_iter()
        .filter_map(|run| {
            let includes = |index| index == run.owner || run.merged.contains(&index);
            let range = source.trim(run.range);
            let words = String::from_utf16_lossy(&source.text[range.start..range.end]);
            if !meaningful(&words) {
                return None;
            }
            let owner = &groups[run.owner];
            let finer = groups.iter().enumerate().any(|(index, group)| {
                group.shown
                    && !includes(index)
                    && owner.range.contains(group.range)
                    && group.range.len() < owner.range.len()
            });
            if finer && tiny(&words) {
                return None;
            }
            Some(Piece {
                range,
                quote: owner.lead(quotes),
                quotes: std::iter::once(run.owner)
                    .chain(run.merged.iter().copied())
                    .flat_map(|index| groups[index].listed(quotes))
                    .collect(),
                wider: groups
                    .iter()
                    .enumerate()
                    .filter(|(index, group)| !includes(*index) && group.range.contains(range))
                    .map(|(_, group)| group.members.clone())
                    .collect(),
            })
        })
        .collect()
}

fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub fn quote_range(text: &str, start: u32, end: u32) -> Vec<u32> {
    Source::new(text)
        .snap(start as usize, end as usize)
        .map_or_else(Vec::new, |range| vec![range.start as u32, range.end as u32])
}

#[wasm_bindgen]
pub fn quote_pieces(text: &str, quotes: &str) -> Result<String, JsValue> {
    let quotes: Vec<Option<Quote>> = parse(quotes)?;
    let source = Source::new(text);
    serde_json::to_string(&pieces(&source, &quotes))
        .map_err(|error| JsValue::from_str(&error.to_string()))
}
