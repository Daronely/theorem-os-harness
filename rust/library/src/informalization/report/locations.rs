//! Convert matched UTF-8 ranges to the UTF-16 columns used by the browser.
use super::super::alignment::{Quoted, Span, count, id, line_start, u};
use super::{Value, arr, json, text};
use theoremos_lean::declarations::whitespace;

pub(super) struct Location<'a> {
    pub source: &'a str,
    pub line: usize,
    pub column: usize,
}
impl Location<'_> {
    fn position(&self, at: usize) -> (usize, usize) {
        let line = count(self.source, at);
        let col = self.source[line_start(self.source, at)..at]
            .encode_utf16()
            .count();
        (
            self.line + line,
            col + if line == 0 { self.column } else { 0 },
        )
    }
    pub fn lines(&self, places: &[Span]) -> Vec<Value> {
        let mut ranges: Vec<_> = places
            .iter()
            .map(|p| {
                (
                    self.line + count(self.source, p.start),
                    self.line + count(self.source, p.end - 1),
                )
            })
            .collect();
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (start, end) in ranges {
            if let Some(last) = merged.last_mut().filter(|last| start <= last.1 + 1) {
                last.1 = end.max(last.1);
            } else {
                merged.push((start, end));
            }
        }
        merged
            .into_iter()
            .map(|(start, end)| json!({"start":start,"end":end}))
            .collect()
    }
    fn spans(&self, span: Span) -> Vec<Value> {
        let mut at = span.start;
        let mut spans = Vec::new();
        while at < span.end {
            let stop = self.source[at..span.end]
                .find('\n')
                .map_or(span.end, |delta| at + delta);
            let raw = &self.source[at..stop];
            let trimmed = raw.trim_matches(whitespace);
            if !trimmed.is_empty() {
                let first = stop - raw.trim_start_matches(whitespace).len();
                let (line, start) = self.position(first);
                spans.push(
                    json!({"line":line,"start":start,"end":start+trimmed.encode_utf16().count()}),
                );
            }
            at = stop + 1;
        }
        spans
    }
    pub fn links(
        &self,
        quote: &Quoted,
        prose: &Value,
        links: &Value,
        regions: &[Span],
    ) -> Vec<Value> {
        arr(links)
            .iter()
            .filter_map(|link| {
                let phrase = text(&link["text"]);
                let prose = text(prose);
                let start = prose[..prose.find(phrase)?].encode_utf16().count();
                let lean = self.spans(quote.within(text(&link["lean"]), regions)?);
                Some(json!({"start":start,"end":start+phrase.encode_utf16().count(),"lean":lean}))
            })
            .collect()
    }
    pub fn used(&self, code: &str, name: &str, places: &[Span]) -> Value {
        let normalized = name.strip_prefix("_root_.").unwrap_or(name);
        let starts = std::iter::once(0).chain(normalized.match_indices('.').map(|(i, _)| i + 1));
        let forms: Vec<_> = starts
            .filter_map(|at| {
                let form = &normalized[at..];
                (at == 0 || form.encode_utf16().count() > 1).then_some(form)
            })
            .collect();
        for kind in ["step", "declaration"] {
            for &form in &forms {
                if form.is_empty() {
                    continue;
                }
                let spans: Vec<_> = occurrences(code, form)
                    .filter(|&at| {
                        kind == "declaration"
                            || places
                                .iter()
                                .any(|s| s.start <= at && at + form.len() <= s.end)
                    })
                    .take(24)
                    .map(|at| {
                        let (line, start) = self.position(at);
                        json!({"line":line,"start":start,"end":start+form.encode_utf16().count()})
                    })
                    .collect();
                if !spans.is_empty() {
                    return json!({"name":name,"place":kind,"spans":spans});
                }
            }
        }
        json!({"name":name,"place":"implicit","spans":[]})
    }
}
fn occurrences<'a>(code: &'a str, form: &'a str) -> impl Iterator<Item = usize> + 'a {
    code.match_indices(form)
        .map(|(i, _)| i)
        .filter(|&at| {
            let prefix = &code[..at];
            if prefix.chars().next_back().is_some_and(id)
                || code[at + form.len()..].chars().next().is_some_and(id)
            {
                return false;
            }
            if let Some(prefix) = prefix.strip_suffix('.') {
                let word = prefix.rsplit(|c| !id(c)).next().unwrap_or("");
                if crate::terms::re!(r"^\p{Lu}\p{L}").is_match(word) {
                    return false;
                }
            }
            true
        })
        .take(64)
}
pub(super) fn line_range(unit: &Value) -> (usize, usize) {
    let range = &unit["range"];
    let first = u(&range["line"]);
    let last = u(&range["endLine"]);
    (
        first,
        last - usize::from(last > first && u(&range["endColumn"]) == 0),
    )
}
