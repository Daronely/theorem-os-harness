use crate::{
    browser::{Listener, translated},
    workbench_editor_navigation::{
        EditorNavigation, EditorPosition, control, expect_selection, focus, value,
    },
    workbench_editor_review::EditorReview,
};
use js_sys::{Function, JsString, Reflect};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Document, Element, Event, HtmlDialogElement, HtmlElement, HtmlTextAreaElement};

struct Editor {
    document: Document,
    dialog: HtmlDialogElement,
    confirmation: HtmlDialogElement,
    editor: RefCell<HtmlTextAreaElement>,
    draft: HtmlTextAreaElement,
    baseline: RefCell<JsString>,
    close_position: RefCell<Option<EditorPosition>>,
    from_preview: Cell<bool>,
    opened_revision: Cell<f64>,
    revision: Function,
    source_limit: Function,
    translate: Function,
    on_apply: Function,
    show_dialog: Function,
    navigation: OnceCell<EditorNavigation>,
    review: OnceCell<EditorReview>,
}

#[wasm_bindgen]
pub struct WorkbenchEditor {
    editor: Rc<Editor>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchEditor {
    #[wasm_bindgen(constructor)]
    pub fn new(
        dialog: HtmlDialogElement,
        translate: Function,
        locale: String,
        revision: Function,
        source_limit: Function,
        on_apply: Function,
        show_dialog: Function,
    ) -> Result<WorkbenchEditor, JsValue> {
        let document = dialog
            .owner_document()
            .ok_or_else(|| JsValue::from_str("Missing editor document"))?;
        let editor = Rc::new(Editor {
            confirmation: document
                .get_element_by_id("editor-discard-dialog")
                .ok_or_else(|| JsValue::from_str("Missing discard confirmation"))?
                .dyn_into()?,
            draft: document
                .get_element_by_id("source")
                .ok_or_else(|| JsValue::from_str("Missing draft source"))?
                .dyn_into()?,
            editor: RefCell::new(control(&dialog, "expanded-source")?.dyn_into()?),
            document: document.clone(),
            dialog: dialog.clone(),
            baseline: RefCell::new("".into()),
            close_position: RefCell::new(None),
            from_preview: Cell::new(false),
            opened_revision: Cell::new(0.),
            revision,
            source_limit,
            translate: translate.clone(),
            on_apply,
            show_dialog,
            navigation: OnceCell::new(),
            review: OnceCell::new(),
        });
        let weak = Rc::downgrade(&editor);
        let weak_edit = weak.clone();
        let weak_limit = weak.clone();
        let navigation = EditorNavigation::new(
            dialog.clone(),
            translate.clone(),
            locale.clone(),
            Box::new(move || {
                if let Some(editor) = weak.upgrade() {
                    editor.update_position();
                }
            }),
            Box::new(move || {
                if let Some(editor) = weak_edit.upgrade() {
                    editor.update_source();
                }
            }),
            Box::new(move || weak_limit.upgrade().map_or(0., |editor| editor.limit())),
        )?;
        editor.navigation.set(navigation).ok().unwrap();
        let weak = Rc::downgrade(&editor);
        let weak_position = weak.clone();
        let weak_locate = weak.clone();
        let review = EditorReview::new(
            dialog.clone(),
            translate,
            locale,
            Box::new(move || {
                if let Some(editor) = weak.upgrade() {
                    editor.navigation().close();
                }
            }),
            Box::new(move || {
                if let Some(editor) = weak_position.upgrade() {
                    editor.update_position();
                }
            }),
            Box::new(move |offset| {
                if let Some(editor) = weak_locate.upgrade() {
                    let _ = editor.navigation().locate(offset.into(), offset.into());
                }
            }),
        )?;
        editor.review.set(review).ok().unwrap();

        let mut listeners = Vec::new();
        for (target, event, handler) in [
            (
                dialog.clone().into(),
                "click",
                Editor::click as fn(&Editor, Event),
            ),
            (dialog.clone().into(), "cancel", Editor::cancel),
            (dialog.clone().into(), "input", Editor::input),
            (dialog.into(), "close", Editor::closed),
            (editor.confirmation.clone().into(), "click", Editor::click),
            (
                editor.confirmation.clone().into(),
                "cancel",
                Editor::cancel_discard,
            ),
            (
                document.into(),
                "selectionchange",
                Editor::selection_changed,
            ),
        ] {
            let weak = Rc::downgrade(&editor);
            listeners.push(Listener::new(target, event, move |event| {
                if let Some(editor) = weak.upgrade() {
                    handler(&editor, event);
                }
            })?);
        }
        Ok(Self {
            editor,
            _listeners: listeners,
        })
    }

    pub fn open(
        &self,
        environment: &str,
        start: Option<f64>,
        end: Option<f64>,
    ) -> Result<(), JsValue> {
        let editor = &self.editor;
        if editor.dialog.open() {
            return Ok(());
        }
        editor.from_preview.set(
            start.is_some()
                || editor.document.active_element().is_some_and(|element| {
                    element.closest("#draft-preview").ok().flatten().is_some()
                }),
        );
        editor.opened_revision.set(editor.current_revision());
        // Start a new native undo buffer on each opening.
        let previous = editor.buffer();
        let buffer: HtmlTextAreaElement = previous.clone_node()?.dyn_into()?;
        Reflect::set(
            buffer.as_ref(),
            &"value".into(),
            &value(editor.draft.as_ref()),
        )?;
        previous.replace_with_with_node_1(&buffer)?;
        editor.editor.replace(buffer.clone());
        let baseline = value(buffer.as_ref());
        editor.baseline.replace(baseline.clone());
        editor.close_position.replace(None);
        editor.navigation().reset(buffer.clone());
        editor.review().reset(buffer.clone(), baseline);
        buffer.set_selection_range(0, 0)?;
        editor
            .node("editor-environment")
            .set_text_content(Some(environment));
        editor.node("editor-error").set_hidden(true);
        editor.update_source();
        editor.show(&editor.dialog)?;
        buffer.focus()?;
        buffer.set_scroll_top(0);
        buffer.set_scroll_left(0);
        if let (Some(start), Some(end)) = (start, end) {
            editor.navigation().locate(start, end)?;
        }
        Ok(())
    }
}

impl Editor {
    fn buffer(&self) -> HtmlTextAreaElement {
        self.editor.borrow().clone()
    }

