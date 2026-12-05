use crate::source_diff::source_line_starts;
use js_sys::{Array, JsString, Object, Reflect};
use wasm_bindgen::prelude::*;

pub(crate) struct IndentEdit {
    pub from: u32,
    pub to: u32,
    pub text: JsString,
    pub selection: (u32, u32),
}

pub(crate) fn indent_edit(
    source: &JsString,
    (start, end): (u32, u32),
    indent: bool,
) -> Option<IndentEdit> {
    let starts = source_line_starts(&String::from(source));
    let first = starts.partition_point(|offset| *offset <= start as usize) - 1;
    let last = if start == end {
        first
    } else {
        starts.partition_point(|offset| *offset < end as usize) - 1
    };
    let inserted = if indent { "  " } else { "" };
    let mut edits = Vec::new();
    for &from in &starts[first..=last] {
        let from = from as u32;
        let removed = if indent {
            0
        } else {
            match ('\t' as u16, ' ' as u16, source.char_code_at(from) as u16) {
                (tab, _, first) if first == tab => 1,
                (_, space, first) if first == space => {
                    1 + u32::from(source.char_code_at(from + 1) as u16 == space)
                }
                _ => continue,
            }
        };
        edits.push((from, from + removed));
    }
    let from = edits.first()?.0;
    let to = edits.last()?.1;
    let mut cursor = from;
    let parts = Array::<JsString>::new_typed();
    let text = JsString::from(inserted);
    for &(begin, finish) in &edits {
        parts.push(&source.slice(cursor, begin));
        parts.push(&text);
        cursor = finish;
    }
    let map = |position| {
        let mut delta = 0i64;
        for &(begin, finish) in &edits {
            if position < begin {
                break;
            }
            if position <= finish {
                return (i64::from(begin) + delta + inserted.len() as i64) as u32;
            }
            delta += inserted.len() as i64 - i64::from(finish - begin);
        }
        (i64::from(position) + delta) as u32
    };
    Some(IndentEdit {
        from,
        to,
        text: parts.join(""),
        selection: (map(start), map(end)),
    })
}

#[wasm_bindgen]
pub fn plan_workbench_source_indent(
    source: &JsString,
    start: f64,
    end: f64,
    indent: bool,
) -> Result<JsValue, JsValue> {
    if !(start >= 0.
        && end >= start
        && end <= f64::from(source.length())
        && start.fract() == 0.
        && end.fract() == 0.)
    {
        return Ok(JsValue::UNDEFINED);
    }
    let Some(edit) = indent_edit(source, (start as u32, end as u32), indent) else {
        return Ok(JsValue::UNDEFINED);
    };
    let result = Object::new();
    for (key, value) in [
        ("from", edit.from.into()),
        ("to", edit.to.into()),
        ("text", edit.text.into()),
        ("selectionStart", edit.selection.0.into()),
        ("selectionEnd", edit.selection.1.into()),
    ] {
        Reflect::set(&result, &key.into(), &value)?;
    }
    Ok(result.into())
}
