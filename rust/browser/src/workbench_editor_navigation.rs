use crate::{
    browser::{Listener, translated},
    workbench_diagnostic_location::{paint_workbench_source_match, reveal_workbench_source_offset},
    workbench_source_indent::indent_edit,
    workbench_source_search::{Matches, Replacement, find_matches, replace_edit},
};
use js_sys::{Function, JsString, Number, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, Event, FocusOptions, HtmlButtonElement, HtmlDialogElement, HtmlElement,
    HtmlInputElement, HtmlTextAreaElement, InputEvent, KeyboardEvent, ResizeObserver, Window,
};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(extends = Document)]
    type EditingDocument;

    #[wasm_bindgen(method, catch, js_name = execCommand)]
    fn exec_command(
        this: &EditingDocument,
        command: &str,
        show_ui: bool,
        value: &JsString,
    ) -> Result<bool, JsValue>;
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Find,
    Line,
}

struct Navigation {
    window: Window,
    document: Document,
    dialog: HtmlDialogElement,
    editor: RefCell<HtmlTextAreaElement>,
    query: HtmlInputElement,
    line: HtmlInputElement,
    replacement: HtmlInputElement,
    translate: Function,
    locale: String,
    on_position: Box<dyn Fn()>,
    on_edit: Box<dyn Fn()>,
    source_limit: Box<dyn Fn() -> f64>,
    source: RefCell<JsString>,
    line_starts: RefCell<Vec<u32>>,
    matches: RefCell<Matches>,
    mode: Cell<Option<Mode>>,
    case_sensitive: Cell<bool>,
    replacing: Cell<bool>,
    composing: Cell<bool>,
    line_error: RefCell<String>,
    replace_message: RefCell<String>,
    replace_error: Cell<bool>,
    paint_pending: Cell<bool>,
}

pub(crate) struct EditorNavigation {
    navigation: Rc<Navigation>,
    resize: ResizeObserver,
    _observe: Closure<dyn FnMut()>,
    _listeners: Vec<Listener>,
}

impl EditorNavigation {
    pub fn new(
        dialog: HtmlDialogElement,
        translate: Function,
        locale: String,
        on_position: Box<dyn Fn()>,
        on_edit: Box<dyn Fn()>,
        source_limit: Box<dyn Fn() -> f64>,
    ) -> Result<EditorNavigation, JsValue> {
        let document = dialog
            .owner_document()
            .ok_or_else(|| JsValue::from_str("Missing editor document"))?;
        let window = document
            .default_view()
            .ok_or_else(|| JsValue::from_str("Missing editor window"))?;
        let editor = control(&dialog, "expanded-source")?.unchecked_into();
        let query = control(&dialog, "editor-find-input")?.unchecked_into();
        let line = control(&dialog, "editor-line-input")?.unchecked_into();
        let replacement = control(&dialog, "editor-replace-input")?.unchecked_into();
        let navigation = Rc::new(Navigation {
            window,
            document,
            dialog: dialog.clone(),
            editor: RefCell::new(editor),
            query,
            line,
            replacement,
            translate,
            locale,
            on_position,
            on_edit,
            source_limit,
            source: RefCell::new(JsString::from("")),
            line_starts: RefCell::new(vec![0]),
            matches: RefCell::new(Matches::default()),
            mode: Cell::new(None),
            case_sensitive: Cell::new(false),
            replacing: Cell::new(false),
            composing: Cell::new(false),
            line_error: RefCell::new(String::new()),
            replace_message: RefCell::new(String::new()),
            replace_error: Cell::new(false),
            paint_pending: Cell::new(false),
        });

        let mut listeners = Vec::new();
        for (event, capture, handle) in [
            (
                "click",
                false,
                Navigation::click as fn(&Rc<Navigation>, Event),
            ),
            ("input", false, Navigation::input),
            ("compositionstart", false, Navigation::composition),
            ("compositionend", false, Navigation::composition),
            ("keydown", false, Navigation::keydown),
            ("scroll", true, Navigation::repaint),
            ("focusin", false, Navigation::repaint),
            ("close", false, Navigation::repaint),
        ] {
            let weak = Rc::downgrade(&navigation);
            listeners.push(Listener::with_capture(
                dialog.clone().into(),
                event,
                capture,
                move |event| {
                    if let Some(navigation) = weak.upgrade() {
                        handle(&navigation, event);
                    }
                },
            )?);
        }
        let weak = Rc::downgrade(&navigation);
        let observe = Closure::new(move || {
            if let Some(navigation) = weak.upgrade() {
                navigation.queue_highlight();
            }
        });
        let resize = ResizeObserver::new(observe.as_ref().unchecked_ref())?;
        resize.observe(&navigation.editor());
        Ok(Self {
            navigation,
            resize,
            _observe: observe,
            _listeners: listeners,
        })
    }