    fn navigation(&self) -> &EditorNavigation {
        self.navigation.get().unwrap()
    }

    fn review(&self) -> &EditorReview {
        self.review.get().unwrap()
    }

    fn node(&self, id: &str) -> HtmlElement {
        control(&self.dialog, id).unwrap_throw()
    }

    fn current_revision(&self) -> f64 {
        self.revision
            .call0(&JsValue::UNDEFINED)
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(f64::NAN)
    }

    fn limit(&self) -> f64 {
        self.source_limit
            .call0(&JsValue::UNDEFINED)
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or_default()
    }

    fn show(&self, dialog: &HtmlDialogElement) -> Result<(), JsValue> {
        self.show_dialog
            .call1(&JsValue::UNDEFINED, dialog.as_ref())?;
        Ok(())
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
            "close-editor" | "cancel-editor" => self.request_close(),
            "close-editor-discard" | "keep-editing" => self.keep_editing(),
            "discard-editor-changes" => {
                self.confirmation.close();
                self.close_position.replace(None);
                self.dialog.close();
            }
            "apply-editor" => self.apply().unwrap_throw(),
            _ => {}
        }
    }

    fn cancel(&self, event: Event) {
        event.prevent_default();
        if !self.review().close() && !self.navigation().close() {
            self.request_close();
        }
    }

    fn cancel_discard(&self, event: Event) {
        event.prevent_default();
        self.keep_editing();
    }

    fn request_close(&self) {
        if !self.dialog.open() || self.confirmation.open() {
            return;
        }
        self.review().close();
        let editor = self.buffer();
        if value(editor.as_ref()) == *self.baseline.borrow() {
            self.dialog.close();
            return;
        }
        self.close_position
            .replace(Some(EditorPosition::capture(&editor)));
        self.show(&self.confirmation).unwrap_throw();
        let _ = control(&self.confirmation, "keep-editing")
            .unwrap_throw()
            .focus();
    }

    fn keep_editing(&self) {
        if !self.confirmation.open() {
            return;
        }
        self.confirmation.close();
        let position = self.close_position.take();
        if !self.dialog.open() {
            return;
        }
        self.review().close();
        let editor = self.buffer();
        focus(&editor);
        if let Some(position) = position {
            position.restore(&editor);
        }
        self.update_position();
    }

