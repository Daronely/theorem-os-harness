use crate::browser::Listener;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Document, DomRect, Element, Event, EventTarget, FocusOptions, HtmlButtonElement, HtmlElement,
    KeyboardEvent, MediaQueryList, PageTransitionEvent, ResizeObserver, ScrollBehavior,
    ScrollIntoViewOptions, ScrollLogicalPosition, Window,
};

const MODULE_IDS: [&str; 5] = ["m1", "m2", "m3", "m4", "m5"];

// Each module supplies the five panel fields followed by its graph route announcement.
const CHINESE: [[&str; 6]; 5] = [
    [
        "M1 · 证明构造接口",
        "构造与修复候选",
        "调用模型会话，在隔离工作区中构造和修复 Lean 候选。研究你的生成方式、提示和修复策略。",
        "题目 · 上下文 · 操作 · 模型会话",
        "候选记录 · 工作区中的证明",
        "M1 → M2 · 候选证明交给 Lean 检查。",
    ],
    [
        "M2 · 检查反馈接口",
        "整理 Lean 诊断",
        "检查候选与辅助证明，把 Lean 诊断交还研究过程。局部检查之后，集成结果仍需接受完整原题的独立验收。",
        "固定题目 · 候选源码 · 检查环境",
        "绑定源码摘要的检查与诊断",
        "M2 → M3 · 诊断反馈用于下一轮决策，集成结果交给 S3 独立验收。",
    ],
    [
        "M3 · 搜索接口",
        "选择下一步任务",
        "选择就绪任务，决定继续、重试或停止，结合路线与共享预算安排尝试。",
        "研究状态 · 候选操作 · 共享预算",
        "下一步操作 · 有序就绪任务",
        "M3 → M4 · 根据就绪任务，整理下一步所需的上下文。",
    ],
    [
        "M4 · 上下文接口",
        "选择研究上下文",
        "从题目、已有成果与失败记录中整理上下文。比较信息选择、上下文压缩和检索策略。",
        "题目 · 当前任务 · 可见证据",
        "带来源身份的上下文包",
        "M4 → M1 · 将带来源的上下文交给证明构造。",
    ],
    [
        "M5 · 协作复用接口",
        "分工与复用证明",
        "组织隔离工作区、任务分配与独立审阅。比较单 Agent、独立并行与任务协作的研究方法。",
        "就绪任务 · Worker · 路线约束",
        "工作区配置 · 任务与审阅分配",
        "M5 · 为研究循环分配任务、隔离工作区与独立审阅。",
    ],
];

const ENGLISH: [[&str; 6]; 5] = [
    [
        "M1 · Proof construction",
        "Build and repair candidates",
        "Calls a model session to build and repair Lean candidates in an isolated workspace. Study your generation method, prompts and repair strategy.",
        "Statement · context · operation · model session",
        "Candidate record · proof in the workspace",
        "M1 → M2 · Lean checks the candidate proof.",
    ],
    [
        "M2 · Check feedback",
        "Inspect Lean diagnostics",
        "Checks candidates and helper proofs and returns Lean diagnostics to the research process. After local checks, the integrated result still has to pass independent verification of the full original statement.",
        "Fixed statement · candidate source · check environment",
        "Checks and diagnostics bound to a source digest",
        "M2 → M3 · Diagnostics guide the next decision. The integrated proof goes to S3.",
    ],
    [
        "M3 · Search",
        "Choose the next task",
        "Select ready tasks and decide whether to continue, retry or stop within route constraints and a shared budget.",
        "Research state · candidate operations · shared budget",
        "Next operation · ordered ready tasks",
        "M3 → M4 · Ready tasks guide the context selection.",
    ],
    [
        "M4 · Context",
        "Select the research context",
        "Assembles context from the statement, earlier results and failure records. Compare information selection, context compression and retrieval strategies.",
        "Statement · current task · visible evidence",
        "Context bundle with source identities",
        "M4 → M1 · Context with source identities informs proof construction.",
    ],
    [
        "M5 · Collaboration and reuse",
        "Assign tasks and review results",
        "Organizes isolated workspaces, task assignment and independent review. Compare single-agent, independent parallel and task-collaboration methods.",
        "Ready tasks · workers · route constraints",
        "Workspace configuration · task and review assignment",
        "M5 · Assign tasks, isolated workspaces and independent review across the research loop.",
    ],
];

