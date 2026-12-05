//! Layered layout for proof tasks. Long dependencies span intermediate columns
//! through reserved lanes, and unrelated tasks occupy a grid below the graph.

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use wasm_bindgen::prelude::*;

const INDEPENDENT_CAPTION: f64 = 28.0;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EdgeKind {
    And,
    Or,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct GraphEdge<'a> {
    #[serde(borrow)]
    pub from: Cow<'a, str>,
    #[serde(borrow)]
    pub to: Cow<'a, str>,
    pub kind: EdgeKind,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Metrics {
    pub width: f64,
    pub card_height: f64,
    pub column_gap: f64,
    pub row_gap: f64,
    pub lane: f64,
    pub margin: f64,
}

#[derive(Serialize)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize)]
pub(crate) struct GraphPath<'a> {
    pub edge: &'a GraphEdge<'a>,
    pub d: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GraphLayout<'a> {
    pub positions: Vec<(&'a str, Point)>,
    pub paths: Vec<GraphPath<'a>>,
    pub width: f64,
    pub height: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    independent_top: Option<f64>,
}

#[wasm_bindgen]
pub fn layout_task_graph(ids: &str, edges: &str, metrics: &str) -> Result<String, JsValue> {
    let from_error = |error: serde_json::Error| JsValue::from_str(&error.to_string());
    let ids: Vec<String> = serde_json::from_str(ids).map_err(from_error)?;
    let ids: Vec<_> = ids.iter().map(String::as_str).collect();
    let edges: Vec<GraphEdge<'_>> = serde_json::from_str(edges).map_err(from_error)?;
    let metrics = serde_json::from_str(metrics).map_err(from_error)?;
    serde_json::to_string(&layout(&ids, &edges, metrics)).map_err(from_error)
}

pub(crate) fn layout<'a>(
    ids: &[&'a str],
    edges: &'a [GraphEdge<'a>],
    metrics: Metrics,
) -> GraphLayout<'a> {
    let known: HashSet<_> = ids.iter().copied().collect();
    let mut seen = HashSet::new();
    let unique: Vec<_> = edges
        .iter()
        .filter(|edge| {
            let from = edge.from.as_ref();
            let to = edge.to.as_ref();
            from != to && known.contains(from) && known.contains(to) && seen.insert((from, to))
        })
        .collect();
    let linked: HashSet<_> = unique
        .iter()
        .flat_map(|edge| [edge.from.as_ref(), edge.to.as_ref()])
        .collect();
    let (connected, independent): (Vec<_>, Vec<_>) =
        ids.iter().copied().partition(|id| linked.contains(id));
    if independent.is_empty() {
        return layout_connected(&connected, &unique, metrics);
    }
    if connected.is_empty() {
        let columns =
            ((independent.len() as f64 * 0.67).sqrt().ceil() as usize).clamp(1, independent.len());
        return grid(&independent, columns, metrics.margin, metrics);
    }
    let mut graph = layout_connected(&connected, &unique, metrics);
    let pitch = metrics.width + metrics.row_gap;
    let columns = (((graph.width - 2.0 * metrics.margin + metrics.row_gap) / pitch).floor()
        as usize)
        .clamp(1, independent.len());
    let independent_top = graph.height + metrics.row_gap - metrics.margin;
    let block = grid(
        &independent,
        columns,
        independent_top + INDEPENDENT_CAPTION,
        metrics,
    );
    graph.positions.extend(block.positions);
    graph.width = graph.width.max(block.width);
    graph.height = block.height;
    graph.independent_top = Some(independent_top);
    graph
}

fn grid<'a>(ids: &[&'a str], columns: usize, top: f64, metrics: Metrics) -> GraphLayout<'a> {
    let positions = ids
        .iter()
        .enumerate()
        .map(|(index, &id)| {
            let x = metrics.margin + (index % columns) as f64 * (metrics.width + metrics.row_gap);
            let y = top + (index / columns) as f64 * (metrics.card_height + metrics.row_gap);
            (id, Point { x, y })
        })
        .collect();
    let rows = ids.len().div_ceil(columns) as f64;
    let columns = columns as f64;
    GraphLayout {
        positions,
        paths: Vec::new(),
        width: (2.0 * metrics.margin + columns * metrics.width + (columns - 1.0) * metrics.row_gap)
            .max(330.0),
        height: (top
            + rows * metrics.card_height
            + (rows - 1.0) * metrics.row_gap
            + metrics.margin)
            .max(160.0),
        independent_top: None,
    }
}

#[derive(Default)]
struct Slot {
    layer: usize,
    real: bool,
    up: Vec<usize>,
    down: Vec<usize>,
    y: f64,
}

