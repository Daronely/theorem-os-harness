use crate::browser::Listener;
use js_sys::{Array, Reflect};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{
    Document, Element, EventTarget, FocusOptions, HtmlButtonElement, HtmlElement,
    IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, MediaQueryList,
    ResizeObserver, ResizeObserverEntry, Window,
};

fn required<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(&format!("Missing preview element {selector}")))?
        .dyn_into()
        .map_err(|_| JsValue::from_str(&format!("Invalid preview element {selector}")))
}

#[derive(Clone, Copy)]
enum DecisionState {
    Review,
    Revise,
    Confirm,
}

impl DecisionState {
    fn text(self, english: bool) -> (&'static str, &'static str) {
        match (self, english) {
            (Self::Review, true) => (
                "Waiting for your confirmation",
                "The two goals are still under review. The proof stage is locked.",
            ),
            (Self::Revise, true) => (
                "Statement review continues",
                "Revise the question, then review it again. The proof stage stays locked until you confirm.",
            ),
            (Self::Confirm, true) => (
                "The proof stage is unlocked",
                "Both goals are confirmed. You can now explore this problem’s recorded proof replay.",
            ),
            (Self::Review, false) => ("等待你的确认", "两个目标尚未确认，证明阶段还未开放。"),
            (Self::Revise, false) => (
                "继续审核陈述",
                "先修改原题，再重新核对。确认前，证明阶段保持关闭。",
            ),
            (Self::Confirm, false) => (
                "证明阶段已开放",
                "两个目标已确认。现在可以查看这道题已有的证明回放。",
            ),
        }
    }
}

struct Decision {
    root: Element,
    english: bool,
    confirm: HtmlButtonElement,
    revise: HtmlButtonElement,
    reset: HtmlButtonElement,
    status: Element,
    description: Element,
    continue_link: HtmlElement,
    locked: HtmlElement,
}

