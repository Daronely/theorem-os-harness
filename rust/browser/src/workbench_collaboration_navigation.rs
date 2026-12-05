use crate::{browser::Listener, browser_translate::translated, markup_text::escape_html as escape};
use js_sys::{Array, Date, Function, Intl::DateTimeFormat, Object, Reflect};
use std::{
    cell::{Cell, RefCell},
    fmt::Write,
    rc::{Rc, Weak},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlElement, HtmlOptionElement, HtmlSelectElement, Window};

const SECTIONS: [(&str, &str, &str); 9] = [
    ("overview", "进展", ".collab-research-overview"),
    ("tasks", "任务", ".collab-layout"),
    ("reviews", "原意与 Lean", ".collab-reviews"),
    ("changes", "变化", ".collab-math-changes"),
    ("agents", "Agent", ".collab-agents"),
    ("deliveries", "交付", ".collab-deliveries"),
    ("guidance", "指导", ".collab-guidance"),
    ("records", "记录", "[data-collab-records]"),
    ("knowledge", "知识", ".collab-knowledge"),
];

struct Section {
    id: &'static str,
    title: String,
    element: HtmlElement,
    heading: HtmlElement,
    jump: HtmlElement,
    option: HtmlOptionElement,
    count: Element,
}

#[derive(Clone)]
struct Scroll {
    top: f64,
    left: f64,
}

impl Scroll {
    fn read(element: &Element) -> Self {
        // Browser scroll offsets may be fractional.
        Self {
            top: property(element.as_ref(), "scrollTop")
                .as_f64()
                .unwrap_or_default(),
            left: property(element.as_ref(), "scrollLeft")
                .as_f64()
                .unwrap_or_default(),
        }
    }

    fn write(&self, element: &Element) {
        scroll_top(element, self.top);
        let _ = Reflect::set(element.as_ref(), &"scrollLeft".into(), &self.left.into());
    }
}

#[derive(Clone)]
struct RetainedNode {
    node: HtmlElement,
    key: Option<String>,
}

impl RetainedNode {
    fn new(node: HtmlElement) -> Self {
        let key = node.get_attribute("data-focus-key");
        Self { node, key }
    }