#[derive(Clone, Copy)]
enum Side {
    Up,
    Down,
    Both,
}

impl Slot {
    fn size(&self, metrics: Metrics) -> f64 {
        if self.real {
            metrics.card_height
        } else {
            metrics.lane
        }
    }

    fn neighbours(&self, side: Side) -> (&[usize], &[usize]) {
        match side {
            Side::Up => (&self.up, &[]),
            Side::Down => (&self.down, &[]),
            Side::Both => (&self.up, &self.down),
        }
    }
}

// The longest path from the sources defines each task's column. Stop the walk
// when revisiting a task so old plans with dependency cycles still render.
fn depth(
    id: usize,
    inputs: &[Vec<usize>],
    layer: &mut [Option<usize>],
    visiting: &mut [bool],
) -> usize {
    if let Some(layer) = layer[id] {
        return layer;
    }
    if visiting[id] {
        return 0;
    }
    visiting[id] = true;
    let value = inputs[id]
        .iter()
        .map(|&from| depth(from, inputs, layer, visiting) + 1)
        .max()
        .unwrap_or_default();
    visiting[id] = false;
    layer[id] = Some(value);
    value
}

fn layout_connected<'a>(
    ids: &[&'a str],
    edges: &[&'a GraphEdge<'a>],
    metrics: Metrics,
) -> GraphLayout<'a> {
    let slot_of: HashMap<_, _> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let endpoints: Vec<_> = edges
        .iter()
        .map(|edge| (slot_of[edge.from.as_ref()], slot_of[edge.to.as_ref()]))
        .collect();
    let mut inputs = vec![Vec::new(); ids.len()];
    let mut outputs = inputs.clone();
    for &(from, to) in &endpoints {
        inputs[to].push(from);
        outputs[from].push(to);
    }

    let mut layer = vec![None; ids.len()];
    let mut visiting = vec![false; ids.len()];
    for &id in ids {
        depth(slot_of[id], &inputs, &mut layer, &mut visiting);
    }
    let mut layer: Vec<_> = layer.into_iter().map(Option::unwrap_or_default).collect();
    for id in 0..ids.len() {
        if inputs[id].is_empty()
            && let Some(next) = outputs[id].iter().map(|&to| layer[to]).min()
        {
            // A source belongs next to its first consumer when no earlier edge needs it.
            layer[id] = layer[id].max(next.saturating_sub(1));
        }
    }
    // Repeated task IDs name the same card, as in the workbench's Map.
    let mut slots: Vec<_> = ids
        .iter()
        .map(|&id| Slot {
            layer: layer[slot_of[id]],
            real: true,
            ..Slot::default()
        })
        .collect();
    let mut chains = Vec::with_capacity(edges.len());
    for &(from, to) in &endpoints {
        let mut chain = Vec::new();
        if slots[to].layer > slots[from].layer {
            chain.push(from);
            for column in slots[from].layer + 1..slots[to].layer {
                chain.push(slots.len());
                slots.push(Slot {
                    layer: column,
                    ..Slot::default()
                });
            }
            chain.push(to);
            for pair in chain.windows(2) {
                slots[pair[1]].up.push(pair[0]);
                slots[pair[0]].down.push(pair[1]);
            }
        }
        chains.push(chain);
    }

    let mut columns = vec![
        Vec::new();
        slots
            .iter()
            .map(|slot| slot.layer + 1)
            .max()
            .unwrap_or_default()
    ];
    for (index, slot) in slots.iter().enumerate() {
        columns[slot.layer].push(index);
    }
    let order = order_columns(&slots, columns);
    vertical(&mut slots, &order, metrics);

    let pitch = metrics.width + metrics.column_gap;
    let left = |column: usize| metrics.margin + column as f64 * pitch;
    let point = |slot: usize| Point {
        x: left(slots[slot].layer),
        y: round(slots[slot].y - metrics.card_height / 2.0),
    };
    let positions: Vec<_> = ids.iter().map(|&id| (id, point(slot_of[id]))).collect();
    let mut out_ports = vec![0.0; edges.len()];
    let mut in_ports = vec![0.0; edges.len()];
    for slot in 0..ids.len() {
        let outgoing = chains
            .iter()
            .enumerate()
            .filter(|(_, chain)| chain.first() == Some(&slot))
            .map(|(edge, chain)| (edge, slots[chain[1]].y))
            .collect();
        spread(outgoing, &mut out_ports, slots[slot].y, metrics);
        let incoming = chains
            .iter()
            .enumerate()
            .filter(|(_, chain)| chain.last() == Some(&slot))
            .map(|(edge, chain)| (edge, slots[chain[chain.len() - 2]].y))
            .collect();
        spread(incoming, &mut in_ports, slots[slot].y, metrics);
    }
    let paths = edges
        .iter()
        .enumerate()
        .map(|(index, &edge)| {
            let chain = &chains[index];
            let d = if chain.is_empty() {
                let (from, to) = endpoints[index];
                let a = point(from);
                let b = point(to);
                let x = a.x + metrics.width;
                let y = tenth(a.y + metrics.card_height / 2.0);
                let ey = tenth(b.y + metrics.card_height / 2.0);
                format!(
                    "M {x} {y} C {} {y}, {} {ey}, {} {ey}",
                    x + 60.0,
                    b.x - 60.0,
                    b.x
                )
            } else {
                let mut x = left(slots[chain[0]].layer) + metrics.width;
                let mut y = out_ports[index];
                let mut d = format!("M {} {}", tenth(x), tenth(y));
                for &slot in &chain[1..chain.len() - 1] {
                    let lane = &slots[slot];
                    let start = left(lane.layer);
                    curve(&mut d, x, y, start, lane.y);
                    x = start + metrics.width;
                    y = lane.y;
                    let _ = write!(d, " L {} {}", tenth(x), tenth(y));
                }
                let end = left(slots[*chain.last().unwrap()].layer);
                curve(&mut d, x, y, end, in_ports[index]);
                d
            };
            GraphPath { edge, d }
        })
        .collect();
    let width = positions
        .iter()
        .map(|(_, point)| point.x + metrics.width + metrics.margin)
        .fold(330.0, f64::max);
    let height = slots
        .iter()
        .map(|slot| slot.y + slot.size(metrics) / 2.0 + metrics.margin)
        .fold(160.0, f64::max);
    GraphLayout {
        positions,
        paths,
        width: round(width),
        height: round(height),
        independent_top: None,
    }
}

