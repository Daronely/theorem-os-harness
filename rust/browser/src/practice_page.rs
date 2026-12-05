mod model;
mod view;

use crate::{
    archive_chrome::render_archive_icons, archive_page::prose::Prose, browser::Listener,
    workbench_presentation::Locale,
};
use js_sys::{Array, Date};
use model::{Instruction, Plan, Recording, Route, STORAGE_KEY, State};
use std::{cell::RefCell, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Blob, BlobPropertyBag, Element, Event, HtmlAnchorElement, HtmlButtonElement, HtmlElement,
    HtmlInputElement, HtmlTextAreaElement, Url, Window,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Plan,
    Right,
    Left,
    Evidence,
}

impl Panel {
    fn id(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Right => "right",
            Self::Left => "left",
            Self::Evidence => "evidence",
        }
    }
}

struct Exercise {
    window: Window,
    root: Element,
    english: bool,
    recording: Recording,
    state: State,
    draft: Plan,
    instruction: Instruction,
    note: String,
    panel: Panel,
}

impl Exercise {
    fn t<'a>(&self, zh: &'a str, en: &'a str) -> &'a str {
        if self.english { en } else { zh }
    }

    fn find<T: JsCast>(&self, selector: &str) -> T {
        self.root
            .query_selector(selector)
            .expect("valid exercise selector")
            .expect("exercise element is mounted")
            .unchecked_into()
    }

    fn persist(&self) {
        let serialized = serde_json::to_string(&self.state).expect("exercise state contains JSON");
        let saved = self
            .window
            .local_storage()
            .ok()
            .flatten()
            .is_some_and(|storage| storage.set_item(STORAGE_KEY, &serialized).is_ok());
        self.find::<HtmlElement>("#practice-storage-error")
            .set_hidden(saved);
    }

    fn say(&self, message: &str) {
        self.find::<Element>(".practice-announcement")
            .set_text_content(Some(message));
    }

    fn refresh(&self, focus: bool) {
        let article = self.find::<Element>("[data-research-practice]");
        article
            .set_attribute("data-practice-revision", &self.state.revision.to_string())
            .expect("valid practice revision attribute");
        self.find::<Element>(".practice-roadmap")
            .set_inner_html(&self.roadmap());
        let content = self.find::<Element>(".practice-content");
        content
            .set_attribute("data-practice-panel", self.panel.id())
            .expect("valid practice panel attribute");
        content.set_inner_html(&self.panel_markup());
        if self.panel == Panel::Plan {
            self.find::<HtmlTextAreaElement>("#practice-plan-note")
                .set_value(&self.draft.note);
            self.refresh_plan_controls();
        } else if self.panel == Panel::Left && !self.state.repaired() {
            self.find::<HtmlTextAreaElement>("#practice-guidance-note")
                .set_value(&self.note);
        }
        let history = self.find::<Element>("#practice-history-record");
        let expanded = history
            .query_selector("details[open]")
            .ok()
            .flatten()
            .is_some();
        history.set_inner_html(&self.history());
        if expanded {
            if let Ok(Some(details)) = history.query_selector("details") {
                let _ = details.set_attribute("open", "");
            }
        }
        let _ = render_archive_icons();
        if focus {
            let _ = self.find::<HtmlElement>(".practice-content h2").focus();
        }
    }

    fn refresh_plan_controls(&self) {
        let dirty = self.state.is_dirty(&self.draft);
        self.find::<HtmlButtonElement>("[data-practice-save-plan]")
            .set_disabled(!dirty);
        self.find::<HtmlButtonElement>("[data-practice-approve]")
            .set_disabled(dirty || self.state.approved());
        self.find::<HtmlElement>("#practice-unsaved-plan")
            .set_hidden(!dirty);
    }

    fn navigate(&mut self, panel: Panel) {
        if self.panel != panel {
            self.panel = panel;
            self.refresh(true);
        }
    }

