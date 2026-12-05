use crate::{browser::Listener, browser_translate::translated, markup_text::escape_html as escape};
use js_sys::Function;
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fmt::Write,
    rc::Rc,
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::{Element, FocusOptions, HtmlElement, MouseEvent, Node};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Card {
    id: String,
    kind: String,
    kind_label: String,
    state: String,
    state_label: String,
    name: String,
    objective: String,
    owner: String,
    proof: String,
    proof_label: String,
    selected: bool,
    feedback: Option<Feedback>,
    tokens: Option<Tokens>,
    dependencies: Option<String>,
}

#[derive(Deserialize)]
struct Feedback {
    total: u32,
    attention: u32,
}

#[derive(Deserialize)]
struct Tokens {
    label: String,
    share: f64,
    detail: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Graph {
    cards: Vec<Card>,
    edges: Vec<Edge>,
    positions: HashMap<String, Position>,
    width: f64,
    height: f64,
    selected: String,
    #[serde(default)]
    compact: bool,
    independent_top: Option<f64>,
    caption_margin: f64,
}

#[derive(Deserialize, PartialEq)]
struct Edge {
    from: String,
    to: String,
    kind: String,
    d: String,
}

#[derive(Deserialize)]
struct Position {
    x: f64,
    y: f64,
}

impl Card {
    fn body(&self, compact: bool, translate: &Function) -> String {
        let mut html = format!(
            r#"<span class="collab-task-top"><span class="collab-task-kind">{}"#,
            escape(&self.kind_label)
        );
        if let Some(feedback) = &self.feedback
            && feedback.total > 0
        {
            let total = feedback.total.to_string();
            let attention = feedback.attention.to_string();
            let tooltip = translated(
                translate,
                "{0} 条反馈 · {1} 条需要关注",
                &[&total, &attention],
            );
            let label = translated(translate, "反馈", &[]);
            write!(html,
                r#"<span class="collab-task-feedback" data-task-feedback="{total}" data-feedback-attention="{}" title="{}">{} {total}{}</span>"#,
                feedback.attention > 0, escape(&tooltip), escape(&label),
                if feedback.attention > 0 { " · !" } else { "" },
            ).unwrap();
        }
        write!(
            html,
            r#"</span><span class="collab-task-state">{}</span></span>"#,
            escape(&self.state_label),
        )
        .unwrap();
        html.push_str("<strong");
        if !compact && self.name != self.id {
            write!(html, r#" title="{}""#, escape(&self.id)).unwrap();
        }
        write!(
            html,
            r#">{}</strong><span class="collab-task-objective">{}</span><small>{} · {}</small>"#,
            escape(&self.name),
            escape(&self.objective),
            escape(&self.owner),
            escape(&self.proof_label),
        )
        .unwrap();
        if let Some(tokens) = &self.tokens {
            html.push_str(r#"<span class="collab-task-tokens""#);
            if !tokens.detail.is_empty() {
                let tooltip = translated(
                    translate,
                    "Token {0}：{1}",
                    &[&tokens.label, &tokens.detail],
                );
                write!(html, r#" title="{}""#, escape(&tooltip)).unwrap();
            }
            write!(html,
                r#">{}</span><span class="collab-task-usage" aria-hidden="true"><span></span></span>"#,
                escape(&tokens.label),
            ).unwrap();
        }
        html
    }
}

struct CardNode {
    button: HtmlElement,
    body: String,
    dependencies: Option<HtmlElement>,
}

struct Board {
    root: HtmlElement,
    translate: Function,
    cards: HashMap<String, CardNode>,
    svg: Option<Element>,
    caption: Option<HtmlElement>,
    edges: Vec<Edge>,
    traced: Option<String>,
    selected: String,
    pulse: u64,
}

impl Board {
    fn draw_cards(
        &mut self,
        cards: Vec<Card>,
        graph: Option<(&HashMap<String, Position>, bool)>,
    ) -> Result<(), JsValue> {
        let document = self
            .root
            .owner_document()
            .ok_or("Missing task board document")?;
        let focused = document
            .active_element()
            .filter(|node| self.root.contains(Some(node)));
        let ids: HashSet<_> = cards.iter().map(|card| card.id.as_str()).collect();
        self.cards.retain(|id, card| {
            if ids.contains(id.as_str()) {
                true
            } else {
                card.button.remove();
                if let Some(node) = &card.dependencies {
                    node.remove();
                }
                false
            }
        });
        let mut cursor = self
            .caption
            .as_ref()
            .map(|caption| caption.next_element_sibling())
            .or_else(|| self.svg.as_ref().map(Element::next_element_sibling))
            .unwrap_or_else(|| self.root.first_element_child());
        for card in cards {
            let id = &card.id;
            let mode = if graph.is_some() { "graph" } else { "list" };
            let node = match self.cards.entry(id.clone()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let button: HtmlElement = document.create_element("button")?.unchecked_into();
                    button.set_class_name("collab-task");
                    button.set_attribute("type", "button")?;
                    button.set_attribute("data-collab-task", id)?;
                    button.set_attribute("data-focus-key", &format!("{mode}-{id}"))?;
                    let dependencies = if graph.is_none() {
                        let node: HtmlElement = document.create_element("p")?.unchecked_into();
                        node.set_class_name("collab-list-deps");
                        node.set_attribute("data-collab-task-dependencies", id)?;
                        Some(node)
                    } else {
                        None
                    };
                    entry.insert(CardNode {
                        button,
                        body: String::new(),
                        dependencies,
                    })
                }
            };
            let button = &node.button;
            if let Some(previous) = button.get_attribute("data-task-state")
                && previous != card.state
                && matches!(card.state.as_str(), "completed" | "integrated")
            {
                self.pulse += 1;
                pulse(button, self.pulse)?;
            }
            button.set_attribute("data-task-state", &card.state)?;
            button.set_attribute("data-task-kind", &card.kind)?;
            button.set_attribute("data-task-proof", &card.proof)?;
            button.set_attribute("aria-pressed", if card.selected { "true" } else { "false" })?;
            button
                .class_list()
                .toggle_with_force("selected", card.selected)?;
            let compact = graph.is_some_and(|(_, compact)| compact);
            if let Some((positions, _)) = graph
                && let Some(position) = positions.get(id)
            {
                button
                    .style()
                    .set_property("left", &format!("{}px", position.x))?;
                button
                    .style()
                    .set_property("top", &format!("{}px", position.y))?;
            }
            if compact {
                let mut title = format!(
                    "{}\n{}\n{} · {}",
                    card.name, card.objective, card.owner, card.proof_label
                );
                if let Some(tokens) = &card.tokens {
                    write!(title, "\nToken {}", tokens.label).unwrap();
                }
                button.set_title(&title);
            } else {
                button.remove_attribute("title")?;
            }
            let body = card.body(compact, &self.translate);
            if body != node.body {
                button.set_inner_html(&body);
                node.body = body;
            }
            if let Some(tokens) = &card.tokens
                && let Some(meter) = button.query_selector(".collab-task-usage>span")?
            {
                let width = if tokens.share == 0.0 {
                    0.0
                } else {
                    (tokens.share * 100.0).max(2.0)
                };
                meter
                    .unchecked_ref::<HtmlElement>()
                    .style()
                    .set_property("width", &format!("{width}%"))?;
            }
            place(&self.root, button, &mut cursor)?;
            if let Some(node) = &node.dependencies {
                let text = card.dependencies.as_deref().unwrap_or_default();
                if node.text_content().as_deref() != Some(text) {
                    node.set_text_content(Some(text));
                }
                place(&self.root, node, &mut cursor)?;
            }
        }
        if let Some(focused) = focused.and_then(|node| node.dyn_into::<HtmlElement>().ok())
            && focused.is_connected()
            && document.active_element().as_ref() != Some(focused.as_ref())
        {
            let options = FocusOptions::new();
            options.set_prevent_scroll(true);
            // Focus handling is suspended during drawing. The caller refreshes the graph afterward.
            focused.focus_with_options(&options)?;
        }
        Ok(())
    }

    fn draw_graph(&mut self, graph: Graph) -> Result<(), JsValue> {
        let document = self
            .root
            .owner_document()
            .ok_or("Missing task graph document")?;
        const SVG: &str = "http://www.w3.org/2000/svg";
        let svg = match &self.svg {
            Some(svg) => svg.clone(),
            None => {
                let svg = document.create_element_ns(Some(SVG), "svg")?;
                svg.set_attribute("class", "collab-edges")?;
                svg.set_attribute("aria-hidden", "true")?;
                self.root.prepend_with_node_1(&svg)?;
                self.svg = Some(svg.clone());
                svg
            }
        };
        svg.set_attribute("width", &graph.width.to_string())?;
        svg.set_attribute("height", &graph.height.to_string())?;
        if graph.edges != self.edges {
            svg.set_text_content(None);
            for edge in &graph.edges {
                let path = document.create_element_ns(Some(SVG), "path")?;
                path.set_attribute(
                    "class",
                    if edge.kind == "or" {
                        "collab-or-edge"
                    } else {
                        "collab-and-edge"
                    },
                )?;
                path.set_attribute("data-from", &edge.from)?;
                path.set_attribute("data-to", &edge.to)?;
                path.set_attribute("d", &edge.d)?;
                svg.append_child(&path)?;
            }
            self.edges = graph.edges;
        }
        if let Some(top) = graph.independent_top {
            let caption = match &self.caption {
                Some(caption) => caption.clone(),
                None => {
                    let caption: HtmlElement = document.create_element("p")?.unchecked_into();
                    caption.set_class_name("collab-graph-caption");
                    caption.set_text_content(Some(&translated(
                        &self.translate,
                        "独立任务 · 没有前置或后续依赖",
                        &[],
                    )));
                    svg.after_with_node_1(&caption)?;
                    self.caption = Some(caption.clone());
                    caption
                }
            };
            caption.style().set_property("top", &format!("{top}px"))?;
            caption
                .style()
                .set_property("left", &format!("{}px", graph.caption_margin))?;
        } else if let Some(caption) = self.caption.take() {
            caption.remove();
        }
        self.selected = graph.selected;
        self.draw_cards(graph.cards, Some((&graph.positions, graph.compact)))?;
        if self
            .traced
            .as_ref()
            .is_some_and(|id| !self.cards.contains_key(id))
        {
            self.traced = None;
        }
        self.highlight()
    }

    fn highlight(&self) -> Result<(), JsValue> {
        let Some(svg) = &self.svg else { return Ok(()) };
        let chain = self.traced.as_deref().map(|id| lineage(id, &self.edges));
        for (id, card) in &self.cards {
            card.button.class_list().toggle_with_force(
                "dimmed",
                chain
                    .as_ref()
                    .is_some_and(|chain| !chain.contains(id.as_str())),
            )?;
        }
        let children = svg.children();
        let mut highlighted = false;
        for (index, edge) in self.edges.iter().enumerate() {
            let related = if let Some(chain) = &chain {
                chain.contains(edge.from.as_str()) && chain.contains(edge.to.as_str())
            } else {
                edge.from == self.selected || edge.to == self.selected
            };
            if let Some(path) = children.item(index as u32) {
                path.class_list().toggle_with_force("related", related)?;
            }
            highlighted |= related;
        }
        svg.class_list()
            .toggle_with_force("has-selection", highlighted)?;
        svg.class_list()
            .toggle_with_force("tracing", chain.is_some())?;
        Ok(())
    }
}

fn place(
    root: &HtmlElement,
    node: &HtmlElement,
    cursor: &mut Option<Element>,
) -> Result<(), JsValue> {
    let element: &Element = node.as_ref();
    if cursor.as_ref() != Some(element) {
        root.insert_before(node, cursor.as_ref().map(|node| node.as_ref()))?;
    }
    *cursor = node.next_element_sibling();
    Ok(())
}

fn pulse(button: &HtmlElement, id: u64) -> Result<(), JsValue> {
    let id = id.to_string();
    button.set_attribute("data-changed", &id)?;
    if let Some(window) = button
        .owner_document()
        .and_then(|document| document.default_view())
    {
        let button = button.clone();
        let clear = Closure::once_into_js(move || {
            if button.get_attribute("data-changed").as_deref() == Some(&id) {
                let _ = button.remove_attribute("data-changed");
            }
        });
        window
            .set_timeout_with_callback_and_timeout_and_arguments_0(clear.unchecked_ref(), 1200)?;
    }
    Ok(())
}

fn lineage<'a>(id: &'a str, edges: &'a [Edge]) -> HashSet<&'a str> {
    let mut nodes = HashSet::from([id]);
    for forwards in [false, true] {
        let mut queue = vec![id];
        while let Some(current) = queue.pop() {
            for edge in edges {
                let (from, to) = if forwards {
                    (&edge.from, &edge.to)
                } else {
                    (&edge.to, &edge.from)
                };
                if from == current && nodes.insert(to) {
                    queue.push(to);
                }
            }
        }
    }
    nodes
}

#[wasm_bindgen]
pub struct WorkbenchTaskBoard {
    board: Rc<RefCell<Board>>,
    _listeners: Vec<Listener>,
}

#[wasm_bindgen]
impl WorkbenchTaskBoard {
    #[wasm_bindgen(constructor)]
    pub fn new(
        root: HtmlElement,
        graph: bool,
        translate: Function,
    ) -> Result<WorkbenchTaskBoard, JsValue> {
        root.set_text_content(None);
        let board = Rc::new(RefCell::new(Board {
            root: root.clone(),
            translate,
            cards: HashMap::new(),
            svg: None,
            caption: None,
            edges: Vec::new(),
            traced: None,
            selected: String::new(),
            pulse: 0,
        }));
        let mut listeners = Vec::new();
        if graph {
            for (event, entering) in [
                ("pointerover", true),
                ("pointerout", false),
                ("focusin", true),
                ("focusout", false),
            ] {
                let board = Rc::clone(&board);
                listeners.push(Listener::new(root.clone().into(), event, move |event| {
                    let Ok(mut board) = board.try_borrow_mut() else {
                        return;
                    };
                    let Some(button) = event
                        .target()
                        .and_then(|target| target.dyn_into::<Element>().ok())
                        .and_then(|target| {
                            target.closest("button[data-collab-task]").ok().flatten()
                        })
                    else {
                        return;
                    };
                    if let Some(related) = event
                        .dyn_ref::<MouseEvent>()
                        .and_then(MouseEvent::related_target)
                        .and_then(|target| target.dyn_into::<Node>().ok())
                        && button.contains(Some(&related))
                    {
                        return;
                    }
                    let id = button.get_attribute("data-collab-task");
                    if entering {
                        board.traced = id;
                    } else if board.traced == id {
                        board.traced = None;
                    }
                    let _ = board.highlight();
                })?);
            }
        }
        Ok(Self {
            board,
            _listeners: listeners,
        })
    }

    pub fn update_graph(&self, props: &str) -> Result<(), JsValue> {
        let graph =
            serde_json::from_str(props).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.board.borrow_mut().draw_graph(graph)
    }

    pub fn update_list(&self, cards: &str) -> Result<(), JsValue> {
        let cards =
            serde_json::from_str(cards).map_err(|error| js_sys::Error::new(&error.to_string()))?;
        self.board.borrow_mut().draw_cards(cards, None)
    }
}
