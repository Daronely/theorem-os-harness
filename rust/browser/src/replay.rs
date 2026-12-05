use crate::browser::{Listener, animate};
use js_sys::{Array, Function};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Animation, Document, Element, Event, EventTarget, FocusOptions, HtmlButtonElement, HtmlElement,
    IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit, KeyboardEvent,
    MediaQueryList, PageTransitionEvent, Performance, ResizeObserver, Window,
};

const DURATIONS: [f64; 4] = [3200.0, 4400.0, 3600.0, 4000.0];

struct Stage {
    name: String,
    label: String,
    tab: HtmlButtonElement,
    panel: HtmlElement,
}

#[derive(Clone, Copy)]
struct Playback {
    index: usize,
    started: bool,
    complete: bool,
    started_at: Option<f64>,
    elapsed: f64,
}

struct Replay {
    window: Window,
    document: Document,
    time: Performance,
    reduced_motion: MediaQueryList,
    english: bool,
    root: HtmlElement,
    tabs: HtmlElement,
    indicator: HtmlElement,
    indicator_position: Cell<Option<[i32; 4]>>,
    stages: Vec<Stage>,
    controls: HtmlElement,
    play: HtmlButtonElement,
    prev: HtmlButtonElement,
    next: HtmlButtonElement,
    restart: HtmlButtonElement,
    step_number: Element,
    step_label: Element,
    status: Element,
    progress: Element,
    fill: HtmlElement,
    playback: Cell<Playback>,
    frame: Cell<Option<i32>>,
    tick: Closure<dyn FnMut(f64)>,
    panel_animation: RefCell<Option<Animation>>,
    listeners: RefCell<Vec<Listener>>,
    observers: RefCell<Option<Observers>>,
}

struct Observers {
    visibility: IntersectionObserver,
    resize: ResizeObserver,
    _on_visibility: Closure<dyn FnMut(Array)>,
    _on_resize: Closure<dyn FnMut()>,
}

impl Drop for Observers {
    fn drop(&mut self) {
        self.visibility.disconnect();
        self.resize.disconnect();
    }
}

fn required<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(&format!("Missing replay element {selector}")))?
        .dyn_into()
        .map_err(|_| JsValue::from_str(&format!("Invalid replay element {selector}")))
}

fn stages(root: &Element) -> Result<Vec<Stage>, JsValue> {
    let tabs = root.query_selector_all("[data-replay-stage]")?;
    if tabs.length() as usize != DURATIONS.len() {
        return Err(JsValue::from_str("Invalid replay stage count"));
    }
    (0..tabs.length())
        .map(|index| {
            let tab: HtmlButtonElement = tabs
                .item(index)
                .ok_or_else(|| JsValue::from_str("Missing replay tab"))?
                .dyn_into()?;
            let name = tab
                .get_attribute("data-replay-stage")
                .ok_or_else(|| JsValue::from_str("Missing replay stage name"))?;
            let label = required::<Element>(&tab, "span")?
                .text_content()
                .unwrap_or_default();
            let panel = required(root, &format!("#stage-{name}"))?;
            Ok(Stage {
                name,
                label,
                tab,
                panel,
            })
        })
        .collect()
}

