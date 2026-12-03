//! Read-only passage search over verified continuation attachments.
use super::snapshot::{self, Attachment, Snapshot};
use icu_properties::{
    CodePointMapData,
    props::{GeneralCategory as Category, GeneralCategoryGroup as Group, Script},
};
use regex::Regex;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
    ops::Range,
    sync::LazyLock,
};
use unicode_normalization::UnicodeNormalization;

const KINDS: [&str; 4] = ["proof-source", "research-notes", "diagnostics", "reference"];
const OPTIONS: &str = "math_continuation_search_options_invalid";
const MAX_QUERY_TERMS: usize = 512;
const TARGET: usize = 1200;
const MAX_PASSAGE: usize = 4000;
static PARAGRAPH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\n[ \t\r]*\n(?:[\s&&[^\x85]]|\u{feff})*").unwrap());

fn category(c: char) -> Category {
    CodePointMapData::<Category>::new().get(c)
}

fn han(c: char) -> bool {
    CodePointMapData::<Script>::new().get(c) == Script::Han
}

fn word(c: char) -> bool {
    let gc = category(c);
    Group::Letter.contains(gc) || Group::Number.contains(gc) || Group::Mark.contains(gc)
}

fn normalized(word: &str) -> String {
    word.nfkc().collect::<String>().to_lowercase()
}

fn add_word(terms: &mut Vec<(String, usize)>, term: String, offset: usize) {
    if matches!(
        term.as_str(),
        "an" | "and"
            | "are"
            | "as"
            | "at"
            | "be"
            | "by"
            | "for"
            | "from"
            | "has"
            | "have"
            | "in"
            | "is"
            | "it"
            | "its"
            | "of"
            | "on"
            | "or"
            | "that"
            | "the"
            | "this"
            | "to"
            | "was"
            | "we"
            | "were"
            | "which"
            | "with"
    ) {
        return;
    }
    let mut chars = term.chars();
    if chars.next().is_some_and(|first| {
        first.len_utf16() > 1 || chars.next().is_some() || Group::Number.contains(category(first))
    }) {
        terms.push((term, offset));
    }
}

// Offsets always refer to the original text, before normalization.
fn terms(text: &str) -> Vec<(String, usize)> {
    let mut result = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut units = 0;
    while let Some((start, first)) = chars.next() {
        let offset = units;
        units += first.len_utf16();
        if han(first) {
            let mut previous = (start, offset);
            while let Some((i, c)) = chars.next_if(|(_, c)| han(*c)) {
                result.push((text[previous.0..i + c.len_utf8()].into(), previous.1));
                previous = (i, units);
                units += c.len_utf16();
            }
            if previous.0 == start {
                result.push((first.to_string(), offset));
            }
        } else if word(first) {
            let mut previous = category(first);
            let mut parts = Vec::new();
            while let Some((i, c)) = chars.next_if(|(_, c)| word(*c)) {
                let next = category(c);
                if (previous == Category::LowercaseLetter && next == Category::UppercaseLetter)
                    || (Group::Letter.contains(previous) && Group::Number.contains(next))
                    || (Group::Number.contains(previous) && Group::Letter.contains(next))
                {
                    parts.push((i, units));
                }
                previous = next;
                units += c.len_utf16();
            }
            let end = chars.peek().map_or(text.len(), |(i, _)| *i);
            let whole = normalized(&text[start..end]);
            if parts.is_empty() {
                add_word(&mut result, whole, offset);
            } else {
                add_word(&mut result, whole.clone(), offset);
                let mut previous = (start, offset);
                for (i, at) in parts.into_iter().chain([(end, units)]) {
                    let part = normalized(&text[previous.0..i]);
                    if part != whole {
                        add_word(&mut result, part, previous.1);
                    }
                    previous = (i, at);
                }
            }
        }
    }
    result
}

fn split_surrogate(text: &[u16], i: usize) -> bool {
    i > 0 && i < text.len() && (0xdc00..=0xdfff).contains(&text[i])
}

