mod markdown;

use crate::{
    archive_chrome::render_archive_icons,
    archive_markup::icon,
    browser::{Listener, translated},
    markup_text::escape_html as escape,
};
use js_sys::{Array, Function};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, FocusOptions, HtmlElement, HtmlTemplateElement};

const PREVIEW_LINES: usize = 18;

thread_local! {
    static NEXT_CODE: Cell<u64> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CopyStatus {
    #[default]
    Idle,
    Copied,
    Failed,
}

struct CodeState {
    root: Element,
    translate: Function,
    source: String,
    language: String,
    label: String,
    preview: bool,
    expanded: bool,
    copy: CopyStatus,
    revision: u64,
}

struct CodeView {
    state: Rc<RefCell<CodeState>>,
    _click: Listener,
}

impl CodeView {
    fn new(root: Element, translate: &Function) -> Result<Self, JsValue> {
        let id = NEXT_CODE.with(|next| {
            next.set(next.get() + 1);
            format!("chat-code-{}", next.get())
        });
        root.set_class_name("chat-code");
        root.set_inner_html(&format!(
            r#"<header class="chat-code-header"><span data-chat-code-label></span><button type="button" data-chat-code-copy></button></header><pre id="{id}" tabindex="0" translate="no"><code></code></pre>"#,
        ));
        let state = Rc::new(RefCell::new(CodeState {
            root: root.clone(),
            translate: translate.clone(),
            source: String::new(),
            language: String::new(),
            label: String::new(),
            preview: false,
            expanded: false,
            copy: CopyStatus::Idle,
            revision: 0,
        }));
        let weak = Rc::downgrade(&state);
        let click = Listener::new(root.into(), "click", move |event| {
            let target = event
                .target()
                .and_then(|target| target.dyn_into::<Element>().ok());
            let (Some(target), Some(state)) = (target, weak.upgrade()) else {
                return;
            };
            if target
                .closest("[data-chat-code-toggle]")
                .ok()
                .flatten()
                .is_some()
            {
                let mut state = state.borrow_mut();
                state.expanded = !state.expanded;
                let _ = state.draw_source().and_then(|()| render_archive_icons());
            } else if target
                .closest("[data-chat-code-copy]")
                .ok()
                .flatten()
                .is_some()
            {
                Self::copy(&state);
            }
        })?;
        Ok(Self {
            state,
            _click: click,
        })
    }

    fn update(
        &self,
        source: String,
        language: &str,
        label: Option<&str>,
        preview: bool,
    ) -> Result<(), JsValue> {
        let mut state = self.state.borrow_mut();
        let language = language
            .split(crate::rich_prose::whitespace)
            .find(|part| !part.is_empty())
            .unwrap_or("");
        let label = label
            .filter(|label| !label.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if language.is_empty() {
                    translated(&state.translate, "代码", &[])
                } else {
                    language.into()
                }
            });
        let source_changed = source != state.source;
        if !state.label.is_empty()
            && !source_changed
            && state.language == language
            && state.label == label
            && state.preview == preview
        {
            return Ok(());
        }
        if source_changed {
            state.revision += 1;
            state.copy = CopyStatus::Idle;
        }
        state.source = source;
        state.language = language.into();
        state.label = label;
        state.preview = preview;
        state.root.set_attribute("aria-label", &state.label)?;
        state
            .element("pre")?
            .set_attribute("aria-label", &state.label)?;
        state
            .element("[data-chat-code-label]")?
            .set_text_content(Some(&state.label));
        state.draw_source()?;
        state.draw_copy()?;
        Ok(())
    }

    fn copy(state: &Rc<RefCell<CodeState>>) {
        let (source, revision) = {
            let mut state = state.borrow_mut();
            state.revision += 1;
            (state.source.clone(), state.revision)
        };
        let weak = Rc::downgrade(state);
        spawn_local(async move {
            let ok = match web_sys::window().map(|window| window.navigator().clipboard()) {
                Some(clipboard) if !clipboard.is_undefined() => {
                    JsFuture::from(clipboard.write_text(&source)).await.is_ok()
                }
                _ => false,
            };
            let Some(state) = weak.upgrade() else { return };
            {
                let mut state = state.borrow_mut();
                if state.revision != revision {
                    return;
                }
                state.copy = if ok {
                    CopyStatus::Copied
                } else {
                    CopyStatus::Failed
                };
                let _ = state.draw_copy().and_then(|()| render_archive_icons());
            }
            if ok && let Some(window) = web_sys::window() {
                let weak = Rc::downgrade(&state);
                let reset = Closure::once_into_js(move || {
                    if let Some(state) = weak.upgrade() {
                        let mut state = state.borrow_mut();
                        if state.revision == revision {
                            state.copy = CopyStatus::Idle;
                            let _ = state.draw_copy().and_then(|()| render_archive_icons());
                        }
                    }
                });
                let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    reset.unchecked_ref(),
                    1800,
                );
            }
        });
    }

    fn root(&self) -> Element {
        self.state.borrow().root.clone()
    }
}