impl Replay {
    fn text(&self, english: &'static str, chinese: &'static str) -> &'static str {
        if self.english { english } else { chinese }
    }

    fn update_controls(&self) {
        let state = self.playback.get();
        let playing = state.started_at.is_some();
        let stage = &self.stages[state.index];
        let (mode, status) = if playing {
            ("playing", self.text("Playing", "播放中"))
        } else if state.complete {
            ("complete", self.text("Replay finished", "回放结束"))
        } else {
            ("paused", self.text("Paused", "已暂停"))
        };
        let label = if playing {
            self.text("Pause replay", "暂停回放")
        } else if state.started {
            self.text("Resume replay", "继续播放")
        } else {
            self.text("Play the replay", "播放回放")
        };
        let pressed = if playing { "true" } else { "false" };
        let _ = self.root.set_attribute("data-replay-playing", pressed);
        let _ = self.root.set_attribute("data-replay-current", &stage.name);
        let _ = self.root.set_attribute("data-replay-state", mode);
        let _ = self.play.set_attribute("aria-label", label);
        let _ = self.play.set_attribute("aria-pressed", pressed);
        self.play.set_title(label);
        self.prev.set_disabled(state.index == 0);
        self.next.set_disabled(state.index + 1 == self.stages.len());
        let step = state.index + 1;
        let total = self.stages.len();
        self.step_number
            .set_text_content(Some(&format!("{step:02} / {total:02}")));
        self.step_label.set_text_content(Some(&stage.label));
        if self.status.text_content().as_deref() != Some(status) {
            self.status.set_text_content(Some(status));
        }
        let text = if self.english {
            format!("Step {step} of {total}: {}", stage.label)
        } else {
            format!("第 {step} 步，共 {total} 步：{}", stage.label)
        };
        let _ = self
            .progress
            .set_attribute("aria-valuenow", &step.to_string());
        let _ = self.progress.set_attribute("aria-valuetext", &text);
    }

    fn update_indicator(&self, animate: bool) {
        let tab = &self.stages[self.playback.get().index].tab;
        let width = tab.offset_width();
        let height = tab.offset_height();
        if width == 0 || height == 0 {
            return;
        }
        let [x, y, width, height] = [tab.offset_left(), tab.offset_top(), width, height];
        let next = [x, y, width, height];
        let previous = self.indicator_position.replace(Some(next));
        if animate && previous == Some(next) {
            return;
        }
        let animated = animate
            && previous.is_some()
            && !self.reduced_motion.matches()
            && !self.document.hidden();
        let style = self.indicator.style();
        let _ = style.set_property(
            "transition",
            if animated {
                "transform 360ms cubic-bezier(.165,.84,.44,1)"
            } else {
                "none"
            },
        );
        let _ = style.set_property(
            "transform",
            &format!("translate({x}px, {y}px) scale({width}, {height})"),
        );
        let _ = self.tabs.class_list().add_1("has-selection-indicator");
    }

    fn stop_animation(&self) {
        if let Some(animation) = self.panel_animation.borrow_mut().take() {
            animation.cancel();
        }
    }

    fn animate_panel(&self, panel: &HtmlElement) -> Result<(), JsValue> {
        self.stop_animation();
        if self.reduced_motion.matches() {
            return Ok(());
        }
        let animation = animate(
            panel,
            [(0.45, "translateY(6px)"), (1.0, "translateY(0px)")],
            280.0,
            0.0,
            "cubic-bezier(.215,.61,.355,1)",
            "none",
        )?;
        self.panel_animation.replace(Some(animation));
        Ok(())
    }

    fn render_stage(&self, animate: bool, focus: bool) {
        let current = self.playback.get().index;
        for (index, stage) in self.stages.iter().enumerate() {
            let selected = index == current;
            let _ = stage
                .tab
                .set_attribute("aria-selected", if selected { "true" } else { "false" });
            stage.tab.set_tab_index(if selected { 0 } else { -1 });
            let step = if selected {
                "current"
            } else if index < current {
                "complete"
            } else {
                "upcoming"
            };
            let _ = stage.tab.set_attribute("data-step-state", step);
            stage.panel.set_hidden(!selected);
        }
        self.update_indicator(animate);
        self.update_controls();
        let stage = &self.stages[current];
        if animate {
            let _ = self.animate_panel(&stage.panel);
        }
        if focus {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = stage.tab.focus_with_options(&options);
        }
    }

    fn update_fill(&self, step_fraction: f64) {
        let state = self.playback.get();
        let fraction = (state.index as f64 + step_fraction) / self.stages.len() as f64;
        let _ = self
            .fill
            .style()
            .set_property("transform", &format!("scaleX({fraction})"));
    }

    fn queue_frame(&self) {
        if self.frame.get().is_some() {
            return;
        }
        match self
            .window
            .request_animation_frame(self.tick.as_ref().unchecked_ref())
        {
            Ok(frame) => self.frame.set(Some(frame)),
            Err(_) => self.pause(),
        }
    }

    fn advance(&self, now: f64) {
        self.frame.set(None);
        let mut state = self.playback.get();
        let Some(started) = state.started_at else {
            return;
        };
        let fraction = (state.elapsed + (now - started).max(0.0)) / DURATIONS[state.index];
        if fraction >= 1.0 {
            if state.index + 1 == self.stages.len() {
                state.started_at = None;
                state.started = false;
                state.complete = true;
                self.playback.set(state);
                self.update_fill(1.0);
                self.update_controls();
                return;
            }
            state.index += 1;
            state.elapsed = 0.0;
            state.started_at = Some(now);
            self.playback.set(state);
            self.render_stage(true, false);
            self.update_fill(if self.reduced_motion.matches() {
                1.0
            } else {
                0.0
            });
        } else if !self.reduced_motion.matches() {
            self.update_fill(fraction);
        }
        self.queue_frame();
    }

    fn pause(&self) {
        let mut state = self.playback.get();
        if let Some(started) = state.started_at.take() {
            let duration = DURATIONS[state.index];
            state.elapsed = (state.elapsed + (self.time.now() - started).max(0.0)).min(duration);
            self.playback.set(state);
            if !self.reduced_motion.matches() {
                self.update_fill(state.elapsed / duration);
            }
        }
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
        self.update_controls();
    }

    fn play(&self, restart: bool) {
        let bounds = self.root.get_bounding_client_rect();
        let bottom = self
            .window
            .inner_height()
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0);
        if self.document.hidden()
            || bounds.width() == 0.0
            || bounds.height() == 0.0
            || bounds.bottom() <= 70.0
            || bounds.top() >= bottom
        {
            return;
        }
        let mut state = self.playback.get();
        let changed = (restart || !state.started) && state.index != 0;
        if restart || !state.started {
            state.index = 0;
            state.complete = false;
            state.elapsed = 0.0;
        }
        state.started = true;
        state.started_at = Some(self.time.now());
        self.playback.set(state);
        self.render_stage(changed, false);
        self.update_fill(if self.reduced_motion.matches() {
            1.0
        } else {
            state.elapsed / DURATIONS[state.index]
        });
        self.queue_frame();
    }

    fn select(&self, index: usize, focus: bool) {
        self.pause();
        let changed = self.playback.get().index != index;
        self.playback.set(Playback {
            index,
            started: false,
            complete: false,
            started_at: None,
            elapsed: 0.0,
        });
        self.render_stage(changed, focus);
        self.update_fill(1.0);
    }

    fn keydown(&self, event: Event) {
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let Some(target) = event.target() else { return };
        let Some(index) = self
            .stages
            .iter()
            .position(|stage| target == *stage.tab.unchecked_ref::<EventTarget>())
        else {
            return;
        };
        let total = self.stages.len();
        let next = match event.key().as_str() {
            "ArrowRight" | "ArrowDown" => (index + 1) % total,
            "ArrowLeft" | "ArrowUp" => (index + total - 1) % total,
            "Home" => 0,
            "End" => total - 1,
            _ => return,
        };
        event.prevent_default();
        self.select(next, true);
    }

    fn listen(
        self: &Rc<Self>,
        target: &EventTarget,
        event: &'static str,
        handler: impl Fn(&Replay, Event) + 'static,
    ) -> Result<(), JsValue> {
        let owner = Rc::downgrade(self);
        self.listeners
            .borrow_mut()
            .push(Listener::new(target.clone(), event, move |event| {
                if let Some(replay) = owner.upgrade() {
                    handler(&replay, event);
                }
            })?);
        Ok(())
    }

    fn install(self: &Rc<Self>) -> Result<(), JsValue> {
        for (index, stage) in self.stages.iter().enumerate() {
            self.listen(&stage.tab, "click", move |replay, _| {
                replay.select(index, false)
            })?;
        }
        self.listen(&self.tabs, "keydown", Self::keydown)?;
        self.listen(&self.play, "click", |replay, _| {
            if replay.playback.get().started_at.is_some() {
                replay.pause();
            } else {
                replay.play(false);
            }
        })?;
        self.listen(&self.prev, "click", |replay, _| {
            replay.select(replay.playback.get().index.saturating_sub(1), false)
        })?;
        self.listen(&self.next, "click", |replay, _| {
            replay.select(
                (replay.playback.get().index + 1).min(replay.stages.len() - 1),
                false,
            )
        })?;
        self.listen(&self.restart, "click", |replay, _| replay.play(true))?;
        self.listen(&self.document, "visibilitychange", |replay, _| {
            if replay.document.hidden() {
                replay.pause();
                replay.update_indicator(false);
            }
        })?;
        self.listen(&self.window, "pagehide", |replay, event| {
            replay.pause();
            if event
                .dyn_into::<PageTransitionEvent>()
                .is_ok_and(|event| event.persisted())
            {
                replay.update_indicator(false);
            } else {
                replay.observers.borrow_mut().take();
                replay.indicator.remove();
                let _ = replay.tabs.class_list().remove_1("has-selection-indicator");
            }
        })?;
        self.listen(&self.window, "pageshow", |replay, _| {
            replay.update_indicator(false)
        })?;
        self.listen(&self.reduced_motion, "change", |replay, _| {
            replay.pause();
            let mut state = replay.playback.get();
            state.elapsed = 0.0;
            replay.playback.set(state);
            replay.stop_animation();
            replay.update_fill(1.0);
            replay.update_indicator(false);
        })?;

        let owner = Rc::downgrade(self);
        let on_visibility = Closure::<dyn FnMut(Array)>::new(move |entries: Array| {
            if let (Some(replay), Ok(entry)) = (
                owner.upgrade(),
                entries.get(0).dyn_into::<IntersectionObserverEntry>(),
            ) && replay.playback.get().started_at.is_some()
                && (!entry.is_intersecting() || entry.intersection_rect().height() <= 0.0)
            {
                replay.pause();
            }
        });
        let options = IntersectionObserverInit::new();
        options.set_root_margin("-70px 0px 0px 0px");
        let visibility = IntersectionObserver::new_with_options(
            on_visibility.as_ref().unchecked_ref(),
            &options,
        )?;
        let owner = Rc::downgrade(self);
        let on_resize = Closure::<dyn FnMut()>::new(move || {
            if let Some(replay) = owner.upgrade() {
                replay.update_indicator(false);
            }
        });
        let resize = ResizeObserver::new(on_resize.as_ref().unchecked_ref())?;
        visibility.observe(&self.root);
        resize.observe(&self.tabs);
        for stage in &self.stages {
            resize.observe(&stage.tab);
        }
        self.observers.replace(Some(Observers {
            visibility,
            resize,
            _on_visibility: on_visibility,
            _on_resize: on_resize,
        }));

        if let Ok(fonts_ready) = self.document.fonts().ready() {
            let owner = Rc::downgrade(self);
            spawn_local(async move {
                if JsFuture::from(fonts_ready).await.is_ok()
                    && let Some(replay) = owner.upgrade()
                {
                    replay.update_indicator(false);
                }
            });
        }
        self.tabs.prepend_with_node_1(&self.indicator)?;
        self.controls.set_hidden(false);
        for stage in &self.stages {
            stage.tab.set_disabled(false);
        }
        self.render_stage(false, false);
        self.update_fill(1.0);
        Ok(())
    }
}