fn round(value: f64) -> f64 {
    // Match the browser's existing Math.round rule for half steps.
    let lower = value.floor();
    if value - lower >= 0.5 {
        lower + 1.0
    } else if lower == 0.0 {
        0.0
    } else {
        lower
    }
}

fn tenth(value: f64) -> f64 {
    round(value * 10.0) / 10.0
}

fn curve(path: &mut String, x1: f64, y1: f64, x2: f64, y2: f64) {
    let bend = ((x2 - x1) / 2.0).max(24.0);
    let _ = write!(
        path,
        " C {} {}, {} {}, {} {}",
        tenth(x1 + bend),
        tenth(y1),
        tenth(x2 - bend),
        tenth(y2),
        tenth(x2),
        tenth(y2)
    );
}

fn spread(mut ends: Vec<(usize, f64)>, ports: &mut [f64], y: f64, metrics: Metrics) {
    ends.sort_by(|a, b| a.1.total_cmp(&b.1));
    let count = ends.len().saturating_sub(1) as f64;
    let step = (metrics.card_height * 0.6 / count.max(1.0)).min(14.0);
    for (index, (edge, _)) in ends.into_iter().enumerate() {
        ports[edge] = y + (index as f64 - count / 2.0) * step;
    }
}

fn vertical(slots: &mut [Slot], order: &[Vec<usize>], metrics: Metrics) {
    let separation = |a: &Slot, b: &Slot| {
        a.size(metrics) / 2.0
            + b.size(metrics) / 2.0
            + if a.real && b.real {
                metrics.row_gap
            } else {
                metrics.row_gap / 2.0
            }
    };
    for column in order {
        let mut y = 0.0;
        for (position, &index) in column.iter().enumerate() {
            if position > 0 {
                y += separation(&slots[column[position - 1]], &slots[index]);
            }
            slots[index].y = y;
        }
    }
    for side in [
        Side::Up,
        Side::Down,
        Side::Up,
        Side::Down,
        Side::Up,
        Side::Down,
        Side::Both,
        Side::Both,
    ] {
        for index in 0..order.len() {
            let column = if matches!(side, Side::Down) {
                &order[order.len() - index - 1]
            } else {
                &order[index]
            };
            let desired: Vec<_> = column
                .iter()
                .map(|&id| {
                    let slot = &slots[id];
                    let (a, b) = slot.neighbours(side);
                    if a.is_empty() && b.is_empty() {
                        slot.y
                    } else {
                        a.iter().chain(b).map(|&other| slots[other].y).sum::<f64>()
                            / (a.len() + b.len()) as f64
                    }
                })
                .collect();
            let weights: Vec<_> = column
                .iter()
                .map(|&id| if slots[id].real { 2.0 } else { 1.0 })
                .collect();
            let gaps: Vec<_> = column
                .windows(2)
                .map(|pair| separation(&slots[pair[0]], &slots[pair[1]]))
                .collect();
            for (&id, y) in column.iter().zip(separate(&desired, &weights, &gaps)) {
                slots[id].y = y;
            }
        }
    }
    let top = slots
        .iter()
        .map(|slot| slot.y - slot.size(metrics) / 2.0)
        .fold(0.0, f64::min);
    for slot in slots {
        slot.y += metrics.margin - top;
    }
}