thread_local! {
    static MOUNTED: RefCell<Option<Rc<Components>>> = const { RefCell::new(None) };
}

struct Control {
    module: usize,
    button: HtmlButtonElement,
}

struct Edge {
    from: String,
    to: String,
    source: Element,
    target: Element,
    path: Element,
}

struct Bounds {
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
    x: f64,
    y: f64,
}

impl Bounds {
    fn relative_to(node: &Element, canvas: &DomRect) -> Self {
        let rect = node.get_bounding_client_rect();
        let left = rect.left() - canvas.left();
        let top = rect.top() - canvas.top();
        Self {
            left,
            right: left + rect.width(),
            top,
            bottom: top + rect.height(),
            x: left + rect.width() / 2.0,
            y: top + rect.height() / 2.0,
        }
    }
}

#[derive(Clone, Copy)]
struct IndicatorMotion {
    from: [f64; 4],
    to: [f64; 4],
    start: f64,
}

struct Components {
    document: Document,
    window: Window,
    reduced_motion: MediaQueryList,
    grid: MediaQueryList,
    copy: &'static [[&'static str; 6]; 5],
    tabs: Vec<Control>,
    tab_list: HtmlElement,
    graph: Element,
    graph_nodes: Vec<Control>,
    canvas: Element,
    svg: Element,
    edges: Vec<Edge>,
    panel: Element,
    details: HtmlElement,
    fields: [Element; 6],
    indicator: HtmlElement,
    selected: Cell<usize>,
    indicator_position: Cell<Option<[f64; 4]>>,
    indicator_motion: Cell<Option<IndicatorMotion>>,
    details_start: Cell<Option<f64>>,
    frame_id: Cell<Option<i32>>,
    frame: Closure<dyn FnMut(f64)>,
    resize: RefCell<Option<(ResizeObserver, Closure<dyn FnMut()>)>>,
    listeners: RefCell<Vec<Listener>>,
}

fn required<T: JsCast>(document: &Document, selector: &str) -> Result<T, JsValue> {
    document
        .query_selector(selector)?
        .ok_or_else(|| JsValue::from_str(&format!("Missing landing page element: {selector}")))?
        .dyn_into()
        .map_err(|_| JsValue::from_str(&format!("Invalid landing page element: {selector}")))
}

fn elements(document: &Document, selector: &str) -> Result<Vec<Element>, JsValue> {
    let nodes = document.query_selector_all(selector)?;
    (0..nodes.length())
        .filter_map(|index| nodes.item(index))
        .map(JsCast::dyn_into::<Element>)
        .map(|element| element.map_err(Into::into))
        .collect()
}

fn controls(document: &Document, attribute: &str) -> Result<Vec<Control>, JsValue> {
    elements(document, &format!("[{attribute}]"))?
        .into_iter()
        .map(|element| {
            let id = element.get_attribute(attribute).unwrap_or_default();
            let module = MODULE_IDS
                .iter()
                .position(|expected| *expected == id)
                .ok_or_else(|| JsValue::from_str("Invalid module control"))?;
            Ok(Control {
                module,
                button: element.dyn_into()?,
            })
        })
        .collect()
}

fn collect_edges(document: &Document) -> Result<Vec<Edge>, JsValue> {
    let endpoint = |id: &str| {
        if id == "s3" {
            required(document, "[data-graph-terminal='s3']")
        } else {
            required(document, &format!("[data-graph-component='{id}']"))
        }
    };
    elements(document, "[data-graph-from]")?
        .into_iter()
        .map(|path| {
            let from = path.get_attribute("data-graph-from").unwrap_or_default();
            let to = path.get_attribute("data-graph-to").unwrap_or_default();
            let source = endpoint(&from)?;
            let target = endpoint(&to)?;
            Ok(Edge {
                from,
                to,
                source,
                target,
                path,
            })
        })
        .collect()
}

fn ease(elapsed: f64, duration: f64, power: i32) -> f64 {
    let progress = (elapsed / duration).clamp(0.0, 1.0);
    1.0 - (1.0 - progress).powi(power)
}

impl Components {
    fn now(&self) -> f64 {
        self.window.performance().map_or(0.0, |clock| clock.now())
    }