    fn resolve(self, surface: &HtmlElement) -> Option<HtmlElement> {
        if surface.contains(Some(&self.node)) {
            return Some(self.node);
        }
        let selector = format!(r#"[data-focus-key="{}"]"#, web_sys::css::escape(&self.key?));
        surface.query_selector(&selector).ok()??.dyn_into().ok()
    }
}

#[derive(Clone)]
struct Origin {
    section: usize,
    scroll: Scroll,
    positions: Vec<(RetainedNode, Scroll)>,
    focus: Option<RetainedNode>,
}

struct Connection {
    viewport: HtmlElement,
    _scroll: Listener,
}

struct Navigation {
    surface: HtmlElement,
    window: Window,
    element: HtmlElement,
    picker: HtmlSelectElement,
    sync: HtmlElement,
    return_button: HtmlElement,
    sections: Vec<Section>,
    translate: Function,
    format_date: Function,
    expand: Function,
    current: Cell<usize>,
    origin: RefCell<Option<Origin>>,
    connection: RefCell<Option<Connection>>,
    frame: Cell<Option<i32>>,
    track_after_scroll: Closure<dyn FnMut()>,
}

#[wasm_bindgen]
pub struct WorkbenchCollaborationNavigation {
    nav: Rc<Navigation>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchCollaborationNavigation {
    #[wasm_bindgen(constructor)]
    pub fn new(
        surface: HtmlElement,
        run_id: &str,
        guide: Function,
        expand: Function,
        translate: Function,
        locale: &str,
    ) -> Result<Self, JsValue> {
        let document = surface.owner_document().unwrap();
        let window = document.default_view().unwrap();
        let element: HtmlElement = document.create_element("nav")?.dyn_into()?;
        element.set_class_name("collab-navigation");
        let t = |key| translated(&translate, key, &[]);
        element.set_attribute("aria-label", &t("协作区导航"))?;
        let mut buttons = String::new();
        let mut options = String::new();
        let mut sections = Vec::new();
        for (id, title, selector) in SECTIONS {
            let section: HtmlElement = child(&surface, selector)?;
            let dom_id = format!("collab-{id}-{run_id}");
            let title = if title == "Agent" {
                title.to_owned()
            } else {
                t(title)
            };
            section.set_id(&dom_id);
            section.set_attribute("data-collab-section", id)?;
            let heading: HtmlElement = child(&section, "h3")?;
            heading.set_tab_index(-1);
            heading.set_attribute("data-collab-section-heading", "")?;
            let title_text = escape(&title);
            let _ = write!(
                buttons,
                r#"<button type="button" data-collab-jump="{id}" aria-controls="{}"><span>{title_text}</span><small data-collab-nav-count="{id}"></small></button>"#,
                escape(&dom_id),
            );
            let _ = write!(options, r#"<option value="{id}">{title_text}</option>"#);
            sections.push((id, title, section, heading));
        }
        element.set_inner_html(&format!(
            r#"<div class="collab-nav-links">{buttons}</div><label class="collab-nav-picker"><span class="sr-only">{}</span><select data-collab-section-picker>{options}</select></label><span class="collab-sync" data-collab-sync></span><button type="button" class="button" data-collab-nav-guide>{}</button>"#,
            escape(&t("跳转协作区域")),
            escape(&t("提供指导")),
        ));
        let picker = child(&element, "[data-collab-section-picker]")?;
        let sync = child(&element, "[data-collab-sync]")?;
        let return_button: HtmlElement = document.create_element("button")?.dyn_into()?;
        return_button.set_class_name("text-button");
        return_button.set_attribute("type", "button")?;
        return_button.set_attribute("data-collab-return", "")?;
        return_button.set_hidden(true);
        let guide_heading: Element = child(&surface, ".collab-guidance .collab-section-heading")?;
        guide_heading.append_child(&return_button)?;
        let sections = sections
            .into_iter()
            .map(|(id, title, section, heading)| {
                Ok(Section {
                    id,
                    title,
                    element: section,
                    heading,
                    jump: child(&element, &format!(r#"[data-collab-jump="{id}"]"#))?,
                    count: child(&element, &format!(r#"[data-collab-nav-count="{id}"]"#))?,
                    option: child(&element, &format!(r#"option[value="{id}"]"#))?,
                })
            })
            .collect::<Result<Vec<_>, JsValue>>()?;
        let format_date = date_formatter(locale)?;
        let nav = Rc::new_cyclic(|weak: &Weak<Navigation>| {
            let weak = weak.clone();
            Navigation {
                surface,
                window,
                element,
                picker,
                sync,
                return_button,
                sections,
                translate,
                format_date,
                expand,
                current: Cell::new(0),
                origin: RefCell::default(),
                connection: RefCell::default(),
                frame: Cell::default(),
                track_after_scroll: Closure::new(move || {
                    if let Some(nav) = weak.upgrade() {
                        nav.frame.set(None);
                        nav.track();
                    }
                }),
            }
        });
        let weak = Rc::downgrade(&nav);
        let jump = Listener::new(nav.element.clone().into(), "click", move |event| {
            if let Some(nav) = weak.upgrade()
                && let Some(target) = event
                    .target()
                    .and_then(|target| target.dyn_into::<Element>().ok())
                && let Ok(Some(button)) = target.closest("[data-collab-jump]")
                && let Some(id) = button.get_attribute("data-collab-jump")
            {
                nav.go(&id);
            }
        })?;
        let weak = Rc::downgrade(&nav);
        let pick = Listener::new(nav.picker.clone().into(), "change", move |_| {
            if let Some(nav) = weak.upgrade() {
                nav.go(&nav.picker.value());
            }
        })?;
        let guide_button: HtmlElement = child(&nav.element, "[data-collab-nav-guide]")?;
        let guide = Listener::new(guide_button.into(), "click", move |_| {
            let _ = guide.call0(&JsValue::UNDEFINED);
        })?;
        nav.activate(0);
        Ok(Self {
            nav,
            _listeners: vec![jump, pick, guide],
        })
    }

    #[wasm_bindgen(getter)]
    pub fn element(&self) -> HtmlElement {
        self.nav.element.clone()
    }

    pub fn connect(&self, viewport: HtmlElement) -> Result<(), JsValue> {
        let same_viewport = self
            .nav
            .connection
            .borrow()
            .as_ref()
            .is_some_and(|connection| connection.viewport == viewport);
        if !same_viewport {
            self.disconnect();
            let weak = Rc::downgrade(&self.nav);
            let scroll = Listener::new(viewport.clone().into(), "scroll", move |_| {
                if let Some(nav) = weak.upgrade()
                    && nav.frame.get().is_none()
                {
                    nav.frame.set(
                        nav.window
                            .request_animation_frame(
                                nav.track_after_scroll.as_ref().unchecked_ref(),
                            )
                            .ok(),
                    );
                }
            })?;
            self.nav.connection.replace(Some(Connection {
                viewport,
                _scroll: scroll,
            }));
        }
        self.nav.track();
        Ok(())
    }

    pub fn disconnect(&self) {
        self.nav.disconnect();
    }

    pub fn update(&self, observation: JsValue, connected: bool, archives: u32) {
        self.nav.update(&observation, connected, archives);
    }

    pub fn go(&self, id: &str) {
        self.nav.go(id);
    }

    pub fn reveal(&self, target: HtmlElement) {
        self.nav.reveal(&target);
    }

    pub fn remember(&self) -> bool {
        self.nav.remember()
    }

    pub fn back(&self) {
        self.nav.back();
    }
}

impl Drop for WorkbenchCollaborationNavigation {
    fn drop(&mut self) {
        self.nav.disconnect();
    }
}

impl Navigation {
    fn disconnect(&self) {
        self.connection.take();
        if let Some(frame) = self.frame.take() {
            let _ = self.window.cancel_animation_frame(frame);
        }
    }

    fn viewport(&self) -> Option<HtmlElement> {
        let connection = self.connection.borrow();
        let viewport = &connection.as_ref()?.viewport;
        viewport
            .contains(Some(&self.surface))
            .then(|| viewport.clone())
    }

    fn section_index(&self, id: &str) -> Option<usize> {
        self.sections.iter().position(|section| section.id == id)
    }

    fn guidance_unavailable(&self, id: &str) -> bool {
        id == "guidance"
            && self
                .surface
                .get_attribute("data-without-cooperation")
                .as_deref()
                == Some("true")
    }

    fn update(&self, observation: &JsValue, connected: bool, archives: u32) {
        let observed = !observation.is_undefined() && !observation.is_null();
        let t = |key| translated(&self.translate, key, &[]);
        let inspection = property(observation, "inspection");
        let mathematics = property(&inspection, "mathematics");
        for section in &self.sections {
            let count = if observed {
                match section.id {
                    "tasks" => list_length(&inspection, "tasks"),
                    "reviews" => list_length(&inspection, "statementReviews"),
                    "changes" => list_length(&mathematics, "recentChanges"),
                    "agents" => list_length(&inspection, "workers"),
                    "deliveries" => list_length(observation, "deliveries"),
                    "guidance" => list_length(observation, "guidance"),
                    "records" => list_length(&inspection, "edits") + archives,
                    _ => 0,
                }
            } else {
                0
            };
            let unsupported = self.guidance_unavailable(section.id);
            section.jump.set_hidden(unsupported);
            section.option.set_hidden(unsupported);
            section.option.set_disabled(unsupported);
            if count == 0 {
                section.count.set_text_content(None);
                section.option.set_text_content(Some(&section.title));
            } else {
                section.count.set_text_content(Some(&count.to_string()));
                section
                    .option
                    .set_text_content(Some(&format!("{} · {count}", section.title)));
            }
        }
        let (status, title) = if !connected {
            (t("连接中断"), t("已保留最近观察和当前草稿"))
        } else if observed {
            let sequence = property(observation, "sequence");
            let at = property(observation, "observedAt");
            let raw = at.as_string().unwrap_or_default();
            let date = Date::new(&at);
            let title = if date.get_time().is_finite() {
                self.format_date
                    .call1(&JsValue::UNDEFINED, &date)
                    .ok()
                    .and_then(|formatted| formatted.as_string())
                    .unwrap_or(raw)
            } else {
                raw
            };
            let sequence = sequence
                .as_f64()
                .map(|value| value.to_string())
                .unwrap_or_default();
            (
                translated(&self.translate, "观察 #{0}", &[&sequence]),
                title,
            )
        } else {
            (t("等待观察"), t("等待运行时观察"))
        };
        self.sync.set_text_content(Some(&status));
        self.sync.set_title(&title);
        let _ = self
            .sync
            .set_attribute("data-connected", if connected { "true" } else { "false" });
    }

    fn go(&self, id: &str) {
        if self.viewport().is_none() || self.guidance_unavailable(id) {
            return;
        }
        if let Some(index) = self.section_index(id) {
            let heading = &self.sections[index].heading;
            self.reveal(heading);
            focus(heading);
            self.activate(index);
        }
    }

    fn reveal(&self, target: &HtmlElement) {
        if self.viewport().is_none() {
            return;
        }
        // Expanding can reconnect the workbench viewport. Read the connection again afterward.
        let _ = self.expand.call1(&JsValue::UNDEFINED, target.as_ref());
        let Some(viewport) = self.viewport() else {
            return;
        };
        // Scroll the inspector first, then place the target below the sticky navigation.
        let mut parent = target.parent_element();
        while let Some(element) = parent {
            if &element == viewport.unchecked_ref::<Element>() {
                break;
            }
            if element.scroll_height() > element.client_height()
                && self
                    .window
                    .get_computed_style(&element)
                    .ok()
                    .flatten()
                    .and_then(|style| style.get_property_value("overflow-y").ok())
                    .is_some_and(|value| value == "auto" || value == "scroll")
            {
                let inset = element
                    .query_selector(":scope > .collab-section-heading")
                    .ok()
                    .flatten()
                    .and_then(|heading| heading.dyn_into::<HtmlElement>().ok())
                    .filter(|heading| {
                        !heading.contains(Some(target))
                            && self
                                .window
                                .get_computed_style(heading)
                                .ok()
                                .flatten()
                                .and_then(|style| style.get_property_value("position").ok())
                                .as_deref()
                                == Some("sticky")
                    })
                    .map_or(0, |heading| heading.offset_height());
                let top = Scroll::read(&element).top + target.get_bounding_client_rect().top()
                    - element.get_bounding_client_rect().top()
                    - f64::from(inset)
                    - 10.0;
                scroll_top(&element, top);
            }
            parent = element.parent_element();
        }
        let offset = self.element.get_bounding_client_rect().height() + 10.0;
        let top = Scroll::read(&viewport).top + target.get_bounding_client_rect().top()
            - viewport.get_bounding_client_rect().top()
            - offset;
        scroll_top(&viewport, top);
        self.track();
    }

    fn remember(&self) -> bool {
        let Some(viewport) = self.viewport() else {
            return false;
        };
        let focused = self
            .surface
            .owner_document()
            .and_then(|document| document.active_element())
            .and_then(|element| element.dyn_into::<HtmlElement>().ok())
            .filter(|element| self.surface.contains(Some(element)));
        let index = focused
            .as_ref()
            .and_then(|element| element.closest("[data-collab-section]").ok().flatten())
            .and_then(|element| element.get_attribute("data-collab-section"))
            .and_then(|id| self.section_index(&id))
            .unwrap_or(self.current.get());
        let section = &self.sections[index];
        if section.id == "guidance" || section.element.get_client_rects().length() == 0 {
            return false;
        }
        let mut positions = Vec::new();
        if let Ok(children) = section.element.query_selector_all("*") {
            for i in 0..children.length() {
                if let Some(node) = children
                    .item(i)
                    .and_then(|node| node.dyn_into::<HtmlElement>().ok())
                    && (node.scroll_height() > node.client_height()
                        || node.scroll_width() > node.client_width())
                {
                    let scroll = Scroll::read(&node);
                    positions.push((RetainedNode::new(node), scroll));
                }
            }
        }
        self.origin.replace(Some(Origin {
            section: index,
            scroll: Scroll::read(&viewport),
            positions,
            focus: focused.map(RetainedNode::new),
        }));
        self.return_button.set_text_content(Some(&translated(
            &self.translate,
            "返回{0}",
            &[&section.title],
        )));
        self.return_button.set_hidden(false);
        true
    }

    fn back(&self) {
        let Some(viewport) = self.viewport() else {
            return;
        };
        let Some(origin) = self.origin.borrow().clone() else {
            return;
        };
        for (node, scroll) in origin.positions {
            if let Some(node) = node.resolve(&self.surface) {
                scroll.write(&node);
            }
        }
        origin.scroll.write(&viewport);
        let focused = origin.focus.and_then(|node| node.resolve(&self.surface));
        focus(
            focused
                .as_ref()
                .unwrap_or(&self.sections[origin.section].heading),
        );
        self.activate(origin.section);
    }

    fn activate(&self, index: usize) {
        self.current.set(index);
        for (i, section) in self.sections.iter().enumerate() {
            if i == index {
                let _ = section.jump.set_attribute("aria-current", "location");
            } else {
                let _ = section.jump.remove_attribute("aria-current");
            }
        }
        self.picker.set_value(self.sections[index].id);
    }

    fn track(&self) {
        let Some(viewport) = self.viewport() else {
            return;
        };
        let top = viewport.get_bounding_client_rect().top()
            + self.element.get_bounding_client_rect().height()
            + 20.0;
        let mut index = 0;
        for (i, section) in self.sections.iter().enumerate() {
            if section.element.get_client_rects().length() > 0
                && section.element.get_bounding_client_rect().top() <= top
            {
                index = i;
            }
        }
        let scroll_top = Scroll::read(&viewport).top;
        let last = self.sections.len() - 1;
        if scroll_top > 0.0
            && scroll_top + f64::from(viewport.client_height())
                >= f64::from(viewport.scroll_height()) - 2.0
            && self.sections[last].element.get_client_rects().length() > 0
        {
            index = last;
        }
        self.activate(index);
    }
}

fn child<T: JsCast>(root: &Element, selector: &str) -> Result<T, JsValue> {
    root.query_selector(selector)?
        .and_then(|node| node.dyn_into().ok())
        .ok_or_else(|| {
            js_sys::Error::new(&format!(
                "Missing collaboration navigation node: {selector}"
            ))
            .into()
        })
}

fn focus(node: &HtmlElement) {
    let options = FocusOptions::new();
    options.set_prevent_scroll(true);
    let _ = node.focus_with_options(&options);
}

fn scroll_top(node: &Element, top: f64) {
    let _ = Reflect::set(node.as_ref(), &"scrollTop".into(), &top.into());
}

fn property(value: &JsValue, key: &str) -> JsValue {
    if value.is_object() {
        Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn list_length(value: &JsValue, key: &str) -> u32 {
    property(value, key)
        .dyn_into::<Array>()
        .map_or(0, |list| list.length())
}

fn date_formatter(locale: &str) -> Result<Function, JsValue> {
    let options = Object::new();
    for key in ["month", "day", "hour", "minute", "second"] {
        Reflect::set(&options, &key.into(), &"2-digit".into())?;
    }
    Reflect::set(&options, &"hour12".into(), &JsValue::FALSE)?;
    Ok(DateTimeFormat::new(&Array::of1(&locale.into()), &options).format())
}
