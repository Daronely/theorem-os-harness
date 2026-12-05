use crate::{
    browser::{Listener, translated},
    source_diff::{self, Comparison, LineKind, Location, Row, Status},
    workbench_editor_navigation::{EditorPosition, control, focus, value},
};
use js_sys::{Function, JsString, Number};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, Event, HtmlButtonElement, HtmlDialogElement, HtmlElement, HtmlInputElement,
    HtmlTextAreaElement, KeyboardEvent,
};

struct Review {
    dialog: HtmlDialogElement,
    document: Document,
    editor: RefCell<HtmlTextAreaElement>,
    view: HtmlElement,
    scroll: HtmlElement,
    toggle: HtmlButtonElement,
    fold: HtmlInputElement,
    translate: Function,
    locale: String,
    close_tools: Box<dyn Fn()>,
    on_position: Box<dyn Fn()>,
    on_locate: Box<dyn Fn(u32)>,
    baseline: RefCell<JsString>,
    source: RefCell<JsString>,
    active: Cell<bool>,
    change: Cell<usize>,
    position: RefCell<Option<EditorPosition>>,
    reading: Cell<(i32, i32)>,
    comparisons: RefCell<[Option<Comparison>; 2]>,
    displayed: Cell<Option<bool>>,
    locations: RefCell<Vec<(usize, Location)>>,
}

pub(crate) struct EditorReview {
    review: Rc<Review>,
    _listeners: Vec<Listener>,
}

impl EditorReview {
    pub fn new(
        dialog: HtmlDialogElement,
        translate: Function,
        locale: String,
        close_tools: Box<dyn Fn()>,
        on_position: Box<dyn Fn()>,
        on_locate: Box<dyn Fn(u32)>,
    ) -> Result<EditorReview, JsValue> {
        let review = Rc::new(Review {
            document: dialog
                .owner_document()
                .ok_or_else(|| JsValue::from_str("Missing editor document"))?,
            editor: RefCell::new(control(&dialog, "expanded-source")?.unchecked_into()),
            view: control(&dialog, "editor-review")?,
            scroll: control(&dialog, "editor-review-scroll")?,
            toggle: control(&dialog, "editor-review-toggle")?.unchecked_into(),
            fold: control(&dialog, "editor-review-fold")?.unchecked_into(),
            dialog: dialog.clone(),
            translate,
            locale,
            close_tools,
            on_position,
            on_locate,
            baseline: RefCell::new("".into()),
            source: RefCell::new("".into()),
            active: Cell::new(false),
            change: Cell::new(0),
            position: RefCell::new(None),
            reading: Cell::new((0, 0)),
            comparisons: RefCell::new([None, None]),
            displayed: Cell::new(None),
            locations: RefCell::new(Vec::new()),
        });
        let mut listeners = Vec::new();
        for (event, capture, handle) in [
            ("click", false, Review::click as fn(&Review, Event)),
            ("keydown", true, Review::keydown),
        ] {
            let weak = Rc::downgrade(&review);
            listeners.push(Listener::with_capture(
                dialog.clone().into(),
                event,
                capture,
                move |event| {
                    if let Some(review) = weak.upgrade() {
                        handle(&review, event);
                    }
                },
            )?);
        }
        let weak = Rc::downgrade(&review);
        listeners.push(Listener::new(
            review.fold.clone().into(),
            "change",
            move |_| {
                if let Some(review) = weak.upgrade() {
                    review.change_fold();
                }
            },
        )?);
        Ok(Self {
            review,
            _listeners: listeners,
        })
    }

    pub fn reset(&self, editor: HtmlTextAreaElement, baseline: JsString) {
        let review = &*self.review;
        review.active.set(false);
        review.baseline.replace(baseline);
        review.source.replace(value(editor.as_ref()));
        review.editor.replace(editor);
        review.position.replace(None);
        review.clear_comparisons();
        review.node("editor-review-target").set_hidden(true);
        review.button("editor-review-edit").set_disabled(true);
        review.node("editor-review-body").set_text_content(None);
        review.fold.set_checked(true);
        review.show_view();
    }