    fn closed(&self, _: Event) {
        if self.dialog.open() {
            return;
        }
        let from_preview = self.from_preview.replace(false);
        self.close_position.replace(None);
        self.confirmation.close();
        if !from_preview
            || self
                .document
                .query_selector("dialog[open]")
                .ok()
                .flatten()
                .is_some()
            || self.document.active_element().is_some_and(|active| {
                self.document.body().is_some_and(|body| {
                    AsRef::<JsValue>::as_ref(&active) != AsRef::<JsValue>::as_ref(&body)
                }) && !self.dialog.contains(Some(&active))
            })
        {
            return;
        }
        // Applying a change can remove the preview location that opened the editor.
        if let Some(fallback) = self
            .document
            .query_selector("#draft-preview [data-draft-action=\"edit\"]")
            .ok()
            .flatten()
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
            && fallback.get_client_rects().length() > 0
        {
            focus(&fallback);
        }
    }

    fn apply(&self) -> Result<(), JsValue> {
        let source = value(self.buffer().as_ref());
        let text = String::from(&source);
        let error = if source.trim().length() == 0 {
            Some("Lean 源码不能为空")
        } else if text.contains('\0') {
            Some("源码包含无效字符")
        } else if text.len() as f64 > self.limit() {
            Some("Lean 源码超出允许大小")
        } else if self.opened_revision.get() != self.current_revision() {
            Some("原始草稿已变化，请重新打开编辑器后修改")
        } else {
            None
        };
        let label = error.map(|key| translated(&self.translate, key, &[]));
        let target = self.node("editor-error");
        target.set_text_content(label.as_deref());
        target.set_hidden(error.is_none());
        self.review().close();
        if error.is_none() {
            if source != value(self.draft.as_ref()) {
                self.on_apply.call1(&JsValue::UNDEFINED, source.as_ref())?;
            }
            self.dialog.close();
        }
        Ok(())
    }

    fn input(&self, event: Event) {
        if event.target().is_some_and(|target| {
            AsRef::<JsValue>::as_ref(&target) == AsRef::<JsValue>::as_ref(&self.buffer())
        }) {
            self.node("editor-error").set_hidden(true);
            self.update_source();
        }
    }

    fn update_source(&self) {
        let source = value(self.buffer().as_ref());
        let text = String::from(&source);
        let size = text.len();
        let limit = self.limit();
        let lines = text.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let mut label = translated(&self.translate, "{0} 行", &[&lines.to_string()]);
        if limit > 0. && size as f64 >= limit * 0.8 {
            label.push_str(&format!(
                " · {} / {}",
                byte_label(size),
                byte_label(limit as usize)
            ));
        }
        let target = self.node("editor-count");
        target.set_text_content(Some(&label));
        let _ = target
            .class_list()
            .toggle_with_force("over-limit", limit > 0. && size as f64 > limit);
        let modified = source != *self.baseline.borrow();
        let target = self.node("editor-change-status");
        let label = translated(
            &self.translate,
            if modified {
                "修改尚未应用"
            } else {
                "未修改"
            },
            &[],
        );
        if target.text_content().as_deref() != Some(&label) {
            target.set_text_content(Some(&label));
        }
        let _ = target.class_list().toggle_with_force("modified", modified);
        self.navigation().update_source();
        self.review().update_source();
        self.update_position();
    }

    fn selection_changed(&self, _: Event) {
        if self.dialog.open()
            && self.document.active_element().is_some_and(|active| {
                AsRef::<JsValue>::as_ref(&active) == AsRef::<JsValue>::as_ref(&self.buffer())
            })
        {
            self.update_position();
        }
    }

    fn update_position(&self) {
        let editor = self.buffer();
        let (start, end) = expect_selection(&editor);
        let backward = editor.selection_direction().ok().flatten().as_deref() == Some("backward");
        let caret = if backward { start } else { end };
        let source = value(editor.as_ref());
        let prefix: String = source.slice(0, caret).into();
        let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
        let label = translated(
            &self.translate,
            "第 {0} 行 · 第 {1} 列",
            &[&line.to_string(), &column.to_string()],
        );
        let target = self.node("editor-position");
        if target.text_content().as_deref() != Some(&label) {
            target.set_text_content(Some(&label));
        }
        if target.title() != label {
            target.set_title(&label);
        }
        self.navigation().update_selection();
    }
}

fn byte_label(bytes: usize) -> String {
    if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{bytes} B")
    }
}
