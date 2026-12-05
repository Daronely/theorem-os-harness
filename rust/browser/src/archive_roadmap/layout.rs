use super::{Edge, EdgeKind, Model, Node, NodeKind};
use crate::task_graph::{self, EdgeKind as TaskEdgeKind, GraphEdge, Metrics, Point};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use wasm_bindgen::JsValue;

const WIDTH: f64 = 296.0;
const HEIGHT: f64 = 168.0;
const COLUMN_GAP: f64 = 140.0;
const MARGIN: f64 = 48.0;
const STAGE_GAP: f64 = 52.0;

pub(super) struct Path<'a> {
    pub edge: &'a Edge,
    pub d: String,
    pub shift_x: f64,
    pub shift_y: f64,
    pub layer: &'static str,
}

pub(super) struct Layout<'a> {
    pub positions: HashMap<&'a str, Point>,
    pub paths: Vec<Path<'a>>,
    pub transitive_count: usize,
    pub width: f64,
    pub height: f64,
}

fn rank<'a>(
    id: &'a str,
    inputs: &HashMap<&'a str, Vec<&'a str>>,
    depth: &mut HashMap<&'a str, usize>,
    visiting: &mut HashSet<&'a str>,
) -> usize {
    if let Some(depth) = depth.get(id) {
        return *depth;
    }
    if !visiting.insert(id) {
        return 0;
    }
    let value = inputs[id]
        .iter()
        .map(|from| rank(from, inputs, depth, visiting) + 1)
        .max()
        .unwrap_or_default();
    visiting.remove(id);
    depth.insert(id, value);
    value
}

fn transitive(
    from: &str,
    to: &str,
    depth: &HashMap<&str, usize>,
    outputs: &HashMap<&str, Vec<&str>>,
) -> bool {
    let from_rank = depth[from];
    let to_rank = depth[to];
    if to_rank <= from_rank + 1 {
        return false;
    }
    let mut visited = HashSet::new();
    let mut stack: Vec<_> = outputs[from]
        .iter()
        .copied()
        .filter(|next| *next != to && depth[next] > from_rank && depth[next] <= to_rank)
        .collect();
    while let Some(current) = stack.pop() {
        if current == to {
            return true;
        }
        if visited.insert(current) {
            let current_rank = depth[current];
            stack.extend(outputs[current].iter().copied().filter(|next| {
                let next_rank = depth[next];
                next_rank > current_rank && next_rank <= to_rank
            }));
        }
    }
    false
}

fn split_dependencies<'a>(
    task_ids: &[&'a str],
    edges: &'a [Edge],
) -> (Vec<GraphEdge<'a>>, HashSet<(&'a str, &'a str)>) {
    let mut inputs: HashMap<_, Vec<_>> = task_ids.iter().map(|&id| (id, Vec::new())).collect();
    let mut outputs = inputs.clone();
    let mut seen = HashSet::new();
    let mut unique = Vec::new();
    for edge in edges
        .iter()
        .filter(|edge| edge.kind == EdgeKind::Dependency)
    {
        let from = edge.from.as_str();
        let to = edge.to.as_str();
        if from != to
            && inputs.contains_key(from)
            && inputs.contains_key(to)
            && seen.insert((from, to))
        {
            unique.push((from, to));
            inputs.get_mut(to).unwrap().push(from);
            outputs.get_mut(from).unwrap().push(to);
        }
    }
    let mut depth = HashMap::new();
    let mut visiting = HashSet::new();
    for &id in task_ids {
        rank(id, &inputs, &mut depth, &mut visiting);
    }
    let mut direct = Vec::new();
    let mut shortcuts = HashSet::new();
    for (from, to) in unique {
        if transitive(from, to, &depth, &outputs) {
            shortcuts.insert((from, to));
        } else {
            direct.push(GraphEdge {
                from: Cow::Borrowed(from),
                to: Cow::Borrowed(to),
                kind: TaskEdgeKind::And,
            });
        }
    }
    (direct, shortcuts)
}

fn stack<'a>(nodes: &[&'a Node], x: f64, height: f64, positions: &mut HashMap<&'a str, Point>) {
    let step = HEIGHT + STAGE_GAP;
    let y = (height - (nodes.len() as f64 * step - STAGE_GAP)) / 2.0;
    for (index, node) in nodes.iter().enumerate() {
        positions.insert(
            node.id.as_str(),
            Point {
                x,
                y: y + index as f64 * step,
            },
        );
    }
}