    pub fn reset(&self, editor: HtmlTextAreaElement) {
        let page = &self.navigation;
        let previous = page.editor();
        if previous != editor {
            self.resize.unobserve(&previous);
            self.resize.observe(&editor);
            page.editor.replace(editor);
        }
        page.mode.set(None);
        page.query.set_value("");
        page.line.set_value("1");
        page.case_sensitive.set(false);
        page.replacing.set(false);
        page.replacement.set_value("");
        page.replace_message.borrow_mut().clear();
        page.replace_error.set(false);
        page.composing.set(false);
        page.update_source();
    }

    pub fn update_source(&self) {
        self.navigation.update_source();
    }

    pub fn update_selection(&self) {
        if self.navigation.mode.get() == Some(Mode::Find) {
            self.navigation.render();
        }
    }

    pub fn locate(&self, start: f64, end: f64) -> Result<(), JsValue> {
        let editor = self.navigation.editor();
        if start >= 0.
            && end >= start
            && end <= f64::from(value(editor.as_ref()).length())
            && start.fract() == 0.
            && end.fract() == 0.
        {
            self.navigation.select_range(start as u32, end as u32)?;
        }
        Ok(())
    }

    pub fn close(&self) -> bool {
        self.navigation.close()
    }
}

impl Drop for EditorNavigation {
    fn drop(&mut self) {
        self.resize.disconnect();
    }
}

pub(crate) fn control(dialog: &HtmlDialogElement, id: &str) -> Result<HtmlElement, JsValue> {
    dialog
        .query_selector(&format!("#{id}"))?
        .and_then(|element| element.dyn_into().ok())
        .ok_or_else(|| JsValue::from_str(&format!("Missing editor control {id}")))
}

// The browser can store lone UTF-16 surrogates in editable text.
pub(crate) fn value(control: &JsValue) -> JsString {
    Reflect::get(control, &"value".into())
        .unwrap_throw()
        .unchecked_into()
}

pub(crate) fn focus(element: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = element.focus_with_options(&options);
}

pub(crate) fn expect_selection(editor: &HtmlTextAreaElement) -> (u32, u32) {
    (
        editor.selection_start().ok().flatten().unwrap_or_default(),
        editor.selection_end().ok().flatten().unwrap_or_default(),
    )
}

fn target_is(event: &Event, element: &Element) -> bool {
    event.target().is_some_and(|target| {
        AsRef::<JsValue>::as_ref(&target) == AsRef::<JsValue>::as_ref(element)
    })
}

fn set_text(element: &HtmlElement, text: &str) {
    if element.text_content().as_deref() != Some(text) {
        element.set_text_content(Some(text));
    }
}

impl Navigation {
    fn editor(&self) -> HtmlTextAreaElement {
        self.editor.borrow().clone()
    }

    fn node(&self, id: &str) -> HtmlElement {
        control(&self.dialog, id).unwrap_throw()
    }

    fn button(&self, id: &str) -> HtmlButtonElement {
        self.node(id).unchecked_into()
    }

    fn t(&self, key: &str, args: &[&str]) -> String {
        translated(&self.translate, key, args)
    }