fn passage_ranges(text: &str, units: &[u16]) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mut emit = |mut start: usize, end: usize| {
        while end - start > MAX_PASSAGE {
            let window = &units[start + TARGET..start + MAX_PASSAGE];
            let mut cut = window
                .iter()
                .rposition(|&c| c == 10 || c == 32)
                .map_or(start + MAX_PASSAGE, |i| start + TARGET + i + 1);
            if split_surrogate(units, cut) {
                cut -= 1;
            }
            ranges.push(start..cut);
            start = cut;
        }
        if end > start {
            ranges.push(start..end);
        }
    };
    let (mut start, mut previous, mut last_byte) = (0, 0, 0);
    for byte in PARAGRAPH
        .find_iter(text)
        .map(|m| m.end())
        .chain([text.len()])
    {
        let boundary = previous + text[last_byte..byte].encode_utf16().count();
        if boundary - start > TARGET && previous > start {
            emit(start, previous);
            start = previous;
        }
        if boundary - start >= TARGET || boundary == units.len() {
            emit(start, boundary);
            start = boundary;
        }
        previous = boundary;
        last_byte = byte;
    }
    ranges
}

struct Passage<'a> {
    item: &'a Attachment,
    range: Range<usize>,
    body: String,
    length: usize,
}

struct Posting {
    passage: usize,
    count: usize,
    first_offset: usize,
}

struct Index<'a> {
    passages: Vec<Passage<'a>>,
    postings: HashMap<String, Vec<Posting>>,
    average_length: f64,
}

impl<'a> Index<'a> {
    fn new(snapshot: &'a Snapshot, kinds: &[&str], queries: &[Query]) -> Self {
        let mut postings: HashMap<_, Vec<Posting>> = queries
            .iter()
            .flat_map(|q| &q.terms)
            .map(|t| (t.clone(), vec![]))
            .collect();
        let mut passages = Vec::new();
        let mut total = 0;
        for item in snapshot
            .attachments
            .iter()
            .filter(|item| kinds.contains(&item.kind.as_str()))
        {
            let units: Vec<_> = item.text.encode_utf16().collect();
            for range in passage_ranges(&item.text, &units) {
                let body = String::from_utf16(&units[range.clone()]).unwrap();
                let words = terms(&body);
                let length = words.len();
                if length == 0 {
                    continue;
                }
                total += length;
                let passage = passages.len();
                for (word, offset) in words {
                    if let Some(list) = postings.get_mut(&word) {
                        if let Some(p) = list.last_mut().filter(|p| p.passage == passage) {
                            p.count += 1;
                        } else {
                            list.push(Posting {
                                passage,
                                count: 1,
                                first_offset: offset,
                            });
                        }
                    }
                }
                passages.push(Passage {
                    item,
                    range,
                    length,
                    body,
                });
            }
        }
        let average_length = total as f64 / passages.len().max(1) as f64;
        Self {
            passages,
            postings,
            average_length,
        }
    }

    fn hits(&self, query: &Query, limit: usize) -> Vec<Value> {
        let mut scores = HashMap::new();
        for term in &query.terms {
            let list = &self.postings[term];
            let idf = (1.0
                + (self.passages.len() as f64 - list.len() as f64 + 0.5)
                    / (list.len() as f64 + 0.5))
                .ln();
            for p in list {
                let frequency = p.count as f64;
                let norm =
                    0.25 + (0.75 * self.passages[p.passage].length as f64) / self.average_length;
                let (score, names, first_offset) =
                    scores
                        .entry(p.passage)
                        .or_insert((0.0, Vec::new(), usize::MAX));
                *score += (idf * frequency * 2.2) / (frequency + 1.2 * norm);
                names.push(term);
                *first_offset = (*first_offset).min(p.first_offset);
            }
        }
        let mut ranked: Vec<_> = scores.into_iter().collect();
        ranked.sort_unstable_by(|(left, (a, ..)), (right, (b, ..))| {
            b.total_cmp(a).then(left.cmp(right))
        });
        ranked.into_iter().take(limit).map(|(id, (score, names, first))| {
            let passage = &self.passages[id];
            let units: Vec<_> = passage.body.encode_utf16().collect();
            let mut start = first.saturating_sub(120).min(units.len().saturating_sub(400));
            let mut end = (start + 400).min(units.len());
            if split_surrogate(&units, start) { start += 1; }
            if split_surrogate(&units, end) { end -= 1; }
            json!({
                "id": passage.item.id, "kind": passage.item.kind, "evidence": passage.item.evidence,
                "startOffset": passage.range.start, "endOffset": passage.range.end,
                "score": (score * 1e6).round() / 1e6, "matchedTerms": names,
                "snippet": {
                    "startOffset": passage.range.start + start, "endOffset": passage.range.start + end,
                    "text": String::from_utf16(&units[start..end]).unwrap()
                }
            })
        }).collect()
    }
}