    fn listen(
        self: &Rc<Self>,
        target: &EventTarget,
        event: &'static str,
        handler: impl Fn(&Components, Event) + 'static,
    ) -> Result<(), JsValue> {
        let owner = Rc::downgrade(self);
        self.listeners
            .borrow_mut()
            .push(Listener::new(target.clone(), event, move |event| {
                if let Some(components) = owner.upgrade() {
                    handler(&components, event);
                }
            })?);
        Ok(())
    }

    fn orient(&self) {
        let orientation = if self.grid.matches() {
            "horizontal"
        } else {
            "vertical"
        };
        let _ = self.tab_list.set_attribute("aria-orientation", orientation);
    }

    fn select(&self, module: usize) {
        let id = MODULE_IDS[module];
        let changed = self.selected.replace(module) != module;
        let _ = self
            .panel
            .set_attribute("aria-labelledby", &format!("tab-{id}"));
        for (field, text) in self.fields.iter().zip(self.copy[module]) {
            field.set_text_content(Some(text));
        }
        for tab in &self.tabs {
            let selected = tab.module == module;
            let _ = tab
                .button
                .set_attribute("aria-selected", if selected { "true" } else { "false" });
            tab.button.set_tab_index(if selected { 0 } else { -1 });
        }
        for node in &self.graph_nodes {
            let _ = node.button.set_attribute(
                "aria-pressed",
                if node.module == module {
                    "true"
                } else {
                    "false"
                },
            );
        }
        for edge in &self.edges {
            let active = edge.from == id || edge.to == id;
            let _ = edge
                .path
                .set_attribute("data-active", if active { "true" } else { "false" });
            let _ = edge.path.set_attribute(
                "marker-end",
                if active {
                    "url(#module-graph-arrow-active)"
                } else {
                    "url(#module-graph-arrow)"
                },
            );
        }
        self.update_indicator(changed);
        if changed && !self.reduced_motion.matches() {
            self.details_start.set(Some(self.now()));
            self.draw_details(0.0);
            self.queue_frame();
        }
    }

    fn draw_graph(&self) {
        let canvas = self.canvas.get_bounding_client_rect();
        if canvas.width() == 0.0 || canvas.height() == 0.0 {
            return;
        }
        let _ = self.svg.set_attribute(
            "viewBox",
            &format!("0 0 {} {}", canvas.width(), canvas.height()),
        );
        for edge in &self.edges {
            let source = Bounds::relative_to(&edge.source, &canvas);
            let target = Bounds::relative_to(&edge.target, &canvas);
            let path = match (edge.from.as_str(), edge.to.as_str()) {
                ("m5", _) => format!(
                    "M {} {} V {}",
                    target.x,
                    source.bottom + 7.0,
                    target.top - 9.0
                ),
                (_, "s3") => format!(
                    "M {} {} V {}",
                    source.x,
                    source.bottom + 7.0,
                    target.top - 9.0
                ),
                ("m3", "m4") | ("m1", "m2") => {
                    let (start, end) = if target.x > source.x {
                        (source.right + 7.0, target.left - 9.0)
                    } else {
                        (source.left - 7.0, target.right + 9.0)
                    };
                    format!("M {start} {} H {end}", source.y)
                }
                _ => {
                    let (start, end) = if target.y > source.y {
                        (source.bottom + 7.0, target.top - 9.0)
                    } else {
                        (source.top - 7.0, target.bottom + 9.0)
                    };
                    format!("M {} {start} V {end}", source.x)
                }
            };
            let _ = edge.path.set_attribute("d", &path);
        }
        let _ = self.svg.set_attribute("data-ready", "true");
    }