    fn click(self: &Rc<Self>, event: Event) {
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|element| element.closest("button[id]").ok().flatten())
        else {
            return;
        };
        match button.id().as_str() {
            "editor-find-toggle" => self.toggle(Mode::Find),
            "editor-line-toggle" => self.toggle(Mode::Line),
            "editor-find-close" | "editor-line-close" => {
                self.close();
            }
            "editor-find-case" => {
                self.replace_message.borrow_mut().clear();
                self.case_sensitive.set(!self.case_sensitive.get());
                self.search();
                self.nearest();
            }
            "editor-find-prev" => self.navigate(false),
            "editor-find-next" => self.navigate(true),
            "editor-line-go" => self.jump(),
            "editor-replace-toggle" => {
                if self.replacing.replace(false) {
                    self.replace_message.borrow_mut().clear();
                    self.render();
                    focus(&self.query);
                } else {
                    self.open_replace();
                }
            }
            "editor-replace-one" => self.replace(false),
            "editor-replace-all" => self.replace(true),
            "editor-indent" => self.indent(true),
            "editor-outdent" => self.indent(false),
            _ => {}
        }
    }

    fn input(self: &Rc<Self>, event: Event) {
        if target_is(&event, &self.query) {
            self.replace_message.borrow_mut().clear();
            self.search();
            if !event
                .dyn_ref::<InputEvent>()
                .is_some_and(InputEvent::is_composing)
            {
                self.nearest();
            }
        } else if target_is(&event, &self.replacement) {
            self.replace_message.borrow_mut().clear();
            self.render();
        } else if target_is(&event, &self.line) {
            self.line_error.borrow_mut().clear();
            self.render();
        }
    }

    fn composition(self: &Rc<Self>, event: Event) {
        let query = target_is(&event, &self.query);
        if !query && !target_is(&event, &self.replacement) {
            return;
        }
        if event.type_() == "compositionstart" {
            self.composing.set(true);
            self.render();
        } else {
            self.composing.set(false);
            self.search();
            if query {
                self.nearest();
            }
        }
    }

    fn keydown(self: &Rc<Self>, event: Event) {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        if event.is_composing() || self.composing.get() {
            return;
        }
        let key = event.key();
        let shortcut = key.to_ascii_lowercase();
        let command = event.ctrl_key() || event.meta_key();
        if command
            && !event.alt_key()
            && !event.shift_key()
            && matches!(key.as_str(), "[" | "]")
            && target_is(&event, &self.editor())
        {
            event.prevent_default();
            self.indent(key == "]");
            return;
        }
        if command
            && !event.alt_key()
            && !event.shift_key()
            && matches!(shortcut.as_str(), "f" | "g" | "h")
        {
            event.prevent_default();
            match shortcut.as_str() {
                "f" => self.open(Mode::Find),
                "g" => self.open(Mode::Line),
                _ => self.open_replace(),
            }
        } else if key == "Escape" && self.mode.get().is_some() {
            event.prevent_default();
            event.stop_propagation();
            self.close();
        } else if key == "Enter" && !command && !event.alt_key() {
            if target_is(&event, &self.query) {
                event.prevent_default();
                self.navigate(!event.shift_key());
            } else if target_is(&event, &self.line) {
                event.prevent_default();
                self.jump();
            } else if target_is(&event, &self.replacement) && !event.shift_key() {
                event.prevent_default();
                self.replace(false);
            }
        }
    }

    fn repaint(self: &Rc<Self>, event: Event) {
        if event.type_() != "scroll" || target_is(&event, &self.editor()) {
            self.queue_highlight();
        }
    }

    fn update_source(self: &Rc<Self>) {
        let source = value(self.editor().as_ref());
        if *self.source.borrow() != source {
            self.replace_message.borrow_mut().clear();
            let mut lines = self.line_starts.borrow_mut();
            lines.clear();
            lines.push(0);
            let mut end = 0;
            for character in String::from(&source).chars() {
                end += character.len_utf16() as u32;
                if character == '\n' {
                    lines.push(end);
                }
            }
            self.source.replace(source);
        }
        self.line_error.borrow_mut().clear();
        self.search();
    }

    fn toggle(self: &Rc<Self>, mode: Mode) {
        if self.mode.get() == Some(mode) {
            self.close();
        } else {
            self.open(mode);
        }
    }

    fn close(self: &Rc<Self>) -> bool {
        if self.mode.replace(None).is_none() {
            return false;
        }
        self.render();
        let editor = self.editor();
        let (top, left) = (editor.scroll_top(), editor.scroll_left());
        focus(&editor);
        editor.set_scroll_top(top);
        editor.set_scroll_left(left);
        (self.on_position)();
        true
    }

    fn open(self: &Rc<Self>, mode: Mode) {
        self.mode.set(Some(mode));
        self.line_error.borrow_mut().clear();
        let input = match mode {
            Mode::Find => &self.query,
            Mode::Line => {
                let editor = self.editor();
                let (start, end) = expect_selection(&editor);
                let caret =
                    if editor.selection_direction().ok().flatten().as_deref() == Some("backward") {
                        start
                    } else {
                        end
                    };
                let line = self
                    .line_starts
                    .borrow()
                    .partition_point(|offset| *offset <= caret);
                self.line.set_value(&line.to_string());
                &self.line
            }
        };
        self.render();
        focus(input);
        input.select();
    }

    fn open_replace(self: &Rc<Self>) {
        self.mode.set(Some(Mode::Find));
        self.line_error.borrow_mut().clear();
        self.replacing.set(true);
        self.replace_message.borrow_mut().clear();
        self.render();
        focus(&self.replacement);
        self.replacement.select();
    }

    fn replace(self: &Rc<Self>, all: bool) {
        if self.mode.get() != Some(Mode::Find) || !self.replacing.get() || self.composing.get() {
            return;
        }
        let editor = self.editor();
        let source = value(editor.as_ref());
        if *self.source.borrow() != source {
            self.update_source();
        }
        if self.matches.borrow().ranges.is_empty() {
            return;
        }
        self.replace_error.set(false);
        let selection = expect_selection(&editor);
        let message = if !all && self.selected(selection).is_none() {
            self.nearest();
            self.t("已定位匹配，再次点击替换", &[])
        } else {
            let query = value(self.query.as_ref());
            let replacement = value(self.replacement.as_ref());
            match replace_edit(
                &source,
                &query,
                &replacement,
                self.case_sensitive.get(),
                (!all).then_some(selection),
                (self.source_limit)(),
            ) {
                Err(_) => {
                    self.replace_error.set(true);
                    self.t("替换后源码超过允许大小，请减少替换内容", &[])
                }
                Ok(None) => {
                    if !all {
                        self.navigate(true);
                    }
                    self.t("文本相同，未修改源码", &[])
                }
                Ok(Some(edit)) => {
                    self.apply_edit(&editor, source, selection, &replacement, edit, all)
                }
            }
        };
        self.replace_message.replace(message);
        self.render();
        focus(&self.replacement);
    }

    fn apply_edit(
        self: &Rc<Self>,
        editor: &HtmlTextAreaElement,
        source: JsString,
        (start, end): (u32, u32),
        replacement: &JsString,
        edit: Replacement,
        all: bool,
    ) -> String {
        let top = editor.scroll_top();
        let left = editor.scroll_left();
        let direction = editor.selection_direction().ok().flatten();
        let expected = source
            .slice(0, edit.from)
            .concat(edit.text.as_ref())
            .concat(source.slice(edit.to, source.length()).as_ref());
        focus(editor);
        // The browser performs a single transaction and dispatches its input
        // event synchronously. The host may reenter update_source here.
        self.insert_text(editor, (edit.from, edit.to), &edit.text);
        let after = value(editor.as_ref());
        (self.on_edit)();
        if after == expected {
            let end = (edit.from + replacement.length()).min(after.length());
            let _ = editor.set_selection_range(end, end);
            if !all && !self.matches.borrow().ranges.is_empty() {
                self.nearest();
            } else {
                let _ = reveal_workbench_source_offset(editor, edit.from);
                (self.on_position)();
            }
            let count = String::from(Number::from(edit.count).to_locale_string(&self.locale));
            self.t("已替换 {0} 处", &[&count])
        } else {
            self.replace_error.set(true);
            if after == source {
                let _ = editor.set_selection_range_with_direction(
                    start,
                    end,
                    direction.as_deref().unwrap_or("none"),
                );
                editor.set_scroll_top(top);
                editor.set_scroll_left(left);
                self.t("未能替换，请直接编辑源码", &[])
            } else {
                self.t("未能完整替换，请撤销后重试", &[])
            }
        }
    }

    fn insert_text(&self, editor: &HtmlTextAreaElement, (start, end): (u32, u32), text: &JsString) {
        if editor.set_selection_range(start, end).is_ok() {
            let _ = self
                .document
                .unchecked_ref::<EditingDocument>()
                .exec_command("insertText", false, text);
        }
    }

    fn indent(&self, indent: bool) {
        if !self.dialog.open() {
            return;
        }
        let editor = self.editor();
        let source = value(editor.as_ref());
        let selection = expect_selection(&editor);
        let direction = editor.selection_direction().ok().flatten();
        let (top, left) = (editor.scroll_top(), editor.scroll_left());
        let edit = indent_edit(&source, selection, indent);
        focus(&editor);
        if let Some(edit) = edit {
            let expected = source
                .slice(0, edit.from)
                .concat(edit.text.as_ref())
                .concat(source.slice(edit.to, source.length()).as_ref());
            self.insert_text(&editor, (edit.from, edit.to), &edit.text);
            let applied = value(editor.as_ref()) == expected;
            let (start, end) = if applied { edit.selection } else { selection };
            let _ = editor.set_selection_range_with_direction(
                start,
                end,
                direction.as_deref().unwrap_or("none"),
            );
            let error = self.node("editor-error");
            error.set_hidden(applied);
            if !applied {
                set_text(&error, &self.t("未能调整缩进，请直接编辑源码", &[]));
            }
            (self.on_edit)();
        }
        editor.set_scroll_top(top);
        editor.set_scroll_left(left);
        (self.on_position)();
    }

    fn search(self: &Rc<Self>) {
        let matches = find_matches(
            &self.source.borrow(),
            &value(self.query.as_ref()),
            self.case_sensitive.get(),
            1000,
        );
        self.matches.replace(matches);
        self.render();
    }

    fn selected(&self, (start, end): (u32, u32)) -> Option<usize> {
        self.matches
            .borrow()
            .ranges
            .iter()
            .position(|range| range.start == start && range.end == end)
    }

    fn nearest(self: &Rc<Self>) {
        let (start, _) = expect_selection(&self.editor());
        let index = self
            .matches
            .borrow()
            .ranges
            .iter()
            .position(|range| range.start >= start)
            .unwrap_or_default();
        self.select_match(index);
    }

    fn navigate(self: &Rc<Self>, next: bool) {
        let selection = expect_selection(&self.editor());
        let selected = self.selected(selection);
        let matches = self.matches.borrow();
        let ranges = &matches.ranges;
        if ranges.is_empty() {
            return;
        }
        let index = match selected {
            Some(index) if next => (index + 1) % ranges.len(),
            Some(index) => (index + ranges.len() - 1) % ranges.len(),
            None if next => ranges
                .iter()
                .position(|range| range.start >= selection.1)
                .unwrap_or_default(),
            None => ranges
                .iter()
                .rposition(|range| range.end <= selection.0)
                .unwrap_or(ranges.len() - 1),
        };
        drop(matches);
        self.select_match(index);
    }

    fn select_match(self: &Rc<Self>, index: usize) {
        let range = self.matches.borrow().ranges.get(index).copied();
        if let Some(range) = range {
            let _ = self.select_range(range.start, range.end);
            self.render();
        }
    }

    fn select_range(&self, start: u32, end: u32) -> Result<(), JsValue> {
        let editor = self.editor();
        editor.set_selection_range(start, end)?;
        reveal_workbench_source_offset(&editor, start)?;
        (self.on_position)();
        Ok(())
    }

    fn jump(self: &Rc<Self>) {
        let value = self.line.value();
        let lines = self.line_starts.borrow();
        let offset = value
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| value.parse::<usize>().ok())
            .flatten()
            .and_then(|line| line.checked_sub(1))
            .and_then(|index| lines.get(index).copied());
        let count = lines.len();
        drop(lines);
        if let Some(offset) = offset {
            self.close();
            let _ = self.select_range(offset, offset);
        } else {
            self.line_error
                .replace(self.t("请输入 1 至 {0} 之间的整数行号", &[&count.to_string()]));
            self.render();
            focus(&self.line);
        }
    }

    fn queue_highlight(self: &Rc<Self>) {
        if self.paint_pending.replace(true) {
            return;
        }
        let weak: Weak<Navigation> = Rc::downgrade(self);
        let paint = Closure::once_into_js(move || {
            if let Some(page) = weak.upgrade() {
                page.paint_pending.set(false);
                page.paint();
            }
        });
        if self
            .window
            .request_animation_frame(paint.unchecked_ref())
            .is_err()
        {
            self.paint_pending.set(false);
        }
    }

    fn paint(&self) {
        let overlay = self.node("editor-match-overlay");
        let editor = self.editor();
        let active = self
            .document
            .active_element()
            .is_some_and(|active| active == *AsRef::<Element>::as_ref(&editor));
        if self.dialog.open()
            && self.mode.get() == Some(Mode::Find)
            && !active
            && let Some(index) = self.selected(expect_selection(&editor))
            && let Some(range) = self.matches.borrow().ranges.get(index).copied()
        {
            let _ = paint_workbench_source_match(&editor, &overlay, range.start, range.end);
        } else {
            overlay.set_text_content(None);
        }
    }

    fn render(self: &Rc<Self>) {
        let mode = self.mode.get();
        self.node("editor-navigation").set_hidden(mode.is_none());
        for (name, tool) in [("find", Mode::Find), ("line", Mode::Line)] {
            self.node(&format!("editor-{name}-controls"))
                .set_hidden(mode != Some(tool));
            let _ = self.node(&format!("editor-{name}-toggle")).set_attribute(
                "aria-expanded",
                if mode == Some(tool) { "true" } else { "false" },
            );
        }
        let replacing = mode == Some(Mode::Find) && self.replacing.get();
        self.node("editor-replace-controls").set_hidden(!replacing);
        let toggle = self.node("editor-replace-toggle");
        let _ = toggle.set_attribute("aria-expanded", if replacing { "true" } else { "false" });
        let label = if replacing {
            "隐藏源码替换"
        } else {
            "显示源码替换"
        };
        let _ = toggle.set_attribute("aria-label", &self.t(label, &[]));
        let selected = self.selected(expect_selection(&self.editor()));
        let matches = self.matches.borrow();
        let count = matches.ranges.len();
        let suffix = if matches.truncated { "+" } else { "" };
        drop(matches);
        let replace_disabled = !replacing || self.composing.get() || count == 0;
        self.button("editor-replace-one")
            .set_disabled(replace_disabled);
        self.button("editor-replace-all")
            .set_disabled(replace_disabled);
        let status = self.node("editor-replace-status");
        let message = self.replace_message.borrow();
        status.set_hidden(!replacing || message.is_empty());
        set_text(&status, &message);
        let _ = status
            .class_list()
            .toggle_with_force("error", self.replace_error.get());
        let position = selected.map_or(0, |index| index + 1);
        set_text(
            &self.node("editor-find-position"),
            &format!("{position}/{count}{suffix}"),
        );
        let _ = self.node("editor-find-case").set_attribute(
            "aria-pressed",
            if self.case_sensitive.get() {
                "true"
            } else {
                "false"
            },
        );
        self.button("editor-find-prev").set_disabled(count == 0);
        self.button("editor-find-next").set_disabled(count == 0);
        let lines = self.line_starts.borrow().len().to_string();
        self.line.set_max(&lines);
        let error = self.line_error.borrow();
        let _ = self.line.set_attribute(
            "aria-invalid",
            if error.is_empty() { "false" } else { "true" },
        );
        set_text(
            &self.node("editor-line-range"),
            &self.t("/ {0} 行", &[&lines]),
        );
        let target = self.node("editor-line-error");
        target.set_hidden(mode != Some(Mode::Line) || error.is_empty());
        set_text(&target, &error);
        self.queue_highlight();
    }
}

pub(crate) struct EditorPosition {
    start: u32,
    end: u32,
    direction: String,
    top: i32,
    left: i32,
}

impl EditorPosition {
    pub(crate) fn capture(editor: &HtmlTextAreaElement) -> Self {
        let (start, end) = expect_selection(editor);
        Self {
            start,
            end,
            direction: editor
                .selection_direction()
                .ok()
                .flatten()
                .unwrap_or_else(|| "none".into()),
            top: editor.scroll_top(),
            left: editor.scroll_left(),
        }
    }

    pub(crate) fn restore(&self, editor: &HtmlTextAreaElement) {
        let _ = editor.set_selection_range_with_direction(self.start, self.end, &self.direction);
        editor.set_scroll_top(self.top);
        editor.set_scroll_left(self.left);
    }
}
