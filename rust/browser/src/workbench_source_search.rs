use js_sys::{Array, JsString, Object, Reflect, RegExp};
use std::fmt::Write;
use wasm_bindgen::{JsCast, prelude::*};

fn literal_pattern(query: &JsString, case_sensitive: bool) -> Option<RegExp> {
    if !(1..=256).contains(&query.length()) {
        return None;
    }
    // Use the browser's Unicode case folding. Escape the UTF-16 units so even
    // a pasted lone surrogate stays literal and every match has a UTF-16 index.
    let mut escaped = String::with_capacity(query.length() as usize * 6);
    for index in 0..query.length() {
        write!(escaped, "\\u{:04x}", query.char_code_at(index) as u16).unwrap();
    }
    Some(RegExp::new(
        &escaped,
        if case_sensitive { "gu" } else { "giu" },
    ))
}

fn occurrence(value: JsValue) -> Option<(u32, JsString)> {
    let index = Reflect::get(&value, &JsValue::from_str("index"))
        .ok()?
        .as_f64()? as u32;
    let found = value.unchecked_into::<Array<JsString>>().get(0);
    Some((index, found))
}

/// Packed as [truncated, start, end, line, column, ...]. Offsets use UTF-16,
/// while the displayed one-based column counts code points.
#[wasm_bindgen]
pub fn search_workbench_source(
    source: &JsString,
    query: &JsString,
    case_sensitive: bool,
    max_matches: f64,
) -> Vec<u32> {
    let limit = if max_matches.is_finite() {
        max_matches.clamp(1., 1000.) as usize
    } else {
        1000
    };
    let result = find_matches(source, query, case_sensitive, limit);
    let mut packed = Vec::with_capacity(1 + result.ranges.len() * 4);
    packed.push(u32::from(result.truncated));
    for range in result.ranges {
        packed.extend([range.start, range.end, range.line, range.column]);
    }
    packed
}

#[derive(Clone, Copy)]
pub(crate) struct SourceMatch {
    pub start: u32,
    pub end: u32,
    line: u32,
    column: u32,
}

#[derive(Default)]
pub(crate) struct Matches {
    pub ranges: Vec<SourceMatch>,
    pub truncated: bool,
}

pub(crate) fn find_matches(
    source: &JsString,
    query: &JsString,
    case_sensitive: bool,
    limit: usize,
) -> Matches {
    let mut result = Matches::default();
    let Some(pattern) = literal_pattern(query, case_sensitive) else {
        return result;
    };
    // The lossy UTF-8 conversion maps a lone surrogate to one BMP replacement
    // character, which has the same width for both columns and UTF-16 offsets.
    let positions = String::from(source);
    let mut characters = positions.chars();
    let (mut scanned, mut line, mut column) = (0, 1, 1);
    for found in source.match_all(&pattern).into_iter() {
        let Some((start, matched)) = found.ok().and_then(occurrence) else {
            break;
        };
        if result.ranges.len() == limit {
            result.truncated = true;
            break;
        }
        while scanned < start {
            let Some(character) = characters.next() else {
                break;
            };
            if character == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
            scanned += character.len_utf16() as u32;
        }
        result.ranges.push(SourceMatch {
            start,
            end: start + matched.length(),
            line,
            column,
        });
    }
    result
}

/// Plan a single edit against the original snapshot. The textarea can then
/// apply it as one undoable transaction even when many ranges change.
#[wasm_bindgen]
pub fn plan_workbench_source_replace(
    source: &JsString,
    query: &JsString,
    replacement: &JsString,
    case_sensitive: bool,
    start: Option<f64>,
    end: Option<f64>,
    max_bytes: f64,
) -> Result<JsValue, JsValue> {
    let selection = match (start, end) {
        (None, None) => None,
        (Some(start), Some(end))
            if start >= 0.
                && end > start
                && end <= f64::from(source.length())
                && start.fract() == 0.
                && end.fract() == 0. =>
        {
            Some((start as u32, end as u32))
        }
        _ => return Ok(JsValue::UNDEFINED),
    };
    let edit = match replace_edit(
        source,
        query,
        replacement,
        case_sensitive,
        selection,
        max_bytes,
    ) {
        Ok(Some(edit)) => edit,
        Ok(None) => return Ok(JsValue::UNDEFINED),
        Err(TooLarge) => return Ok(JsValue::from_str("too-large")),
    };
    let result = Object::new();
    for (key, value) in [
        ("from", edit.from.into()),
        ("to", edit.to.into()),
        ("text", edit.text.into()),
        ("count", edit.count.into()),
    ] {
        Reflect::set(&result, &key.into(), &value)?;
    }
    Ok(result.into())
}

pub(crate) struct Replacement {
    pub from: u32,
    pub to: u32,
    pub text: JsString,
    pub count: u32,
}

pub(crate) struct TooLarge;

pub(crate) fn replace_edit(
    source: &JsString,
    query: &JsString,
    replacement: &JsString,
    case_sensitive: bool,
    selection: Option<(u32, u32)>,
    max_bytes: f64,
) -> Result<Option<Replacement>, TooLarge> {
    let Some(pattern) = literal_pattern(query, case_sensitive) else {
        return Ok(None);
    };
    let mut changes = Vec::new();
    let replacement_bytes = String::from(replacement).len() as i64;
    let mut delta = 0;
    for found in source.match_all(&pattern).into_iter() {
        let Some((start, matched)) = found.ok().and_then(occurrence) else {
            break;
        };
        let end = start + matched.length();
        if let Some(selection) = selection {
            if start > selection.0 {
                break;
            }
            if (start, end) != selection {
                continue;
            }
        }
        if matched == *replacement {
            continue;
        }
        changes.push((start, end));
        delta += replacement_bytes - String::from(&matched).len() as i64;
    }
    let (Some(&(from, _)), Some(&(_, to))) = (changes.first(), changes.last()) else {
        return Ok(None);
    };
    let source_bytes = String::from(source).len() as i64;
    // Let an oversized draft shrink without letting replacement grow it.
    if !max_bytes.is_nan() && (source_bytes + delta) as f64 > (source_bytes as f64).max(max_bytes) {
        return Err(TooLarge);
    }
    let parts = Array::<JsString>::new_typed();
    let mut cursor = from;
    for &(start, end) in &changes {
        parts.push(&source.slice(cursor, start));
        parts.push(replacement);
        cursor = end;
    }
    Ok(Some(Replacement {
        from,
        to,
        text: parts.join(""),
        count: changes.len() as u32,
    }))
}