struct Query {
    terms: Vec<String>,
    truncated: bool,
}

impl Query {
    fn parse(query: &str) -> Self {
        let mut seen = HashSet::new();
        let mut terms: Vec<_> = terms(query)
            .into_iter()
            .map(|(word, _)| word)
            .filter(|word| seen.insert(word.clone()))
            .collect();
        let truncated = terms.len() > MAX_QUERY_TERMS;
        terms.truncate(MAX_QUERY_TERMS);
        Self { terms, truncated }
    }
}

struct JsFormatter;
impl serde_json::ser::Formatter for JsFormatter {
    fn write_f64<W: Write + ?Sized>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(ryu_js::Buffer::new().format_finite(value).as_bytes())
    }
}

fn encode(value: impl Serialize) -> String {
    let mut bytes = Vec::new();
    value
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut bytes,
            JsFormatter,
        ))
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

pub fn search(
    file: &str,
    digest: &str,
    queries: &[String],
    kinds: &[String],
    limit: f64,
    max_bytes: f64,
) -> Result<String, String> {
    let space = |c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace());
    if !(1..=8).contains(&queries.len())
        || !(1.0..=20.0).contains(&limit)
        || limit.fract() != 0.0
        || !(1024.0..=16000.0).contains(&max_bytes)
        || max_bytes.fract() != 0.0
        || queries
            .iter()
            .any(|q| q.trim_matches(space).is_empty() || q.len() > 4000)
        || kinds.iter().any(|k| !KINDS.contains(&k.as_str()))
    {
        return Err(OPTIONS.into());
    }
    let kinds: Vec<_> = KINDS
        .into_iter()
        .filter(|k| kinds.is_empty() || kinds.iter().any(|s| s == k))
        .collect();
    let snapshot = snapshot::load(file, digest)?;
    let parsed: Vec<_> = queries.iter().map(|q| Query::parse(q)).collect();
    let index = Index::new(&snapshot, &kinds, &parsed);
    let batch = queries.len() > 1;
    let mut packets: Vec<_> = parsed.iter().zip(queries).map(|(q, raw)| {
        let mut packet = json!({
            "schema": "theorem-os.continuation-search.v1",
            "authority": "advisory-continuation", "proofAcceptance": "not-assessed",
            "taskDigest": snapshot.task_digest, "problemReceiptDigest": snapshot.problem_receipt_digest, "snapshotDigest": snapshot.digest,
            "ranking": "bm25-lexical", "offsetEncoding": "utf16-code-unit", "endOffsetExclusive": true,
            "kinds": kinds, "passages": index.passages.len(), "queryTerms": q.terms,
        });
        if batch { packet.as_object_mut().unwrap().shift_insert(0, "query".into(), json!(raw)); }
        if q.truncated { packet["queryTruncated"] = json!(true); }
        packet["hits"] = Value::Array(index.hits(q, limit as usize));
        packet
    }).collect();
    loop {
        let output = if batch {
            encode(&packets)
        } else {
            encode(&packets[0])
        };
        if output.len() < max_bytes as usize {
            return Ok(output);
        }
        // max_by_key chooses the last packet on ties, matching the batch contract.
        let packet = packets
            .iter_mut()
            .max_by_key(|p| p["hits"].as_array().unwrap().len())
            .unwrap();
        if packet["hits"].as_array_mut().unwrap().pop().is_none() {
            return Err("math_continuation_search_budget_too_small".into());
        }
        packet["omittedHits"] = json!(packet["omittedHits"].as_u64().unwrap_or(0) + 1);
    }
}