    pub fn update_source(&self) {
        self.review.update_source();
    }

    pub fn close(&self) -> bool {
        self.review.close()
    }
}

impl Review {
    fn node(&self, id: &str) -> HtmlElement {
        control(&self.dialog, id).unwrap_throw()
    }

    fn button(&self, id: &str) -> HtmlButtonElement {
        self.node(id).unchecked_into()
    }

    fn editor(&self) -> HtmlTextAreaElement {
        self.editor.borrow().clone()
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translated(&self.translate, key, args)
    }

    fn click(&self, event: Event) {
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|element| element.closest("button[id]").ok().flatten())
        else {
            return;
        };
        match button.id().as_str() {
            "editor-review-toggle" => {
                if !self.close() {
                    self.open();
                }
            }
            "editor-review-prev" => self.navigate(-1, true),
            "editor-review-next" => self.navigate(1, true),
            "editor-review-edit" => self.edit_change(),
            _ => {}
        }
    }

    fn keydown(&self, event: Event) {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        if !self.active.get() || event.is_composing() {
            return;
        }
        let key = event.key();
        if key == "Escape" {
            event.prevent_default();
            event.stop_propagation();
            self.close();
        } else if (event.ctrl_key() || event.meta_key())
            && !event.alt_key()
            && matches!(
                key.to_ascii_lowercase().as_str(),
                "f" | "g" | "h" | "z" | "y"
            )
        {
            // Restore the visible buffer before its normal navigation or undo shortcut.
            self.close();
        }
    }

    fn change_fold(&self) {
        let id = self
            .scroll
            .query_selector(".diff-change-current")
            .ok()
            .flatten()
            .and_then(|row| row.get_attribute("data-change-start"));
        self.render();
        if let Some(id) = id
            && let Some(index) = self.changes().iter().position(|row| {
                row.get_attribute("data-change-start").as_deref() == Some(id.as_str())
            })
        {
            self.change.set(index);
        }
        self.navigate(0, true);
    }

    fn clear_comparisons(&self) {
        self.comparisons.replace([None, None]);
        self.displayed.set(None);
        self.locations.borrow_mut().clear();
        self.change.set(0);
        self.reading.set((0, 0));
    }

    fn update_source(&self) {
        let source = value(self.editor().as_ref());
        if *self.source.borrow() != source {
            self.source.replace(source);
            self.clear_comparisons();
            if self.active.get() {
                self.render();
                self.scroll.scroll_to_with_x_and_y(0., 0.);
            }
        }
        self.toggle
            .set_hidden(!self.active.get() && *self.source.borrow() == *self.baseline.borrow());
    }

    fn show_view(&self) {
        let active = self.active.get();
        self.view.set_hidden(!active);
        self.node("editor-toolbar").set_hidden(active);
        self.node("editor-source-surface").set_hidden(active);
        self.toggle
            .set_hidden(!active && value(self.editor().as_ref()) == *self.baseline.borrow());
        let _ = self
            .toggle
            .set_attribute("aria-expanded", if active { "true" } else { "false" });
        let label = if active {
            "返回编辑"
        } else {
            "查看改动"
        };
        self.toggle.set_text_content(Some(&self.t(label, &[])));
    }

    fn open(&self) {
        if !self.dialog.open() {
            return;
        }
        self.update_source();
        if *self.source.borrow() == *self.baseline.borrow() {
            return;
        }
        (self.close_tools)();
        let editor = self.editor();
        self.position
            .replace(Some(EditorPosition::capture(&editor)));
        self.active.set(true);
        self.show_view();
        self.render();
        let (top, left) = self.reading.get();
        self.scroll.set_scroll_top(top);
        self.scroll.set_scroll_left(left);
        if self.scroll.hidden() {
            focus(&self.node("editor-review-empty"));
        } else {
            focus(&self.scroll);
        }
    }

    fn close(&self) -> bool {
        if !self.active.replace(false) {
            return false;
        }
        self.reading
            .set((self.scroll.scroll_top(), self.scroll.scroll_left()));
        self.show_view();
        let editor = self.editor();
        focus(&editor);
        if let Some(position) = self.position.borrow().as_ref() {
            position.restore(&editor);
        }
        (self.on_position)();
        true
    }

    fn render(&self) {
        let folded = self.fold.checked();
        if self.displayed.get() == Some(folded) {
            return;
        }
        let source = String::from(&*self.source.borrow());
        let mut comparisons = self.comparisons.borrow_mut();
        let comparison = comparisons[usize::from(folded)].get_or_insert_with(|| {
            source_diff::compare(
                &String::from(&*self.baseline.borrow()),
                &source,
                folded,
                true,
            )
        });
        let ready = comparison.status == Status::Ready;
        let empty = self.node("editor-review-empty");
        for id in [
            "editor-review-summary",
            "editor-review-fold-label",
            "editor-review-navigation",
        ] {
            self.node(id).set_hidden(!ready);
        }
        self.scroll.set_hidden(!ready);
        empty.set_hidden(ready);
        for (id, sign, count, label) in [
            ("editor-review-added", '+', comparison.added, "新增 {0} 行"),
            (
                "editor-review-removed",
                '-',
                comparison.removed,
                "删除 {0} 行",
            ),
        ] {
            let node = self.node(id);
            node.set_text_content(Some(&format!("{sign}{count}")));
            let _ = node.set_attribute("aria-label", &self.t(label, &[&count.to_string()]));
        }
        let message = if comparison.status == Status::Unavailable {
            "源码较大或差异过多，无法生成对比。返回编辑可查看完整源码。"
        } else if comparison.line_endings_changed {
            "仅换行格式不同。"
        } else {
            "源码内容相同。"
        };
        empty.set_text_content(Some(&self.t(message, &[])));
        let notice = self.node("editor-review-notice");
        notice.set_hidden(comparison.omitted_lines == 0);
        let omitted = if comparison.omitted_lines > 0 {
            let count = String::from(
                Number::from(comparison.omitted_lines as u32).to_locale_string(&self.locale),
            );
            self.t(
                "另有 {0} 行未展示；导航仅覆盖已展示的更改。返回编辑可查看完整源码。",
                &[&count],
            )
        } else {
            String::new()
        };
        notice.set_text_content(Some(&omitted));
        let rows = if ready { &comparison.rows[..] } else { &[] };
        if self.render_rows(rows).is_ok() {
            self.displayed.set(Some(folded));
            self.locations
                .replace(source_diff::change_locations(&source, rows));
        }
        drop(comparisons);
        self.navigate(0, false);
    }

    fn render_rows(&self, rows: &[Row]) -> Result<(), JsValue> {
        let fragment = self.document.create_document_fragment();
        let mut seen = BTreeSet::new();
        for row in rows {
            let tr = self.document.create_element("tr")?;
            match row {
                Row::Gap { count, .. } => {
                    tr.set_class_name("diff-gap");
                    let cell = self.document.create_element("td")?;
                    cell.set_attribute("colspan", "3")?;
                    cell.set_text_content(Some(&self.t("{0} 行未改动", &[&count.to_string()])));
                    tr.append_child(&cell)?;
                }
                Row::Line {
                    kind,
                    text,
                    old_line,
                    new_line,
                    no_newline,
                    change_id,
                } => {
                    let (class, marker, eof) = match kind {
                        LineKind::Context => ("diff-context", " ", "both"),
                        LineKind::Added => ("diff-added", "+", "new"),
                        LineKind::Removed => ("diff-removed", "-", "old"),
                    };
                    tr.set_class_name(class);
                    if let Some(id) = change_id
                        && seen.insert(*id)
                    {
                        tr.set_attribute("data-change-start", &id.to_string())?;
                    }
                    for (attribute, line) in
                        [("data-old-line", old_line), ("data-new-line", new_line)]
                    {
                        let cell = self.document.create_element("td")?;
                        cell.set_class_name("diff-line-no");
                        if let Some(line) = line {
                            let line = line.to_string();
                            tr.set_attribute(attribute, &line)?;
                            cell.set_text_content(Some(&line));
                        }
                        tr.append_child(&cell)?;
                    }
                    let cell = self.document.create_element("td")?;
                    cell.set_class_name("diff-code");
                    let sign = self.document.create_element("span")?;
                    sign.set_class_name("diff-marker");
                    sign.set_attribute("aria-hidden", "true")?;
                    sign.set_text_content(Some(marker));
                    cell.append_child(&sign)?;
                    let code = self.document.create_element("code")?;
                    code.set_attribute("data-diff-text", "")?;
                    code.set_text_content(Some(text));
                    cell.append_child(&code)?;
                    if *no_newline {
                        let label = self.document.create_element("span")?;
                        label.set_class_name("diff-no-newline");
                        label.set_attribute("data-eof-side", eof)?;
                        label.set_text_content(Some(&self.t("文件末尾无换行", &[])));
                        cell.append_child(&label)?;
                    }
                    tr.append_child(&cell)?;
                }
            }
            fragment.append_child(&tr)?;
        }
        self.node("editor-review-body")
            .replace_children_with_node_1(&fragment);
        Ok(())
    }

    fn changes(&self) -> Vec<Element> {
        let Ok(rows) = self.scroll.query_selector_all("[data-change-start]") else {
            return Vec::new();
        };
        (0..rows.length())
            .filter_map(|index| rows.item(index)?.dyn_into().ok())
            .collect()
    }

    fn current_location(&self, row: Option<&Element>) -> Option<(usize, usize)> {
        let id = row?
            .get_attribute("data-change-start")?
            .parse::<usize>()
            .ok()?;
        self.locations
            .borrow()
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, location)| (location.line, location.offset))
    }

    fn edit_change(&self) {
        if !self.active.get() {
            return;
        }
        // A new scratch value invalidates the rendered caret target.
        if value(self.editor().as_ref()) != *self.source.borrow() {
            self.update_source();
            return;
        }
        if let Some((_, offset)) = self.current_location(self.changes().get(self.change.get())) {
            self.close();
            (self.on_locate)(offset as u32);
        }
    }

    fn navigate(&self, movement: isize, align: bool) {
        let changes = self.changes();
        let index = self
            .change
            .get()
            .saturating_add_signed(movement)
            .min(changes.len().saturating_sub(1));
        self.change.set(index);
        self.button("editor-review-prev").set_disabled(index == 0);
        self.button("editor-review-next")
            .set_disabled(index + 1 >= changes.len());
        let current = usize::from(!changes.is_empty()) + index;
        self.node("editor-review-position")
            .set_text_content(Some(&format!("{current}/{}", changes.len())));
        let selected = changes.get(index);
        let location = self.current_location(selected);
        self.node("editor-review-target")
            .set_hidden(location.is_none());
        self.button("editor-review-edit")
            .set_disabled(location.is_none());
        let label = location.map(|(line, _)| self.t("当前源码 · 第 {0} 行", &[&line.to_string()]));
        self.node("editor-review-location")
            .set_text_content(label.as_deref());
        for (index_of_row, row) in changes.iter().enumerate() {
            let _ = row
                .class_list()
                .toggle_with_force("diff-change-current", index_of_row == index);
        }
        if align && let Some(row) = selected {
            let header_height = self
                .scroll
                .query_selector("thead")
                .ok()
                .flatten()
                .map_or(0., |header| header.get_bounding_client_rect().height());
            let top = self.scroll.get_bounding_client_rect().top();
            let delta = row.get_bounding_client_rect().top() - top - header_height;
            self.scroll
                .set_scroll_top((f64::from(self.scroll.scroll_top()) + delta) as i32);
        }
    }
}
