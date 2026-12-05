use super::*;
#[cfg(feature = "workbench")]
use web_sys::HtmlFormElement;
use web_sys::{
    Event, EventTarget, HtmlInputElement, HtmlSelectElement, KeyboardEvent, MouseEvent,
    PageTransitionEvent, PopStateEvent,
};

fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

fn text_ref(element: &Element) -> Result<Option<StepRef>, JsValue> {
    if let Some(step) = element.closest(".explain-steps > li[data-step]")? {
        return Ok(ref_of(&step));
    }
    Ok(element
        .closest(".explain-statement-block")?
        .and_then(|block| {
            ref_of(&block).map(|reference| StepRef {
                statement: true,
                ..reference
            })
        }))
}

impl Reader {
    fn listen(
        &mut self,
        target: EventTarget,
        event: &'static str,
        handler: impl Fn(&mut Reader, Event) -> Result<(), JsValue> + 'static,
    ) -> Result<(), JsValue> {
        let owner = self.owner.clone();
        self.listeners
            .push(Listener::new(target, event, move |event| {
                handle(&owner, |reader| handler(reader, event));
            })?);
        Ok(())
    }

    pub(super) fn bind_events(&mut self) -> Result<(), JsValue> {
        let button = self.element("locale-switch")?;
        self.locale.prepare_switch(&button)?;
        self.listen(button.into(), "click", |reader, _| {
            reader.locale.switch(&reader.window)
        })?;
        self.listen(self.document.clone().into(), "click", Self::click)?;
        self.listen(self.document.clone().into(), "change", Self::change)?;
        self.listen(self.window.clone().into(), "hashchange", |reader, _| {
            reader.hashchange()
        })?;
        self.listen(self.window.clone().into(), "popstate", |reader, event| {
            reader.popstate(event.unchecked_into::<PopStateEvent>())
        })?;
        self.listen(self.prose.clone().into(), "mouseover", |reader, event| {
            let Some(element) = target(&event) else {
                return Ok(());
            };
            reader.hover(text_ref(&element)?);
            reader.mark_use(reader.pointed(&element)?.as_deref())
        })?;
        self.listen(self.prose.clone().into(), "mouseleave", |reader, _| {
            reader.hover(None);
            reader.mark_use(None)
        })?;
        self.listen(self.prose.clone().into(), "focusin", |reader, event| {
            if let Some(element) = target(&event)
                && let Some(spans) = reader.pointed(&element)?
            {
                reader.mark_use(Some(&spans))?;
            }
            Ok(())
        })?;
        self.listen(self.prose.clone().into(), "focusout", |reader, _| {
            reader.mark_use(None)
        })?;
        self.listen(self.prose.clone().into(), "keydown", |reader, event| {
            let key = event.unchecked_ref::<KeyboardEvent>().key();
            if matches!(key.as_str(), "Enter" | " ")
                && let Some(element) = target(&event)
                && element.matches("[role=button][data-action]")?
                && let Ok(button) = element.dyn_into::<HtmlElement>()
            {
                event.prevent_default();
                // A synthetic click dispatches synchronously. Let it run once the current handler exits.
                let click = Closure::once_into_js(move || button.click());
                reader.window.queue_microtask(click.unchecked_ref());
            }
            Ok(())
        })?;
        #[cfg(feature = "workbench")]
        self.listen(self.dialog_element.clone().into(), "submit", Self::submit)?;
        self.listen(
            self.dialog_element.clone().into(),
            "cancel",
            |reader, event| {
                if reader.busy {
                    event.prevent_default();
                }
                Ok(())
            },
        )?;
        self.listen(self.dialog_element.clone().into(), "close", |reader, _| {
            if reader.dialog.take().is_some() {
                reader.error = JsValue::UNDEFINED;
                reader.draw()?;
            }
            Ok(())
        })?;
        self.listen(self.window.clone().into(), "pagehide", |_, event| {
            if !event.unchecked_ref::<PageTransitionEvent>().persisted() {
                READER.with(|page| page.borrow_mut().take());
            }
            Ok(())
        })?;
        Ok(())
    }

    fn hover(&mut self, reference: Option<StepRef>) {
        if let Some(lean) = &mut self.lean {
            lean.hover(
                reference.map(|item| item.section),
                reference.and_then(|item| item.step),
                reference.is_some_and(|item| item.statement),
            );
        }
    }

    fn pointed(&self, element: &Element) -> Result<Option<Vec<Span>>, JsValue> {
        if let Some(citation) = element.closest(".explain-use[data-use]")? {
            return self.spans(&citation, true).map(Some);
        }
        element
            .closest("[data-action=link], [data-action=correspondence]")?
            .map(|link| self.spans(&link, false))
            .transpose()
    }

    fn spans(&self, element: &Element, citation: bool) -> Result<Vec<Span>, JsValue> {
        let Some(lean) = &self.lean else {
            return Ok(Vec::new());
        };
        let spans = if element.has_attribute("data-correspondence") {
            lean.fragment_spans(element)
        } else {
            lean.linked_spans(element, citation)
        };
        parse(&spans)
    }

    fn point(&mut self, chosen: Vec<u32>) -> Result<(), JsValue> {
        let Some(lean) = &self.lean else {
            return Ok(());
        };
        self.pinned = parse(&lean.original_spans(chosen.clone()))?;
        self.chosen = chosen.into_iter().collect();
        let span = self.pinned.first().copied();
        if span.is_some() {
            self.show_lean();
        }
        self.draw()?;
        self.mark_use(None)?;
        if let Some(span) = span {
            self.frame(move |reader| reader.reveal_line(span.line, Some(span)))
        } else {
            self.toast(&self.localized(
                "Lean 源码里没有原样写出这一段；审核模型可能引用了 Lean 展开后的类型",
                &[],
            ))
        }
    }