impl Drop for Replay {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
        self.stop_animation();
    }
}

#[wasm_bindgen]
pub fn mount_replay(english: bool) -> Result<Function, JsValue> {
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("Missing replay window"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("Missing replay document"))?;
    let time = window
        .performance()
        .ok_or_else(|| JsValue::from_str("Missing playback clock"))?;
    let reduced_motion = window
        .match_media("(prefers-reduced-motion: reduce)")?
        .ok_or_else(|| JsValue::from_str("Missing reduced motion media query"))?;
    let root: HtmlElement = document
        .query_selector(".replay-window")?
        .ok_or_else(|| JsValue::from_str("Missing proof replay"))?
        .dyn_into()?;
    let indicator: HtmlElement = document.create_element("span")?.dyn_into()?;
    indicator.set_class_name("selection-indicator");
    indicator.set_attribute("aria-hidden", "true")?;
    let stages = stages(&root)?;
    let tabs = required(&root, ".replay-tabs")?;
    let controls = required(&root, ".replay-playback")?;
    let play = required(&root, "#replay-play")?;
    let prev = required(&root, "#replay-prev")?;
    let next = required(&root, "#replay-next")?;
    let restart = required(&root, "#replay-restart")?;
    let step_number = required(&root, "#replay-step-number")?;
    let step_label = required(&root, "#replay-step-label")?;
    let status = required(&root, "#replay-status")?;
    let progress = required(&root, "#replay-progress")?;
    let fill = required(&root, ".replay-progress-fill")?;
    let replay = Rc::new_cyclic(|owner: &Weak<Replay>| {
        let owner = owner.clone();
        let tick = Closure::<dyn FnMut(f64)>::new(move |time| {
            if let Some(replay) = owner.upgrade() {
                replay.advance(time);
            }
        });
        Replay {
            window,
            document,
            time,
            reduced_motion,
            english,
            root,
            tabs,
            indicator,
            indicator_position: Cell::new(None),
            playback: Cell::new(Playback {
                index: stages.len() - 1,
                started: false,
                complete: false,
                started_at: None,
                elapsed: 0.0,
            }),
            stages,
            controls,
            play,
            prev,
            next,
            restart,
            step_number,
            step_label,
            status,
            progress,
            fill,
            frame: Cell::new(None),
            tick,
            panel_animation: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
            observers: RefCell::new(None),
        }
    });
    replay.install()?;
    Ok(Closure::<dyn FnMut()>::new(move || replay.pause())
        .into_js_value()
        .unchecked_into())
}
