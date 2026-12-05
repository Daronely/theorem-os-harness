use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    HtmlElement, HtmlTextAreaElement, ScrollBehavior, ScrollIntoViewOptions, ScrollLogicalPosition,
    ScrollToOptions,
};

struct Rect {
    top: f64,
    left: f64,
    width: f64,
    height: f64,
}

/// Measure the textarea's wrapping without editing its value or undo stack.
fn measure_range(editor: &HtmlTextAreaElement, start: u32, end: u32) -> Result<Vec<Rect>, JsValue> {
    let Some(document) = editor.owner_document() else {
        return Ok(Vec::new());
    };
    let Some(style) = document
        .default_view()
        .map(|window| window.get_computed_style(editor))
        .transpose()?
        .flatten()
    else {
        return Ok(Vec::new());
    };
    let Some(body) = document.body() else {
        return Ok(Vec::new());
    };
    let mirror = document
        .create_element("div")?
        .unchecked_into::<HtmlElement>();
    let mirror_style = mirror.style();
    for property in [
        "font-family",
        "font-size",
        "font-weight",
        "font-style",
        "font-variant",
        "font-stretch",
        "line-height",
        "letter-spacing",
        "word-spacing",
        "tab-size",
        "text-align",
        "text-indent",
        "text-transform",
        "word-break",
        "direction",
        "padding-top",
        "padding-right",
        "padding-bottom",
        "padding-left",
    ] {
        mirror_style.set_property(property, &style.get_property_value(property)?)?;
    }
    let nowrap = editor.wrap() == "off";
    let width = format!("{}px", editor.client_width());
    for (property, value) in [
        ("position", "fixed"),
        ("top", "0"),
        ("left", "0"),
        ("visibility", "hidden"),
        ("pointer-events", "none"),
        ("box-sizing", "border-box"),
        ("width", &width),
        ("white-space", if nowrap { "pre" } else { "pre-wrap" }),
        (
            "overflow-wrap",
            if nowrap { "normal" } else { "break-word" },
        ),
    ] {
        mirror_style.set_property(property, value)?;
    }
    mirror.set_attribute("aria-hidden", "true")?;
    // A sentinel gives a trailing empty line a measurable caret.
    let text = document.create_text_node(&format!("{}\u{200b}", editor.value()));
    mirror.append_child(&text)?;
    body.append_child(&mirror)?;
    let measured = (|| {
        let range = document.create_range()?;
        range.set_start(&text, start)?;
        range.set_end(&text, end)?;
        let rectangles = || {
            let Some(list) = range.get_client_rects() else {
                return Vec::new();
            };
            (0..list.length())
                .filter_map(|index| list.item(index))
                .filter(|rect| rect.height() != 0.)
                .collect::<Vec<_>>()
        };
        let mut rects = rectangles();
        if rects.is_empty() {
            // Chromium can omit the box for a caret on an interior blank line.
            text.insert_data(start, "\u{200b}")?;
            range.set_start(&text, start)?;
            range.set_end(&text, start + 1)?;
            rects = rectangles();
        }
        let bounds = mirror.get_bounding_client_rect();
        Ok(rects
            .into_iter()
            .map(|rect| Rect {
                top: rect.top() - bounds.top(),
                left: rect.left() - bounds.left(),
                width: rect.width(),
                height: rect.height(),
            })
            .collect())
    })();
    mirror.remove();
    measured
}

pub(crate) fn reveal_workbench_source_offset(
    editor: &HtmlTextAreaElement,
    offset: u32,
) -> Result<(), JsValue> {
    let rects = measure_range(editor, offset, offset)?;
    if let Some(caret) = rects.first() {
        let options = ScrollToOptions::new();
        options
            .set_top(caret.top - ((f64::from(editor.client_height()) - caret.height) / 2.).max(0.));
        options.set_left(if editor.wrap() == "off" {
            caret.left - f64::from(editor.client_width()) / 2.
        } else {
            0.
        });
        options.set_behavior(ScrollBehavior::Instant);
        editor.scroll_to_with_scroll_to_options(&options);
    }
    Ok(())
}

pub(crate) fn paint_workbench_source_match(
    editor: &HtmlTextAreaElement,
    overlay: &HtmlElement,
    start: u32,
    end: u32,
) -> Result<(), JsValue> {
    let Some(document) = overlay.owner_document() else {
        return Ok(());
    };
    let marks = document.create_document_fragment();
    for rect in measure_range(editor, start, end)? {
        let mark = document
            .create_element("span")?
            .unchecked_into::<HtmlElement>();
        mark.set_class_name("editor-match-mark");
        for (key, value) in [
            ("top", rect.top - f64::from(editor.scroll_top())),
            ("left", rect.left - f64::from(editor.scroll_left())),
            ("width", rect.width),
            ("height", rect.height),
        ] {
            mark.style().set_property(key, &format!("{value}px"))?;
        }
        marks.append_child(&mark)?;
    }
    overlay.replace_children_with_node_1(&marks);
    Ok(())
}

/// Lean counts lines from one and columns in code points. Textarea selections count UTF-16 units.
fn source_offset(source: &str, mut line: usize, column: usize) -> u32 {
    if line == 0 {
        return 0;
    }
    let mut offset = 0;
    let mut lines = source.split('\n').peekable();
    while let Some(text) = lines.next() {
        if line == 1 || lines.peek().is_none() {
            offset += text
                .chars()
                .take(column)
                .map(char::len_utf16)
                .sum::<usize>();
            break;
        }
        offset += text.encode_utf16().count() + 1;
        line -= 1;
    }
    offset as u32
}

#[wasm_bindgen]
pub fn select_source_diagnostic(
    editor: &HtmlTextAreaElement,
    line: f64,
    column: f64,
    end_line: Option<f64>,
    end_column: Option<f64>,
) -> Result<(), JsValue> {
    if !editor.matches(":focus")? {
        return Ok(());
    }
    let source = editor.value();
    let start = source_offset(&source, line as usize, column as usize);
    let end = end_line.map_or(start, |line| {
        start.max(source_offset(
            &source,
            line as usize,
            end_column.unwrap_or_default() as usize,
        ))
    });
    editor.set_selection_range(start, end)?;
    reveal_workbench_source_offset(editor, start)?;
    let options = ScrollIntoViewOptions::new();
    options.set_block(ScrollLogicalPosition::Nearest);
    options.set_behavior(ScrollBehavior::Instant);
    editor.scroll_into_view_with_scroll_into_view_options(&options);
    Ok(())
}