    fn update_indicator(&self, animate: bool) {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.module == self.selected.get())
        else {
            return;
        };
        let tab = &tab.button;
        let (width, height) = (tab.offset_width(), tab.offset_height());
        if width == 0 || height == 0 {
            return;
        }
        let target = [
            tab.offset_left() as f64,
            tab.offset_top() as f64,
            width as f64,
            height as f64,
        ];
        if let Some(from) = self.indicator_position.get()
            && animate
            && !self.reduced_motion.matches()
            && !self.document.hidden()
        {
            self.indicator_motion.set(Some(IndicatorMotion {
                from,
                to: target,
                start: self.now(),
            }));
            self.queue_frame();
        } else {
            self.indicator_motion.set(None);
            self.draw_indicator(target);
        }
        let _ = self.tab_list.class_list().add_1("has-selection-indicator");
    }

    fn draw_indicator(&self, position: [f64; 4]) {
        let [x, y, width, height] = position;
        let transform = format!("translate({x}px, {y}px) scale({width}, {height})");
        let _ = self.indicator.style().set_property("transform", &transform);
        self.indicator_position.set(Some(position));
    }

    fn draw_details(&self, progress: f64) {
        let style = self.details.style();
        let _ = style.set_property(
            "transform",
            &format!("translateY({}px)", 7.0 * (1.0 - progress)),
        );
        let _ = style.set_property("opacity", &(0.45 + progress * 0.55).to_string());
    }

    fn stop_details(&self) {
        if self.details_start.take().is_some() {
            let style = self.details.style();
            let _ = style.remove_property("opacity");
            let _ = style.remove_property("transform");
        }
    }

    fn queue_frame(&self) {
        if self.frame_id.get().is_none()
            && let Ok(id) = self
                .window
                .request_animation_frame(self.frame.as_ref().unchecked_ref())
        {
            self.frame_id.set(Some(id));
        }
    }

    fn animate(&self, time: f64) {
        self.frame_id.set(None);
        if let Some(start) = self.details_start.get() {
            if time - start >= 280.0 {
                self.stop_details();
            } else {
                self.draw_details(ease(time - start, 280.0, 3));
            }
        }
        if let Some(motion) = self.indicator_motion.get() {
            if time - motion.start >= 360.0 {
                self.indicator_motion.set(None);
                self.draw_indicator(motion.to);
            } else {
                let progress = ease(time - motion.start, 360.0, 4);
                self.draw_indicator(std::array::from_fn(|axis| {
                    motion.from[axis] + (motion.to[axis] - motion.from[axis]) * progress
                }));
            }
        }
        if self.details_start.get().is_some() || self.indicator_motion.get().is_some() {
            self.queue_frame();
        }
    }

    fn navigate(&self, event: Event, graph: bool) {
        let controls = if graph { &self.graph_nodes } else { &self.tabs };
        let Ok(event) = event.dyn_into::<KeyboardEvent>() else {
            return;
        };
        let Some(target) = event.target() else { return };
        let Some(index) = controls
            .iter()
            .position(|control| target == *control.button.unchecked_ref::<EventTarget>())
        else {
            return;
        };
        let len = controls.len();
        let next = match event.key().as_str() {
            "ArrowRight" | "ArrowDown" => (index + 1) % len,
            "ArrowLeft" | "ArrowUp" => (index + len - 1) % len,
            "Home" => 0,
            "End" => len - 1,
            _ => return,
        };
        event.prevent_default();
        let control = &controls[next];
        self.select(control.module);
        if graph {
            let focus = FocusOptions::new();
            focus.set_prevent_scroll(true);
            let _ = control.button.focus_with_options(&focus);
            let scroll = ScrollIntoViewOptions::new();
            scroll.set_block(ScrollLogicalPosition::Nearest);
            scroll.set_inline(ScrollLogicalPosition::Nearest);
            scroll.set_behavior(ScrollBehavior::Instant);
            control
                .button
                .scroll_into_view_with_scroll_into_view_options(&scroll);
        } else {
            let _ = control.button.focus();
        }
    }

    fn refresh_layout(&self) {
        self.update_indicator(false);
        self.draw_graph();
    }

    fn install(self: &Rc<Self>) -> Result<(), JsValue> {
        for control in self.tabs.iter().chain(&self.graph_nodes) {
            let module = control.module;
            self.listen(&control.button, "click", move |state, _| {
                state.select(module)
            })?;
        }
        self.listen(&self.tab_list, "keydown", |state, event| {
            state.navigate(event, false)
        })?;
        self.listen(&self.graph, "keydown", |state, event| {
            state.navigate(event, true)
        })?;
        self.listen(&self.grid, "change", |state, _| state.orient())?;
        self.listen(&self.reduced_motion, "change", |state, _| {
            state.stop_details();
            state.update_indicator(false);
        })?;
        self.listen(&self.document, "visibilitychange", |state, _| {
            if state.document.hidden() {
                state.update_indicator(false);
            }
        })?;
        self.listen(&self.window, "pagehide", |state, event| {
            if event
                .dyn_into::<PageTransitionEvent>()
                .is_ok_and(|event| event.persisted())
            {
                state.update_indicator(false);
            } else {
                MOUNTED.with(|mounted| mounted.borrow_mut().take());
            }
        })?;
        self.listen(&self.window, "pageshow", |state, _| state.refresh_layout())?;

        let owner = Rc::downgrade(self);
        let on_resize = Closure::<dyn FnMut()>::new(move || {
            if let Some(state) = owner.upgrade() {
                state.refresh_layout();
            }
        });
        let observer = ResizeObserver::new(on_resize.as_ref().unchecked_ref())?;
        observer.observe(&self.canvas);
        observer.observe(&self.tab_list);
        for control in &self.tabs {
            observer.observe(&control.button);
        }
        self.resize.replace(Some((observer, on_resize)));
        if let Ok(ready) = self.document.fonts().ready() {
            let owner = Rc::downgrade(self);
            spawn_local(async move {
                if JsFuture::from(ready).await.is_ok()
                    && let Some(state) = owner.upgrade()
                {
                    state.refresh_layout();
                }
            });
        }

        self.tab_list.prepend_with_node_1(&self.indicator)?;
        for node in &self.graph_nodes {
            node.button.set_disabled(false);
        }
        self.orient();
        self.select(self.selected.get());
        self.draw_graph();
        Ok(())
    }
}