impl CodeState {
    fn element(&self, selector: &str) -> Result<Element, JsValue> {
        self.root
            .query_selector(selector)?
            .ok_or_else(|| format!("Missing chat code element {selector}").into())
    }

    fn draw_source(&self) -> Result<(), JsValue> {
        let lines = self.source.bytes().filter(|&byte| byte == b'\n').count() + 1;
        let long = self.preview && lines > PREVIEW_LINES;
        let shown = if long && !self.expanded {
            let end = self
                .source
                .match_indices('\n')
                .nth(PREVIEW_LINES - 1)
                .map(|(at, _)| at)
                .unwrap_or(self.source.len());
            &self.source[..end]
        } else {
            &self.source
        };
        let code = self.element("pre > code")?;
        if self.language.eq_ignore_ascii_case("lean") || self.language.eq_ignore_ascii_case("lean4")
        {
            let mut html = String::new();
            for line in theoremos_lean_source::lines(shown) {
                for segment in line.segments {
                    let text = escape(segment.text).replace('\r', "&#13;");
                    if let Some(kind) = segment.kind {
                        write!(html, "<span class=\"lean-{}\">{text}</span>", kind.label())
                            .unwrap();
                    } else {
                        html.push_str(&text);
                    }
                }
                if line.terminated {
                    html.push('\n');
                }
            }
            code.set_inner_html(&html);
        } else {
            code.set_text_content(Some(shown));
        }
        self.root.set_attribute(
            "data-expanded",
            if self.expanded { "true" } else { "false" },
        )?;
        let toggle = self.root.query_selector("[data-chat-code-toggle]")?;
        if !long {
            if let Some(toggle) = toggle {
                toggle.remove();
            }
            return Ok(());
        }
        let toggle = if let Some(toggle) = toggle {
            toggle
        } else {
            let pre = self.element("pre")?;
            let document = self.root.owner_document().ok_or("Missing chat document")?;
            let button = document.create_element("button")?;
            button.set_class_name("chat-code-toggle");
            button.set_attribute("type", "button")?;
            button.set_attribute("data-chat-code-toggle", "")?;
            button.set_attribute("aria-controls", &pre.id())?;
            self.root
                .insert_before(&button, pre.next_sibling().as_ref())?;
            button
        };
        toggle.set_attribute(
            "aria-expanded",
            if self.expanded { "true" } else { "false" },
        )?;
        let lines = lines.to_string();
        let (key, args): (_, &[&str]) = if self.expanded {
            ("收起", &[])
        } else {
            ("展开全部 {0} 行", &[lines.as_str()])
        };
        toggle.set_inner_html(&format!(
            "{}{}",
            icon(if self.expanded {
                "chevron-up"
            } else {
                "chevron-down"
            }),
            escape(&translated(&self.translate, key, args))
        ));
        Ok(())
    }

    fn draw_copy(&self) -> Result<(), JsValue> {
        let button = self.element("[data-chat-code-copy]")?;
        let copied = self.copy == CopyStatus::Copied;
        let label = translated(
            &self.translate,
            if copied {
                "代码已复制"
            } else {
                "复制代码"
            },
            &[],
        );
        button.set_attribute("title", &translated(&self.translate, "复制代码", &[]))?;
        button.set_attribute("aria-label", &label)?;
        button.set_inner_html(&format!(
            "{}<span>{}</span>",
            icon(if copied { "check" } else { "copy" }),
            escape(&label)
        ));
        let error = self.root.query_selector(".chat-code-copy-error")?;
        if self.copy == CopyStatus::Failed {
            if error.is_none() {
                let document = self.root.owner_document().ok_or("Missing chat document")?;
                let error = document.create_element("p")?;
                error.set_class_name("chat-code-copy-error");
                error.set_attribute("role", "status")?;
                error.set_text_content(Some(&translated(
                    &self.translate,
                    "复制失败，请选择代码复制。",
                    &[],
                )));
                self.root.append_child(&error)?;
            }
        } else if let Some(error) = error {
            error.remove();
        }
        Ok(())
    }
}

struct MountedFormula {
    value: markdown::Formula,
    node: Element,
    cleanup: Function,
}

impl Drop for MountedFormula {
    fn drop(&mut self) {
        let _ = self.cleanup.call0(&JsValue::UNDEFINED);
    }
}