fn dependency_path(a: &Point, b: &Point) -> String {
    let (x1, y1) = (a.x + WIDTH, a.y + HEIGHT / 2.0);
    let (x2, y2) = (b.x, b.y + HEIGHT / 2.0);
    let distance = (x2 - x1).abs();
    let span = (distance * 0.42).max(54.0);
    let arch = (distance * 0.08).min(84.0) * if a.y <= b.y { -1.0 } else { 1.0 };
    format!(
        "M{x1} {y1} C{} {},{} {},{x2} {y2}",
        x1 + span,
        y1 + arch,
        x2 - span,
        y2 + arch
    )
}

fn flow_path(a: &Point, b: &Point) -> String {
    if a.x == b.x {
        format!(
            "M{} {} L{} {}",
            a.x + WIDTH / 2.0,
            a.y + HEIGHT,
            b.x + WIDTH / 2.0,
            b.y
        )
    } else {
        let (x1, y1) = (a.x + WIDTH, a.y + HEIGHT / 2.0);
        let (x2, y2) = (b.x, b.y + HEIGHT / 2.0);
        format!(
            "M{x1} {y1} C{} {y1},{} {y2},{x2} {y2}",
            x1 + 56.0,
            x2 - 56.0
        )
    }
}

pub(super) fn arrange<'a>(model: &'a Model) -> Result<Layout<'a>, JsValue> {
    let mut before = Vec::new();
    let mut task_ids = Vec::new();
    let mut after = Vec::new();
    for node in &model.nodes {
        match node.kind {
            NodeKind::Problem | NodeKind::Plan => before.push(node),
            NodeKind::Task => task_ids.push(node.id.as_str()),
            _ => after.push(node),
        }
    }
    let (direct, shortcuts) = split_dependencies(&task_ids, &model.edges);
    let graph = task_graph::layout(
        &task_ids,
        &direct,
        Metrics {
            width: WIDTH,
            card_height: HEIGHT,
            column_gap: COLUMN_GAP,
            row_gap: 44.0,
            lane: 18.0,
            margin: MARGIN,
        },
    );
    let height = graph
        .height
        .max(before.len().max(after.len()) as f64 * (HEIGHT + STAGE_GAP) + 64.0);
    let task_left = if before.is_empty() {
        0.0
    } else {
        WIDTH + COLUMN_GAP
    };
    let shift_y = (height - graph.height) / 2.0;
    let points: HashMap<_, _> = graph
        .positions
        .iter()
        .map(|(id, point)| (*id, point))
        .collect();
    let mut positions = HashMap::new();
    for &id in &task_ids {
        let point = points
            .get(id)
            .ok_or_else(|| JsValue::from_str("Missing archive task position"))?;
        positions.insert(
            id,
            Point {
                x: point.x + task_left,
                y: point.y + shift_y,
            },
        );
    }
    stack(&before, MARGIN, height, &mut positions);
    let right = if task_ids.is_empty() {
        WIDTH + COLUMN_GAP + MARGIN
    } else {
        task_left + graph.width + COLUMN_GAP
    };
    stack(&after, right, height, &mut positions);
    let dependency_paths: HashMap<_, _> = graph
        .paths
        .iter()
        .map(|path| ((path.edge.from.as_ref(), path.edge.to.as_ref()), &path.d))
        .collect();
    let paths = model
        .edges
        .iter()
        .map(|edge| {
            let a = positions
                .get(edge.from.as_str())
                .ok_or_else(|| JsValue::from_str("Invalid archive edge source"))?;
            let b = positions
                .get(edge.to.as_str())
                .ok_or_else(|| JsValue::from_str("Invalid archive edge destination"))?;
            if edge.kind == EdgeKind::Dependency {
                let key = (edge.from.as_str(), edge.to.as_str());
                if let Some(d) = dependency_paths.get(&key) {
                    return Ok(Path {
                        edge,
                        d: (*d).clone(),
                        shift_x: task_left,
                        shift_y,
                        layer: "direct",
                    });
                }
                Ok(Path {
                    edge,
                    d: dependency_path(a, b),
                    shift_x: 0.0,
                    shift_y: 0.0,
                    layer: if shortcuts.contains(&key) {
                        "transitive"
                    } else {
                        "direct"
                    },
                })
            } else {
                Ok(Path {
                    edge,
                    d: flow_path(a, b),
                    shift_x: 0.0,
                    shift_y: 0.0,
                    layer: "direct",
                })
            }
        })
        .collect::<Result<Vec<_>, JsValue>>()?;
    Ok(Layout {
        positions,
        paths,
        transitive_count: shortcuts.len(),
        width: right + WIDTH + MARGIN,
        height,
    })
}