    fn selecting(&self) -> bool {
        self.window
            .get_selection()
            .ok()
            .flatten()
            .is_some_and(|selection| !selection.is_collapsed())
    }

    fn click(&mut self, event: Event) -> Result<(), JsValue> {
        let Some(element) = target(&event) else {
            return Ok(());
        };
        let selecting = self.selecting();
        if !selecting && let Some(row) = element.closest(".lean-row")? {
            let selection = data(&row, "line")
                .parse()
                .ok()
                .and_then(|line| self.lean.as_ref()?.step_at_line(line));
            if let Some(selection) = selection {
                let selection: LineSelection = parse(&selection)?;
                self.select(selection.reference, false, selection.gap, Vec::new())?;
            }
            return Ok(());
        }
        let Some(action) = element.closest("[data-action]")? else {
            if !selecting
                && (self.narrow() || self.compare)
                && (element.closest(".explain-reviews")?.is_none()
                    || element.closest(".explain-statement")?.is_some())
                && let Some(reference) = text_ref(&element)?
            {
                self.select(reference, true, None, Vec::new())?;
            }
            return Ok(());
        };
        let name = data(&action, "action");
        match name.as_str() {
            "correspondence" if !selecting => {
                if let Some(lean) = &mut self.lean {
                    let chosen = lean.select_fragment(&action);
                    self.point(chosen)?;
                }
            }
            "wider" => {
                if let Some(chosen) = self.lean.as_mut().and_then(ExplanationLean::wider_fragment) {
                    self.point(chosen)?;
                }
            }
            "skip-proof" if present(&self.overview) => {
                event.prevent_default();
                focus(if self.narrow() && self.pane_lean {
                    &self.lean_scroll
                } else {
                    &self.prose
                })?;
            }
            "lines" | "use-lean" | "link" if name != "link" || !selecting => {
                if let Some(reference) = ref_of(&action) {
                    let spans = if name == "lines" {
                        Vec::new()
                    } else {
                        self.spans(&action, name == "use-lean")?
                    };
                    self.select(reference, true, None, spans)?;
                }
            }
            "use" | "proof-jump" | "contents-jump" | "contents-rail-jump" | "mainline-jump"
            | "section-next" => {
                let keyboard = event
                    .dyn_ref::<MouseEvent>()
                    .is_some_and(|event| event.detail() == 0);
                self.jump(&action, keyboard)?;
            }
            "return" => {
                self.returning = true;
                self.window.history()?.back()?;
            }
            "generate" | "cancel" | "delete" | "contents" => {
                self.dialog = Some(name);
                self.error = JsValue::UNDEFINED;
                self.draw()?;
            }
            "close-dialog" => {
                self.dialog = None;
                self.draw()?;
            }
            #[cfg(feature = "workbench")]
            "confirm-cancel" => {
                if let Some(hosted) = &self.hosted {
                    hosted.cancel();
                }
            }
            #[cfg(feature = "workbench")]
            "confirm-delete" => {
                if let Some(hosted) = &self.hosted {
                    hosted.remove();
                }
            }
            "detail" => {
                self.outline = data(&action, "detail") == "outline";
                self.opened.clear();
                if let Some(reference) = self.active
                    && reference.step.is_some()
                {
                    self.opened.insert(reference.section);
                }
                self.write_link()?;
                self.draw()?;
            }
            "unfold" => {
                if let Ok(section) = data(&action, "section").parse() {
                    self.opened.insert(section);
                    self.draw()?;
                }
            }
            "layout" => {
                let compare = data(&action, "layout") == "compare";
                if present(&self.explained) && self.compare != compare {
                    self.compare = compare;
                    self.draw()?;
                    if compare && let Some(lean) = &self.lean {
                        lean.align_lean();
                    }
                }
            }
            "pane" => {
                self.pane_lean = data(&action, "pane") == "lean";
                self.draw()?;
            }
            "language" => {
                let language = if data(&action, "language") == "en" {
                    "en"
                } else {
                    "zh"
                };
                if language != self.language {
                    self.choose(self.target.clone(), language.into())?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn change(&mut self, event: Event) -> Result<(), JsValue> {
        let Some(target) = target(&event) else {
            return Ok(());
        };
        if target.id() == "explain-target-select"
            && let Ok(select) = target.clone().dyn_into::<HtmlSelectElement>()
        {
            self.choose(select.value(), self.language.clone())?;
        } else if target.id() == "explain-sync"
            && let Ok(input) = target.dyn_into::<HtmlInputElement>()
        {
            self.sync = input.checked();
            if let Some(lean) = &self.lean {
                lean.set_scroll_sync(self.sync);
            }
            self.draw()?;
        }
        Ok(())
    }

    #[cfg(feature = "workbench")]
    fn submit(&mut self, event: Event) -> Result<(), JsValue> {
        event.prevent_default();
        if let Some(hosted) = &self.hosted {
            let key = target(&event)
                .and_then(|target| target.dyn_into::<HtmlFormElement>().ok())
                .and_then(|form| form.query_selector("[name=apiKey]").ok().flatten())
                .and_then(|input| input.dyn_into::<HtmlInputElement>().ok())
                .map(|input| input.value())
                .unwrap_or_default();
            hosted.generate(key.trim().into());
        }
        Ok(())
    }
}
