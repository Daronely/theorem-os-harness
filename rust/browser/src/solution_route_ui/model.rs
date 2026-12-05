use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Model {
    pub id: String,
    pub title: String,
    pub locale: String,
    pub basis: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub initial: Option<String>,
    #[serde(default)]
    pub partial: bool,
    #[serde(default)]
    pub overview: Vec<Section>,
    #[serde(default)]
    pub stages: Vec<Stage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Node {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
    pub summary: Option<String>,
    #[serde(default)]
    pub sections: Vec<Section>,
    pub at: Option<String>,
    pub action: Option<Action>,
    pub source: Option<Source>,
    pub parent_id: Option<String>,
    pub origin: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Action {
    pub label: String,
    pub target: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source {
    pub name: String,
    pub sha256: Option<String>,
    pub commit: Option<String>,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
}

#[derive(Deserialize)]
pub(super) struct Edge {
    pub from: String,
    pub to: String,
    pub kind: String,
}

#[derive(Deserialize)]
pub(super) struct Section {
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub code: bool,
    pub reason: Option<String>,
    #[serde(default)]
    pub detail: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stage {
    pub title: String,
    pub summary: String,
    pub node_ids: Vec<String>,
}

impl Model {
    pub fn english(&self) -> bool {
        self.locale == "en"
    }

    pub fn initial(&self) -> &str {
        self.initial
            .as_deref()
            .or_else(|| self.nodes.first().map(|node| node.id.as_str()))
            .unwrap_or("")
    }

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn ancestors<'a>(&'a self, node: &'a Node) -> Vec<&'a str> {
        let mut ancestors = Vec::new();
        let mut parent = node.parent_id.as_deref();
        while let Some(id) = parent {
            if id.is_empty() || ancestors.contains(&id) {
                break;
            }
            ancestors.push(id);
            parent = self.node(id).and_then(|node| node.parent_id.as_deref());
        }
        ancestors
    }

    pub fn related<'a>(
        &'a self,
        id: &str,
        incoming: bool,
    ) -> impl Iterator<Item = (&'a Edge, &'a Node)> {
        self.edges.iter().filter_map(move |edge| {
            let (from, to) = if incoming {
                (&edge.to, &edge.from)
            } else {
                (&edge.from, &edge.to)
            };
            (from == id)
                .then(|| self.node(to).map(|node| (edge, node)))
                .flatten()
        })
    }
}

pub(super) fn visible_selection<'a>(
    model: &'a Model,
    nodes: &[&'a Node],
    selected: &'a str,
) -> &'a str {
    if nodes.iter().any(|node| node.id == selected) {
        return selected;
    }
    if let Some(node) = model.node(selected) {
        if let Some(id) = model
            .ancestors(node)
            .into_iter()
            .find(|id| nodes.iter().any(|node| node.id == *id))
        {
            return id;
        }
    }
    nodes.first().map_or(selected, |node| node.id.as_str())
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct BoxRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

pub(super) struct Layout<'a> {
    pub boxes: HashMap<&'a str, BoxRect>,
    pub width: u32,
    pub height: u32,
}

pub(super) fn layout<'a>(model: &'a Model, nodes: &[&'a Node]) -> Layout<'a> {
    let present: HashSet<_> = nodes.iter().map(|node| node.id.as_str()).collect();
    let main: Vec<_> = nodes
        .iter()
        .copied()
        .filter(|node| {
            !node
                .parent_id
                .as_deref()
                .is_some_and(|p| present.contains(p))
        })
        .collect();
    let mut ranks: HashMap<_, _> = main.iter().map(|node| (node.id.as_str(), 0u32)).collect();
    let mut incoming = ranks.clone();
    let mut outgoing: HashMap<_, Vec<_>> = HashMap::new();
    let mut children: HashMap<_, Vec<_>> = HashMap::new();
    for &node in nodes {
        if let Some(parent) = node.parent_id.as_deref().filter(|p| present.contains(p)) {
            children.entry(parent).or_default().push(node);
        }
    }
    for edge in &model.edges {
        if ranks.contains_key(edge.from.as_str()) && ranks.contains_key(edge.to.as_str()) {
            outgoing
                .entry(edge.from.as_str())
                .or_default()
                .push(edge.to.as_str());
            *incoming.get_mut(edge.to.as_str()).unwrap() += 1;
        }
    }
    let mut queue: Vec<_> = main
        .iter()
        .map(|node| node.id.as_str())
        .filter(|id| incoming[id] == 0)
        .collect();
    let mut cursor = 0;
    while let Some(&id) = queue.get(cursor) {
        cursor += 1;
        let rank = ranks[id];
        for &next in outgoing.get(id).into_iter().flatten() {
            let next_rank = ranks.get_mut(next).unwrap();
            *next_rank = (*next_rank).max(rank + 1);
            let left = incoming.get_mut(next).unwrap();
            *left -= 1;
            if *left == 0 {
                queue.push(next);
            }
        }
    }
    let mut y_by_column = HashMap::new();
    let mut boxes = HashMap::new();
    for node in main {
        let rank = ranks[node.id.as_str()];
        let y = y_by_column.entry(rank).or_insert(34);
        let mut pending = vec![(node, 0u32)];
        while let Some((node, depth)) = pending.pop() {
            let id = node.id.as_str();
            if boxes.contains_key(id) {
                continue;
            }
            let inset = (depth * 14).min(42);
            boxes.insert(
                id,
                BoxRect {
                    x: 30 + rank * 308 + inset,
                    y: *y,
                    width: 238 - inset,
                    height: 144,
                },
            );
            *y += 168;
            pending.extend(
                children
                    .get(id)
                    .into_iter()
                    .flatten()
                    .rev()
                    .map(|&child| (child, depth + 1)),
            );
        }
        *y += 22;
    }
    for &node in nodes {
        let y = 34 + boxes.len() as u32 * 206;
        boxes.entry(node.id.as_str()).or_insert(BoxRect {
            x: 30,
            y,
            width: 238,
            height: 180,
        });
    }
    let width = boxes
        .values()
        .map(|b| b.x + b.width + 32)
        .fold(308, u32::max);
    let height = boxes
        .values()
        .map(|b| b.y + b.height + 32)
        .fold(196, u32::max);
    Layout {
        boxes,
        width,
        height,
    }
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, JsValue> {
    serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))
}

#[wasm_bindgen]
pub fn solution_route_visible_selection(
    model: &str,
    visible_ids: &str,
    selected: &str,
) -> Result<String, JsValue> {
    let model: Model = decode(model)?;
    let ids: Vec<String> = decode(visible_ids)?;
    let nodes: Vec<_> = ids.iter().filter_map(|id| model.node(id)).collect();
    Ok(visible_selection(&model, &nodes, selected).to_owned())
}

#[wasm_bindgen]
pub fn solution_route_layout(model: &str, visible_ids: &str) -> Result<String, JsValue> {
    let model: Model = decode(model)?;
    let ids: Vec<String> = decode(visible_ids)?;
    let nodes: Vec<_> = ids.iter().filter_map(|id| model.node(id)).collect();
    let layout = layout(&model, &nodes);
    let boxes: Vec<_> = ids
        .iter()
        .filter_map(|id| layout.boxes.get(id.as_str()).map(|b| (id, b)))
        .collect();
    serde_json::to_string(&(boxes, layout.width, layout.height))
        .map_err(|error| JsValue::from_str(&error.to_string()))
}