impl Drop for Components {
    fn drop(&mut self) {
        if let Some(id) = self.frame_id.take() {
            let _ = self.window.cancel_animation_frame(id);
        }
        if let Some((observer, _)) = self.resize.get_mut().take() {
            observer.disconnect();
        }
        self.indicator.remove();
        self.stop_details();
        let _ = self
            .tab_list
            .class_list()
            .remove_1("has-selection-indicator");
    }
}

pub(super) fn mount(
    document: &Document,
    window: &Window,
    reduced_motion: &MediaQueryList,
    english: bool,
) -> Result<(), JsValue> {
    if MOUNTED.with(|mounted| mounted.borrow().is_some()) {
        return Ok(());
    }
    let indicator: HtmlElement = document.create_element("span")?.dyn_into()?;
    indicator.set_class_name("selection-indicator");
    indicator.set_attribute("aria-hidden", "true")?;
    let grid = window
        .match_media("(max-width: 900px)")?
        .ok_or_else(|| JsValue::from_str("Missing component grid media query"))?;
    let tabs = controls(document, "data-component")?;
    let graph_nodes = controls(document, "data-graph-component")?;
    let edges = collect_edges(document)?;
    let tab_list = required(document, ".component-tabs")?;
    let graph = required(document, ".module-graph")?;
    let canvas = required(document, ".module-graph-canvas")?;
    let svg = required(document, ".module-graph-edges")?;
    let panel = required(document, "#component-panel")?;
    let details = required(document, ".module-details")?;
    let fields = [
        required(document, "#module-kicker")?,
        required(document, "#module-title")?,
        required(document, "#module-description")?,
        required(document, "#module-input")?,
        required(document, "#module-output")?,
        required(document, "#module-graph-route")?,
    ];
    let components = Rc::new_cyclic(|owner: &Weak<Components>| {
        let owner = owner.clone();
        Components {
            document: document.clone(),
            window: window.clone(),
            reduced_motion: reduced_motion.clone(),
            grid,
            copy: if english { &ENGLISH } else { &CHINESE },
            tabs,
            tab_list,
            graph,
            graph_nodes,
            canvas,
            svg,
            edges,
            panel,
            details,
            fields,
            indicator,
            selected: Cell::new(2),
            indicator_position: Cell::new(None),
            indicator_motion: Cell::new(None),
            details_start: Cell::new(None),
            frame_id: Cell::new(None),
            frame: Closure::new(move |time| {
                if let Some(state) = owner.upgrade() {
                    state.animate(time);
                }
            }),
            resize: RefCell::new(None),
            listeners: RefCell::new(Vec::new()),
        }
    });
    components.install()?;
    MOUNTED.with(|mounted| mounted.replace(Some(components)));
    Ok(())
}