    fn click(&mut self, event: Event) {
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|element| element.closest("button").ok().flatten())
        else {
            return;
        };
        if let Some(node) = button.get_attribute("data-practice-node") {
            match node.as_str() {
                "plan" => self.navigate(Panel::Plan),
                "right" if self.state.approved() => self.navigate(Panel::Right),
                "left" if self.state.approved() => self.navigate(Panel::Left),
                "evidence" if self.state.repaired() => self.navigate(Panel::Evidence),
                _ => {}
            }
        } else if button.has_attribute("data-practice-approve")
            && !self.state.is_dirty(&self.draft)
            && !self.state.approved()
        {
            self.state.approve();
            self.persist();
            self.navigate(Panel::Right);
            let revision = self.state.revision;
            self.say(self.t(
                &format!("已批准计划 v{revision}。"),
                &format!("Plan v{revision} is approved."),
            ));
        } else if button.has_attribute("data-practice-next") && self.state.approved() {
            self.navigate(Panel::Left);
        } else if button.has_attribute("data-practice-open-evidence") && self.state.repaired() {
            self.navigate(Panel::Evidence);
        } else if button.has_attribute("data-practice-save-receipt")
            && self.state.saved_receipt.is_none()
        {
            self.state.save_receipt(now());
            self.persist();
            self.refresh(false);
            self.say(self.t(
                "回执引用已加入练习记录。",
                "The receipt references were added to the exercise record.",
            ));
        } else if button.has_attribute("data-practice-reset") {
            let focus = self.panel != Panel::Plan;
            self.state = State::default();
            self.draft = self.state.plan.clone();
            self.instruction = Instruction::default();
            self.note.clear();
            self.panel = Panel::Plan;
            self.persist();
            self.refresh(focus);
            self.say(self.t("练习已重置。", "The exercise has been reset."));
        } else if button.has_attribute("data-practice-download") {
            let message = if self.download().is_ok() {
                self.t(
                    "已准备练习记录下载。",
                    "The exercise record is ready to download.",
                )
            } else {
                self.t(
                    "无法下载练习记录。",
                    "Could not download the exercise record.",
                )
            };
            self.say(message);
        }
    }

    fn submit(&mut self, event: Event) {
        let Some(form) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
        else {
            return;
        };
        match form.id().as_str() {
            "practice-plan-form" => {
                event.prevent_default();
                if !self.state.is_dirty(&self.draft) {
                    return;
                }
                self.state.revise(&self.draft);
                self.draft = self.state.plan.clone();
                self.persist();
                self.refresh(false);
                let revision = self.state.revision;
                self.say(self.t(
                    &format!("计划已保存为 v{revision}，请核对后批准。"),
                    &format!("Plan v{revision} is saved. Review it before approving."),
                ));
            }
            "practice-guidance-form" => {
                event.prevent_default();
                if self.state.guide(self.instruction, &self.note, now()) {
                    self.note.clear();
                    self.persist();
                    self.refresh(false);
                    let message = match self.instruction {
                        Instruction::UseLemma => self.t(
                            "指导已采纳，路线已更新。",
                            "The guidance was accepted and the route changed.",
                        ),
                        Instruction::DropGoal => self.t(
                            "指导未采纳，请查看理由并重新选择。",
                            "The guidance was declined. Read the reason and choose again.",
                        ),
                    };
                    self.say(message);
                }
            }
            _ => {}
        }
    }

    fn input(&mut self, event: Event) {
        let Some(target) = event.target() else {
            return;
        };
        if let Some(field) = target.dyn_ref::<HtmlTextAreaElement>() {
            match field.id().as_str() {
                "practice-plan-note" => {
                    self.draft.note = field.value();
                    self.refresh_plan_controls();
                }
                "practice-guidance-note" => self.note = field.value(),
                _ => {}
            }
        } else if let Some(field) = target
            .dyn_ref::<HtmlInputElement>()
            .filter(|field| field.checked())
        {
            match field.name().as_str() {
                "practice-route" => {
                    self.draft.route = if field.value() == "split" {
                        Route::Split
                    } else {
                        Route::Direct
                    };
                    self.refresh_plan_controls();
                }
                "practice-guidance" => {
                    self.instruction = if field.value() == "drop-goal" {
                        Instruction::DropGoal
                    } else {
                        Instruction::UseLemma
                    };
                }
                _ => {}
            }
        }
    }

    fn download(&self) -> Result<(), JsValue> {
        let document = self.window.document().expect("exercise document");
        let link: HtmlAnchorElement = document.create_element("a")?.unchecked_into();
        let text = Array::of1(&self.recording.export(&self.state).into());
        let properties = BlobPropertyBag::new();
        properties.set_type("application/json");
        let blob = Blob::new_with_str_sequence_and_options(&text, &properties)?;
        let url = Url::create_object_url_with_blob(&blob)?;
        link.set_href(&url);
        link.set_download("theoremos-practice.json");
        link.click();
        let revoke = Closure::once_into_js(move || {
            let _ = Url::revoke_object_url(&url);
        });
        self.window
            .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 1000)?;
        Ok(())
    }
}

fn now() -> String {
    Date::new_0().to_iso_string().into()
}

#[wasm_bindgen]
pub struct PracticePage {
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
pub fn mount_practice_page() -> Result<PracticePage, JsValue> {
    let window = web_sys::window().ok_or("Missing window")?;
    let document = window.document().ok_or("Missing document")?;
    let root = document
        .get_element_by_id("practice-root")
        .ok_or("Missing exercise root")?;
    let url = Url::new(&window.location().href()?)?;
    let english = Locale::detect(&window, &url.search_params()) == Locale::English;
    let prose = Prose::workbench(window.clone(), document.clone())?;
    let recording = Recording::load().map_err(|error| JsValue::from_str(&error.to_string()))?;
    let stored = window
        .local_storage()
        .ok()
        .flatten()
        .and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten());
    let state = State::restore(stored.as_deref());
    let panel = if state.saved_receipt.is_some() {
        Panel::Evidence
    } else if state.approved() {
        Panel::Left
    } else {
        Panel::Plan
    };
    let exercise = Exercise {
        window,
        root: root.clone(),
        english,
        recording,
        draft: state.plan.clone(),
        state,
        instruction: Instruction::default(),
        note: String::new(),
        panel,
    };
    exercise.mount_shell(&document);
    exercise.persist();
    exercise.refresh(false);
    prose.render_inline(&root, "[data-practice-math]")?;
    let exercise = Rc::new(RefCell::new(exercise));
    let listeners = [
        ("click", Exercise::click as fn(&mut Exercise, Event)),
        ("submit", Exercise::submit),
        ("input", Exercise::input),
    ]
    .into_iter()
    .map(|(name, method)| {
        let exercise = Rc::clone(&exercise);
        Listener::new(root.clone().into(), name, move |event| {
            method(&mut exercise.borrow_mut(), event);
        })
    })
    .collect::<Result<Vec<_>, _>>()?;
    Ok(PracticePage {
        _listeners: listeners,
    })
}