#[wasm_bindgen]
pub struct ChatMessageView {
    root: HtmlElement,
    translate: Function,
    formula: Function,
    text: Option<String>,
    formulas: Vec<Option<MountedFormula>>,
    codes: Vec<CodeView>,
    standalone: Option<CodeView>,
}

#[wasm_bindgen]
impl ChatMessageView {
    #[wasm_bindgen(constructor)]
    pub fn new(root: HtmlElement, translate: Function, formula: Function) -> Self {
        Self {
            root,
            translate,
            formula,
            text: None,
            formulas: Vec::new(),
            codes: Vec::new(),
            standalone: None,
        }
    }

    pub fn update(&mut self, text: String) -> Result<(), JsValue> {
        if self.text.as_deref() == Some(text.as_str()) {
            return Ok(());
        }
        let document = self.root.owner_document().ok_or("Missing chat document")?;
        let focused = document
            .active_element()
            .filter(|node| self.root.contains(Some(node)));
        let next: HtmlTemplateElement = document.create_element("template")?.unchecked_into();
        let message = markdown::render(&text);
        next.set_inner_html(&message.html);
        let fragment = next.content();
        let code_slots = fragment.query_selector_all("[data-chat-code-slot]")?;
        for (index, code) in message.codes.into_iter().enumerate() {
            let slot = code_slots
                .item(index as u32)
                .ok_or("Missing chat code slot")?;
            if self.codes.len() == index {
                self.codes.push(CodeView::new(
                    document.create_element("section")?,
                    &self.translate,
                )?);
            }
            let view = &self.codes[index];
            view.update(code.source, &code.language, None, true)?;
            if let Some(parent) = slot.parent_node() {
                parent.replace_child(&view.root(), &slot)?;
            }
        }
        self.codes.truncate(code_slots.length() as usize);

        let formula_slots = fragment.query_selector_all("[data-chat-formula]")?;
        for (index, value) in message.formulas.into_iter().enumerate() {
            let Some(node) =
                fragment.query_selector(&format!("[data-chat-formula=\"{index}\"]"))?
            else {
                continue;
            };
            let previous = self.formulas.get_mut(index).and_then(Option::take);
            let mounted =
                if let Some(previous) = previous.filter(|previous| previous.value == value) {
                    if let Some(parent) = node.parent_node() {
                        parent.replace_child(&previous.node, &node)?;
                    }
                    previous
                } else {
                    let args = Array::new();
                    args.push(&node.clone().into());
                    args.push(&value.source.as_str().into());
                    args.push(&value.fallback.as_str().into());
                    args.push(&value.suffix.as_str().into());
                    args.push(&value.display.into());
                    args.push(&value.complete.into());
                    let cleanup: Function =
                        self.formula.apply(&JsValue::UNDEFINED, &args)?.dyn_into()?;
                    MountedFormula {
                        value,
                        node,
                        cleanup,
                    }
                };
            if self.formulas.len() <= index {
                self.formulas.resize_with(index + 1, || None);
            }
            self.formulas[index] = Some(mounted);
        }
        // Keep formula slots at their stable ordinal even if a Markdown context suppressed a token.
        let mut seen = Vec::with_capacity(formula_slots.length() as usize);
        for index in 0..formula_slots.length() {
            let Some(node) = formula_slots
                .item(index)
                .and_then(|node| node.dyn_into::<Element>().ok())
            else {
                continue;
            };
            if let Some(index) = node
                .get_attribute("data-chat-formula")
                .and_then(|index| index.parse::<usize>().ok())
            {
                seen.push(index);
            }
        }
        for (index, mounted) in self.formulas.iter_mut().enumerate() {
            if seen.binary_search(&index).is_err() {
                *mounted = None;
            }
        }
        self.formulas
            .truncate(seen.last().map_or(0, |index| index + 1));

        self.root.set_text_content(None);
        self.root.append_child(&fragment)?;
        self.text = Some(text);
        if let Some(focused) = focused
            .filter(|node| self.root.contains(Some(node)))
            .and_then(|node| node.dyn_into::<HtmlElement>().ok())
        {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            focused.focus_with_options(&options)?;
        }
        render_archive_icons()
    }

    pub fn update_code(
        &mut self,
        text: String,
        language: String,
        label: Option<String>,
        preview: bool,
    ) -> Result<(), JsValue> {
        if self.standalone.is_none() {
            let document = self.root.owner_document().ok_or("Missing chat document")?;
            let view = CodeView::new(document.create_element("section")?, &self.translate)?;
            self.root.append_child(&view.root())?;
            self.standalone = Some(view);
        }
        self.standalone
            .as_ref()
            .unwrap()
            .update(text, &language, label.as_deref(), preview)?;
        render_archive_icons()
    }
}
