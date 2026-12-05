use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

const MAX_BYTES: usize = 256 * 1024;
const MAX_EDITS: usize = 2000;
const MAX_ROWS: usize = 2000;
const CONTEXT: usize = 3;

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum Row {
    Line {
        kind: LineKind,
        text: String,
        #[serde(rename = "oldLine", skip_serializing_if = "Option::is_none")]
        old_line: Option<usize>,
        #[serde(rename = "newLine", skip_serializing_if = "Option::is_none")]
        new_line: Option<usize>,
        #[serde(rename = "noNewline")]
        no_newline: bool,
        #[serde(rename = "changeId", skip_serializing_if = "Option::is_none")]
        change_id: Option<usize>,
    },
    Gap {
        kind: GapKind,
        count: usize,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum GapKind {
    Gap,
}

#[derive(Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Status {
    Ready,
    Identical,
    #[default]
    Unavailable,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Comparison {
    pub(crate) status: Status,
    pub(crate) added: usize,
    pub(crate) removed: usize,
    pub(crate) rows: Vec<Row>,
    pub(crate) omitted_lines: usize,
    change_count: usize,
    pub(crate) line_endings_changed: bool,
}

#[derive(Clone, Copy)]
struct Path {
    old: usize,
    last: Option<usize>,
}

struct Edit {
    previous: Option<usize>,
    kind: LineKind,
    common: usize,
}

fn matching(old: &[&str], new: &[&str]) -> usize {
    old.iter()
        .zip(new)
        .take_while(|(left, right)| left == right)
        .count()
}

fn push_segment(parts: &mut Vec<(LineKind, usize)>, kind: LineKind, count: usize) {
    if count > 0 {
        if let Some((previous, length)) = parts.last_mut()
            && *previous == kind
        {
            *length += count;
        } else {
            parts.push((kind, count));
        }
    }
}

// Search the edit graph in ascending edit distance. Store one predecessor and its
// span of equal lines per surviving diagonal so repeated lines align consistently.
fn edit_segments(old: &[&str], new: &[&str]) -> Option<Vec<(LineKind, usize)>> {
    let prefix = matching(old, new);
    if prefix == old.len() && prefix == new.len() {
        return Some(vec![(LineKind::Context, prefix)]);
    }
    let max_edits = MAX_EDITS.min(old.len() + new.len());
    if old.len().abs_diff(new.len()) > max_edits {
        return None;
    }
    let max = max_edits as isize;
    let slot = |diagonal: isize| (diagonal + max + 1) as usize;
    let mut frontier = vec![None; max_edits * 2 + 3];
    frontier[slot(0)] = Some(Path {
        old: prefix,
        last: None,
    });
    let mut edits: Vec<Edit> = Vec::new();
    let mut low = -max;
    let mut high = max;
    let deadline = js_sys::Date::now() + 80.0;
    for depth in 1..=max {
        if js_sys::Date::now() > deadline {
            return None;
        }
        for diagonal in (low.max(-depth)..=high.min(depth)).step_by(2) {
            if diagonal > high {
                break;
            }
            let remove = frontier[slot(diagonal - 1)]
                .take()
                .filter(|path| path.old < old.len());
            let add = frontier[slot(diagonal + 1)].filter(|path| {
                let next_new = path.old as isize - diagonal;
                next_new > 0 && next_new <= new.len() as isize
            });
            let (path, kind, next_old) = match (remove, add) {
                (Some(remove), Some(add)) if remove.old < add.old => {
                    (add, LineKind::Added, add.old)
                }
                (Some(remove), _) => (remove, LineKind::Removed, remove.old + 1),
                (None, Some(add)) => (add, LineKind::Added, add.old),
                (None, None) => {
                    frontier[slot(diagonal)] = None;
                    continue;
                }
            };
            let next_new = (next_old as isize - diagonal) as usize;
            let common = matching(&old[next_old..], &new[next_new..]);
            edits.push(Edit {
                previous: path.last,
                kind,
                common,
            });
            let current = edits.len() - 1;
            let end_old = next_old + common;
            let end_new = next_new + common;
            if end_old == old.len() && end_new == new.len() {
                let mut parts = Vec::new();
                let mut path = Some(current);
                while let Some(index) = path {
                    let edit = &edits[index];
                    push_segment(&mut parts, LineKind::Context, edit.common);
                    push_segment(&mut parts, edit.kind, 1);
                    path = edit.previous;
                }
                push_segment(&mut parts, LineKind::Context, prefix);
                parts.reverse();
                return Some(parts);
            }
            frontier[slot(diagonal)] = Some(Path {
                old: end_old,
                last: Some(current),
            });
            if end_old == old.len() {
                high = high.min(diagonal - 1);
            }
            if end_new == new.len() {
                low = low.max(diagonal + 1);
            }
        }
    }
    None
}

fn normalize(source: &str, final_newline: bool) -> String {
    let mut text = source.replace("\r\n", "\n").replace('\r', "\n");
    if !final_newline && !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

impl Comparison {
    fn emit(
        &mut self,
        kind: LineKind,
        lines: &[&str],
        old: usize,
        new: usize,
        change_id: Option<usize>,
    ) {
        let count = lines.len().min(MAX_ROWS - self.rows.len());
        for (index, line) in lines[..count].iter().enumerate() {
            let text = line.strip_suffix('\n');
            self.rows.push(Row::Line {
                kind,
                text: text.unwrap_or(line).to_owned(),
                old_line: (kind != LineKind::Added).then_some(old + index + 1),
                new_line: (kind != LineKind::Removed).then_some(new + index + 1),
                no_newline: text.is_none(),
                change_id,
            });
        }
        self.omitted_lines += lines.len() - count;
    }
}

pub(crate) fn compare(
    before: &str,
    after: &str,
    changes_only: bool,
    final_newline: bool,
) -> Comparison {
    if before.len() + after.len() > MAX_BYTES {
        return Comparison::default();
    }
    let old_text = normalize(before, final_newline);
    let new_text = normalize(after, final_newline);
    let old: Vec<_> = old_text.split_inclusive('\n').collect();
    let new: Vec<_> = new_text.split_inclusive('\n').collect();
    let Some(parts) = edit_segments(&old, &new) else {
        return Comparison::default();
    };
    let identical = old_text == new_text;
    let mut comparison = Comparison {
        status: if identical {
            Status::Identical
        } else {
            Status::Ready
        },
        line_endings_changed: identical && before != after,
        ..Comparison::default()
    };
    let mut old_pos = 0;
    let mut new_pos = 0;
    let mut previous_changed = false;
    for (index, &(kind, count)) in parts.iter().enumerate() {
        let changed = kind != LineKind::Context;
        let change_id = if changed {
            if !previous_changed {
                comparison.change_count += 1;
            }
            Some(comparison.change_count - 1)
        } else {
            None
        };
        let lines = match kind {
            LineKind::Removed => {
                comparison.removed += count;
                &old[old_pos..old_pos + count]
            }
            LineKind::Added => {
                comparison.added += count;
                &new[new_pos..new_pos + count]
            }
            LineKind::Context => &new[new_pos..new_pos + count],
        };
        if changed || !changes_only {
            comparison.emit(kind, lines, old_pos, new_pos, change_id);
        } else {
            let leading = if previous_changed {
                CONTEXT.min(count)
            } else {
                0
            };
            let trailing = if index + 1 < parts.len() {
                CONTEXT.min(count - leading)
            } else {
                0
            };
            comparison.emit(kind, &lines[..leading], old_pos, new_pos, None);
            let gap = count - leading - trailing;
            if gap > 0 && comparison.rows.len() < MAX_ROWS {
                comparison.rows.push(Row::Gap {
                    kind: GapKind::Gap,
                    count: gap,
                });
            }
            let start = count - trailing;
            comparison.emit(
                kind,
                &lines[start..],
                old_pos + start,
                new_pos + start,
                None,
            );
        }
        if kind != LineKind::Added {
            old_pos += count;
        }
        if kind != LineKind::Removed {
            new_pos += count;
        }
        previous_changed = changed;
    }
    comparison
}

#[wasm_bindgen]
pub fn compare_source_files(
    before: &str,
    after: &str,
    changes_only: bool,
    final_newline: bool,
) -> Result<String, JsValue> {
    serde_json::to_string(&compare(before, after, changes_only, final_newline))
        .map_err(|error| JsValue::from_str(&error.to_string()))
}

#[derive(Serialize)]
pub(crate) struct Location {
    pub(crate) line: usize,
    pub(crate) offset: usize,
}

#[wasm_bindgen]
pub fn source_change_locations(source: &str, rows: &str) -> Result<String, JsValue> {
    let rows: Vec<Row> =
        serde_json::from_str(rows).map_err(|error| JsValue::from_str(&error.to_string()))?;
    serde_json::to_string(&change_locations(source, &rows))
        .map_err(|error| JsValue::from_str(&error.to_string()))
}

pub(crate) fn source_line_starts(source: &str) -> Vec<usize> {
    let mut line_starts = vec![0];
    let mut offset = 0;
    let mut remaining = source.chars().peekable();
    while let Some(character) = remaining.next() {
        offset += character.len_utf16();
        if character == '\r' && remaining.peek() == Some(&'\n') {
            remaining.next();
            offset += 1;
        }
        if matches!(character, '\n' | '\r') {
            line_starts.push(offset);
        }
    }
    line_starts
}

pub(crate) fn change_locations(source: &str, rows: &[Row]) -> Vec<(usize, Location)> {
    let line_starts = source_line_starts(source);
    let mut candidates = Vec::<(usize, usize, bool)>::new();
    let mut next_line = 1usize;
    for row in rows {
        match row {
            Row::Gap { count, .. } => next_line = next_line.saturating_add(*count),
            Row::Line {
                kind,
                new_line,
                change_id,
                ..
            } => {
                if let Some(id) = change_id {
                    let line = new_line.unwrap_or(next_line);
                    let added = *kind == LineKind::Added;
                    if let Some((_, previous, previous_added)) =
                        candidates.iter_mut().find(|entry| entry.0 == *id)
                    {
                        if added && !*previous_added {
                            *previous = line;
                            *previous_added = true;
                        }
                    } else {
                        candidates.push((*id, line, added));
                    }
                }
                if let Some(new_line) = new_line {
                    next_line = new_line.saturating_add(1);
                }
            }
        }
    }
    candidates
        .into_iter()
        .map(|(id, line, _)| {
            let line = line.clamp(1, line_starts.len());
            (
                id,
                Location {
                    line,
                    offset: line_starts[line - 1],
                },
            )
        })
        .collect()
}