fn ranks(order: &[Vec<usize>], rank: &mut [usize]) {
    for column in order {
        for (position, &slot) in column.iter().enumerate() {
            rank[slot] = position;
        }
    }
}

fn between(slots: &[Slot], column: &[usize], rank: &[usize]) -> usize {
    let pairs: Vec<_> = column
        .iter()
        .flat_map(|&slot| {
            slots[slot]
                .down
                .iter()
                .map(move |&next| (rank[slot], rank[next]))
        })
        .collect();
    let mut total = 0;
    for (index, &(a, b)) in pairs.iter().enumerate() {
        total += pairs[index + 1..]
            .iter()
            .filter(|&&(c, d)| (a < c && b > d) || (a > c && b < d))
            .count();
    }
    total
}

fn local_crossings(slots: &[Slot], order: &[Vec<usize>], rank: &[usize], column: usize) -> usize {
    let previous = if column > 0 {
        between(slots, &order[column - 1], rank)
    } else {
        0
    };
    let next = if column + 1 < order.len() {
        between(slots, &order[column], rank)
    } else {
        0
    };
    previous + next
}

/// Barycentre sweeps and adjacent swaps reduce crossings without moving tasks between columns.
fn order_columns(slots: &[Slot], mut order: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let mut rank = vec![0; slots.len()];
    let crossings = |order: &[Vec<usize>], rank: &mut [usize]| {
        ranks(order, rank);
        order
            .iter()
            .take(order.len().saturating_sub(1))
            .map(|column| between(slots, column, rank))
            .sum::<usize>()
    };
    let mut fewest = crossings(&order, &mut rank);
    let mut best = order.clone();
    for iteration in 0..12 {
        if fewest == 0 {
            break;
        }
        let downward = iteration % 2 == 0;
        for index in 1..order.len() {
            let column = if downward {
                index
            } else {
                order.len() - index - 1
            };
            ranks(&order, &mut rank);
            let value = |slot: usize| {
                let neighbours = if downward {
                    &slots[slot].up
                } else {
                    &slots[slot].down
                };
                if neighbours.is_empty() {
                    rank[slot] as f64
                } else {
                    neighbours
                        .iter()
                        .map(|&other| rank[other] as f64)
                        .sum::<f64>()
                        / neighbours.len() as f64
                }
            };
            order[column].sort_by(|&a, &b| value(a).total_cmp(&value(b)));
        }
        for _ in 0..4 {
            let mut improved = false;
            for column in 0..order.len() {
                for position in 0..order[column].len().saturating_sub(1) {
                    ranks(&order, &mut rank);
                    let before = local_crossings(slots, &order, &rank, column);
                    order[column].swap(position, position + 1);
                    ranks(&order, &mut rank);
                    if local_crossings(slots, &order, &rank, column) < before {
                        improved = true;
                    } else {
                        order[column].swap(position, position + 1);
                    }
                }
            }
            if !improved {
                break;
            }
        }
        let total = crossings(&order, &mut rank);
        if total < fewest {
            fewest = total;
            best.clone_from(&order);
        }
    }
    best
}

/// Weighted least squares with ordered minimum gaps. Subtract the cumulative
/// gaps, merge out-of-order blocks, and then restore the gaps.
fn separate(desired: &[f64], weights: &[f64], gaps: &[f64]) -> Vec<f64> {
    struct Block {
        value: f64,
        weight: f64,
        count: usize,
    }
    let offsets: Vec<_> = std::iter::once(0.0)
        .chain(gaps.iter().scan(0.0, |offset, &gap| {
            *offset += gap;
            Some(*offset)
        }))
        .collect();
    let mut blocks: Vec<Block> = Vec::new();
    for (index, &value) in desired.iter().enumerate() {
        blocks.push(Block {
            value: value - offsets[index],
            weight: weights[index],
            count: 1,
        });
        while blocks.len() > 1 && blocks[blocks.len() - 2].value > blocks[blocks.len() - 1].value {
            let last = blocks.pop().unwrap();
            let previous = blocks.last_mut().unwrap();
            previous.value = (previous.value * previous.weight + last.value * last.weight)
                / (previous.weight + last.weight);
            previous.weight += last.weight;
            previous.count += last.count;
        }
    }
    let mut placed = Vec::with_capacity(desired.len());
    for block in blocks {
        for _ in 0..block.count {
            placed.push(block.value + offsets[placed.len()]);
        }
    }
    placed
}