impl Decision {
    fn mount(root: Element, english: bool) -> Result<Vec<Listener>, JsValue> {
        let controls: HtmlElement = required(&root, "[data-decision-controls]")?;
        let feedback: HtmlElement = required(&root, "[data-decision-feedback]")?;
        let next: HtmlElement = required(&root, "[data-decision-next]")?;
        let decision = Rc::new(Self {
            confirm: required(&root, r#"[data-decision="confirm"]"#)?,
            revise: required(&root, r#"[data-decision="revise"]"#)?,
            reset: required(&root, r#"[data-decision="reset"]"#)?,
            status: required(&root, "[data-decision-status]")?,
            description: required(&root, "[data-decision-description]")?,
            continue_link: required(&root, "[data-decision-continue]")?,
            locked: required(&root, "[data-decision-locked]")?,
            english,
            root,
        });
        let listeners = [
            (decision.confirm.clone(), DecisionState::Confirm),
            (decision.revise.clone(), DecisionState::Revise),
            (decision.reset.clone(), DecisionState::Review),
        ]
        .into_iter()
        .map(|(button, state)| {
            let decision = Rc::clone(&decision);
            Listener::new(button.into(), "click", move |_| {
                decision.render(state);
                if matches!(state, DecisionState::Review) {
                    let options = FocusOptions::new();
                    options.set_prevent_scroll(true);
                    let _ = decision.confirm.focus_with_options(&options);
                }
            })
        })
        .collect::<Result<_, _>>()?;
        controls.set_hidden(false);
        feedback.set_hidden(false);
        next.set_hidden(false);
        decision.render(DecisionState::Review);
        Ok(listeners)
    }

    fn render(&self, state: DecisionState) {
        let state_name = match state {
            DecisionState::Review => "review",
            DecisionState::Revise => "revise",
            DecisionState::Confirm => "confirm",
        };
        let confirmed = matches!(state, DecisionState::Confirm);
        let revised = matches!(state, DecisionState::Revise);
        let _ = self.root.set_attribute("data-decision-state", state_name);
        let (title, description) = state.text(self.english);
        self.status.set_text_content(Some(title));
        self.description.set_text_content(Some(description));
        let _ = self
            .confirm
            .set_attribute("aria-pressed", if confirmed { "true" } else { "false" });
        let _ = self
            .revise
            .set_attribute("aria-pressed", if revised { "true" } else { "false" });
        self.continue_link.set_hidden(!confirmed);
        self.locked.set_hidden(confirmed);
        self.reset
            .set_hidden(matches!(state, DecisionState::Review));
    }
}

const STAGE_WIDTH: f64 = 1120.0;
const STEP_DELAYS: [i32; 6] = [900, 1100, 1200, 1400, 1200, 1300];

fn elements(root: &Element, selector: &str) -> Result<Vec<HtmlElement>, JsValue> {
    let elements = root.query_selector_all(selector)?;
    (0..elements.length())
        .map(|index| {
            elements
                .item(index)
                .ok_or_else(|| {
                    JsValue::from_str(&format!("Missing proof stage element {selector}"))
                })?
                .dyn_into()
                .map_err(|_| JsValue::from_str(&format!("Invalid proof stage element {selector}")))
        })
        .collect()
}

fn step_attribute(element: &Element, name: &str, default: usize) -> usize {
    element
        .get_attribute(name)
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

struct RoadmapNode {
    element: HtmlElement,
    start: usize,
    fail: usize,
    done: usize,
}

impl RoadmapNode {
    fn new(element: HtmlElement) -> Self {
        let step = step_attribute(&element, "data-step", 0);
        Self {
            start: step_attribute(&element, "data-start", step),
            fail: step_attribute(&element, "data-fail", 0),
            done: step_attribute(&element, "data-done", step),
            element,
        }
    }

    fn paint(&self, step: usize) -> bool {
        // Keep the failure visible through the repair, until the node passes.
        let status = if step >= self.done {
            "done"
        } else if self.fail > 0 && step >= self.fail {
            "failed"
        } else if step >= self.start {
            "running"
        } else {
            "waiting"
        };
        let _ = self.element.set_attribute("data-state", status);
        status == "done"
    }
}

struct ProofStage {
    stage: HtmlElement,
    document: Document,
    window: Window,
    reduced_motion: MediaQueryList,
    revealed: Vec<(HtmlElement, usize)>,
    nodes: Vec<RoadmapNode>,
    tab_count: Option<Element>,
    painted_step: Cell<usize>,
    visible: Cell<bool>,
    timer: Cell<Option<i32>>,
    tick: Closure<dyn FnMut()>,
    listeners: RefCell<Vec<Listener>>,
    observers: RefCell<Observers>,
}

#[derive(Default)]
struct Observers {
    resize: Option<(ResizeObserver, Closure<dyn FnMut(Array)>)>,
    viewport: Option<(IntersectionObserver, Closure<dyn FnMut(Array)>)>,
}

impl Drop for Observers {
    fn drop(&mut self) {
        if let Some((observer, _)) = self.resize.as_ref() {
            observer.disconnect();
        }
        if let Some((observer, _)) = self.viewport.as_ref() {
            observer.disconnect();
        }
    }
}

impl ProofStage {
    fn mount(
        stage: HtmlElement,
        document: &Document,
        window: &Window,
        reduced_motion: &MediaQueryList,
    ) -> Result<Option<Rc<Self>>, JsValue> {
        let Some(canvas) = stage.query_selector(".proof-stage-canvas")? else {
            return Ok(None);
        };
        let revealed = elements(&canvas, "[data-step]")?
            .into_iter()
            .map(|element| {
                let step = step_attribute(&element, "data-step", 0);
                (element, step)
            })
            .collect();
        let nodes = elements(&canvas, ".proof-node")?
            .into_iter()
            .map(RoadmapNode::new)
            .collect();
        let tab_count = canvas.query_selector("[data-tab-count]")?;
        let view = Rc::new_cyclic(|weak: &Weak<Self>| {
            let view = weak.clone();
            let tick = Closure::new(move || {
                if let Some(view) = view.upgrade() {
                    view.tick();
                }
            });
            Self {
                stage,
                document: document.clone(),
                window: window.clone(),
                reduced_motion: reduced_motion.clone(),
                revealed,
                nodes,
                tab_count,
                painted_step: Cell::new(0),
                visible: Cell::new(false),
                timer: Cell::new(None),
                tick,
                listeners: RefCell::new(Vec::new()),
                observers: RefCell::new(Observers::default()),
            }
        });
        view.set_scale(view.stage.get_bounding_client_rect().width());
        view.observe()?;
        let motion = Rc::downgrade(&view);
        view.listeners.borrow_mut().push(Listener::new(
            reduced_motion.clone().into(),
            "change",
            move |_| {
                if let Some(view) = motion.upgrade() {
                    if !view.reduced_motion.matches() {
                        view.painted_step.set(0);
                    }
                    view.sync();
                }
            },
        )?);
        view.listen(document.clone().into(), "visibilitychange", Self::sync)?;
        view.sync();
        Ok(Some(view))
    }

    fn listen(
        self: &Rc<Self>,
        target: EventTarget,
        event: &'static str,
        action: fn(&Self),
    ) -> Result<(), JsValue> {
        let view = Rc::downgrade(self);
        let listener = Listener::new(target, event, move |_| {
            if let Some(view) = view.upgrade() {
                action(&view);
            }
        })?;
        self.listeners.borrow_mut().push(listener);
        Ok(())
    }

    fn observe(self: &Rc<Self>) -> Result<(), JsValue> {
        if Reflect::get(&self.window, &"ResizeObserver".into())?.is_function() {
            let view = Rc::downgrade(self);
            let callback = Closure::new(move |entries: Array| {
                if let Some(view) = view.upgrade() {
                    for entry in entries
                        .iter()
                        .filter_map(|item| item.dyn_into::<ResizeObserverEntry>().ok())
                    {
                        view.set_scale(entry.content_rect().width());
                    }
                }
            });
            let observer = ResizeObserver::new(callback.as_ref().unchecked_ref())?;
            observer.observe(&self.stage);
            self.observers.borrow_mut().resize = Some((observer, callback));
        } else {
            self.listen(self.window.clone().into(), "resize", |view| {
                view.set_scale(view.stage.get_bounding_client_rect().width());
            })?;
        }
        if Reflect::has(&self.window, &"IntersectionObserver".into())? {
            let view = Rc::downgrade(self);
            let callback = Closure::new(move |entries: Array| {
                let Some(view) = view.upgrade() else {
                    return;
                };
                let Ok(entry) = entries.get(0).dyn_into::<IntersectionObserverEntry>() else {
                    return;
                };
                let visible = entry.is_intersecting() && entry.intersection_ratio() >= 0.25;
                if view.visible.replace(visible) != visible {
                    view.sync();
                }
            });
            let options = IntersectionObserverInit::new();
            options.set_threshold(&JsValue::from_f64(0.25));
            let observer = IntersectionObserver::new_with_options(
                callback.as_ref().unchecked_ref(),
                &options,
            )?;
            observer.observe(&self.stage);
            self.observers.borrow_mut().viewport = Some((observer, callback));
        } else {
            self.visible.set(true);
        }
        Ok(())
    }

    fn set_scale(&self, width: f64) {
        let _ = self
            .stage
            .style()
            .set_property("--stage-scale", &(width / STAGE_WIDTH).to_string());
    }

    fn paint(&self, step: usize) {
        let _ = self.stage.set_attribute("data-step", &step.to_string());
        for (item, reveal_step) in &self.revealed {
            item.set_hidden(*reveal_step > step);
        }
        let mut finished = 0;
        for node in &self.nodes {
            if node.paint(step) {
                finished += 1;
            }
        }
        if let Some(tab_count) = &self.tab_count {
            tab_count.set_text_content(Some(&format!("{finished}/{}", self.nodes.len())));
        }
    }

    fn cancel_timer(&self) {
        if let Some(timer) = self.timer.take() {
            self.window.clear_timeout_with_handle(timer);
        }
    }

    fn schedule(&self) {
        if let Some(delay) = STEP_DELAYS.get(self.painted_step.get())
            && let Ok(timer) = self
                .window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    self.tick.as_ref().unchecked_ref(),
                    *delay,
                )
        {
            self.timer.set(Some(timer));
        }
    }

    fn tick(&self) {
        self.timer.set(None);
        let step = self.painted_step.get() + 1;
        self.painted_step.set(step);
        self.paint(step);
        self.schedule();
    }

    fn sync(&self) {
        self.cancel_timer();
        if self.reduced_motion.matches() {
            let _ = self.stage.class_list().remove_1("is-prepared");
            self.painted_step.set(STEP_DELAYS.len());
            self.paint(STEP_DELAYS.len());
            return;
        }
        if self.painted_step.get() == 0 {
            let _ = self.stage.class_list().add_1("is-prepared");
            self.paint(0);
        }
        if self.visible.get() && !self.document.hidden() {
            self.schedule();
        }
    }
}

impl Drop for ProofStage {
    fn drop(&mut self) {
        self.cancel_timer();
    }
}

#[derive(Default)]
struct Previews {
    _decision: Vec<Listener>,
    _proof_stage: Option<Rc<ProofStage>>,
}

thread_local! {
    static PREVIEWS: RefCell<Previews> = RefCell::new(Previews::default());
}

pub(super) fn mount(
    document: &Document,
    window: &Window,
    reduced_motion: &MediaQueryList,
    english: bool,
) -> Result<(), JsValue> {
    let decision = match document.query_selector("[data-human-decision]")? {
        Some(element) => Decision::mount(element, english)?,
        None => Vec::new(),
    };
    let proof_stage = match document.query_selector("[data-proof-stage]")? {
        Some(stage) => ProofStage::mount(stage.dyn_into()?, document, window, reduced_motion)?,
        None => None,
    };
    PREVIEWS.replace(Previews {
        _decision: decision,
        _proof_stage: proof_stage,
    });
    Ok(())
}
