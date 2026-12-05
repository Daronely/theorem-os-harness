use super::Span;
use js_sys::{Array, Function, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlElement, HtmlTemplateElement, Range};

pub(crate) fn build_lean_rows(
    host: &Element,
    source: Option<&str>,
) -> Result<Vec<Element>, JsValue> {
    let Some(source) = source else {
        host.replace_children_with_node_0();
        return Ok(Vec::new());
    };
    let document = host.owner_document().ok_or("Missing source document")?;
    let fragment = document.create_document_fragment();
    let source = source.replace("\r\n", "\n");
    let mut rows = Vec::new();
    for (index, line) in theoremos_lean_source::lines(&source).enumerate() {
        let number = (index + 1).to_string();
        // Match the offline template's emulation of JavaScript trimStart().
        let indent = line
            .raw
            .chars()
            .take_while(|&c| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
            .take(8)
            .count();
        let row = document.create_element("div")?;
        row.set_class_name("lean-row");
        row.set_attribute("data-line", &number)?;
        row.unchecked_ref::<HtmlElement>()
            .style()
            .set_property("--indent", &indent.to_string())?;
        let line_number = document.create_element("span")?;
        line_number.set_class_name("lean-line-number");
        line_number.set_attribute("aria-hidden", "true")?;
        line_number.set_text_content(Some(&number));
        row.append_child(&line_number)?;
        let gutter = document.create_element("span")?;
        gutter.set_class_name("lean-mark");
        gutter.set_attribute("aria-hidden", "true")?;
        row.append_child(&gutter)?;
        let text = document.create_element("span")?;
        text.set_class_name("lean-text");
        for segment in line.segments {
            if let Some(kind) = segment.kind {
                let token = document.create_element("span")?;
                token.set_class_name(&format!("lean-tok-{}", kind.label()));
                token.set_text_content(Some(segment.text));
                text.append_child(&token)?;
            } else {
                text.append_child(&document.create_text_node(segment.text))?;
            }
        }
        row.append_child(&text)?;
        fragment.append_child(&row)?;
        rows.push(row);
    }
    host.replace_children_with_node_1(&fragment);
    Ok(rows)
}

pub(crate) fn report_lean_rows(host: &Element, source: &str) -> Result<Vec<Element>, JsValue> {
    let document = host.owner_document().ok_or("Missing source document")?;
    if let Some(template) = document.query_selector("template#report-lean-rows")? {
        let template: HtmlTemplateElement = template.dyn_into()?;
        host.replace_children_with_node_1(&template.content().clone_node_with_deep(true)?);
        let children = host.children();
        return Ok((0..children.length())
            .filter_map(|index| children.item(index))
            .collect());
    }
    build_lean_rows(host, Some(source))
}

pub(crate) fn span_range(rows: &[Element], line: usize, start: u32, end: u32) -> Option<Range> {
    let row = rows.get(line.checked_sub(1)?)?;
    let text = row.children().item(2)?;
    let document = row.owner_document()?;
    let walker = document
        .create_tree_walker_with_what_to_show(&text, 4)
        .ok()?;
    let range = document.create_range().ok()?;
    let mut offset = 0;
    let mut started = false;
    while let Some(node) = walker.next_node().ok()? {
        let length = node.node_value()?.encode_utf16().count() as u32;
        let next = offset + length;
        if !started && start < next {
            range.set_start(&node, start.checked_sub(offset)?).ok()?;
            started = true;
        }
        if started && end <= next {
            range.set_end(&node, end.checked_sub(offset)?).ok()?;
            return Some(range);
        }
        offset = next;
    }
    None
}

pub(crate) fn highlight_ranges(
    name: &str,
    ranges: impl Iterator<Item = Range>,
) -> Result<(), JsValue> {
    let global = js_sys::global();
    let Some(constructor) = property(&global, "Highlight")?.dyn_into::<Function>().ok() else {
        return Ok(());
    };
    let css = property(&global, "CSS")?;
    if css.is_undefined() {
        return Ok(());
    }
    let registry = property(&css, "highlights")?;
    if !registry.is_object() {
        return Ok(());
    }
    let ranges: Array = ranges.collect();
    let name = JsValue::from_str(name);
    if ranges.length() == 0 {
        let delete: Function = property(&registry, "delete")?.dyn_into()?;
        delete.call1(&registry, &name)?;
    } else {
        let highlight = Reflect::construct(&constructor, &ranges)?;
        let set: Function = property(&registry, "set")?.dyn_into()?;
        set.call2(&registry, &name, &highlight)?;
    }
    Ok(())
}

fn property(object: &JsValue, name: &str) -> Result<JsValue, JsValue> {
    Reflect::get(object, &JsValue::from_str(name))
}

pub(super) fn highlight_spans(name: &str, rows: &[Element], spans: &[Span]) -> Result<(), JsValue> {
    highlight_ranges(
        name,
        spans
            .iter()
            .filter_map(|span| span_range(rows, span.line, span.start as u32, span.end as u32)),
    )
}

pub(crate) fn span_scroll_left(
    scroll: &Element,
    rows: &[Element],
    line: usize,
    start: u32,
    end: u32,
) -> f64 {
    let Some((range, gutter)) =
        span_range(rows, line, start, end).zip(rows.first().and_then(|row| row.children().item(1)))
    else {
        return 0.0;
    };
    let text = range.get_bounding_client_rect();
    let pane = scroll.get_bounding_client_rect();
    let room = 16.0;
    let left = gutter.get_bounding_client_rect().right() + room;
    let right = pane.left() + f64::from(scroll.client_width()) - room;
    let position = f64::from(scroll.scroll_left());
    if text.left() >= left && text.right() <= right {
        return position;
    }
    let target = if text.left() < left || text.width() > right - left {
        left
    } else {
        right - text.width()
    };
    (position + text.left() - target).max(0.0)
}
