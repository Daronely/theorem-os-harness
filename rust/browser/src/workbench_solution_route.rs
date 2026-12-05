mod evidence;

use js_sys::{Date, Function};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Input {
    id: String,
    title: Option<String>,
    locale: String,
    roadmap: Roadmap,
    problem: Option<Value>,
    names: HashMap<String, String>,
    target_types: HashMap<String, String>,
    targets: Vec<String>,
    plans: Vec<Value>,
    steps: Vec<Value>,
    deliveries: Vec<Value>,
    guidance: Vec<Value>,
    task_details: Option<Vec<Value>>,
    proof_routes: Option<Vec<Value>>,
    coverage: Option<Value>,
}

#[derive(Deserialize)]
struct Roadmap {
    nodes: Vec<Value>,
    edges: Vec<Value>,
    partial: bool,
}

struct Labels<'a>(&'a Function);

impl Labels<'_> {
    fn text(&self, key: &str) -> String {
        self.0
            .call1(&JsValue::UNDEFINED, &JsValue::from_str(key))
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| key.to_owned())
    }

    fn attempt(&self, number: &Value) -> String {
        let value = number.as_f64().map(JsValue::from_f64).unwrap_or_default();
        self.0
            .call2(&JsValue::UNDEFINED, &JsValue::from_str("第 {0} 次"), &value)
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| format!("第 {number} 次"))
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn strings(value: &Value, separator: &str) -> String {
    list(value)
        .iter()
        .map(text)
        .collect::<Vec<_>>()
        .join(separator)
}

fn task_id(raw: &str) -> String {
    format!("task:{raw}")
}

fn at(value: &Value) -> Option<String> {
    let millis = value.as_f64()?;
    Some(Date::new(&JsValue::from_f64(millis)).to_iso_string().into())
}

fn node(id: &str, kind: &str, title: &str, status: &str) -> Value {
    json!({ "id": id, "kind": kind, "title": title, "status": status, "sections": [] })
}

fn sections<'a>(node: &'a mut Value, labels: &'a Labels<'a>) -> Sections<'a> {
    Sections {
        items: node["sections"]
            .as_array_mut()
            .expect("route sections array"),
        labels,
    }
}

struct Sections<'a> {
    items: &'a mut Vec<Value>,
    labels: &'a Labels<'a>,
}

impl Sections<'_> {
    fn add(&mut self, label: &str, text: &str, code: bool) {
        if !text
            .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .is_empty()
        {
            let title = self.labels.text(label);
            self.push(&title, text, code);
        }
    }

    fn push(&mut self, title: &str, text: &str, code: bool) {
        let mut entry = json!({"title": title, "text": text});
        if code {
            entry["code"] = true.into();
        }
        self.items.push(entry);
    }
}

fn optional(node: &mut Value, key: &str, value: &Value) {
    if !value.is_null() {
        node[key] = value.clone();
    }
}

fn action(labels: &Labels<'_>, label: &str, target: &str) -> Value {
    json!({ "label": labels.text(label), "target": target })
}

fn record_action(labels: &Labels<'_>, index: usize, source: bool) -> Value {
    let label = if source {
        "打开这一版源码"
    } else {
        "打开保存记录"
    };
    action(labels, label, &format!("step:{index}"))
}

fn timestamp(node: &mut Value, value: &Value) {
    if let Some(at) = at(value) {
        node["at"] = at.into();
    }
}

#[derive(Default)]
struct RouteGraph {
    nodes: Vec<Value>,
    node_positions: HashMap<String, usize>,
    edges: Vec<Value>,
    edge_ids: HashSet<(String, String, String)>,
    lane_positions: HashMap<String, usize>,
    lanes: Vec<Vec<(String, String)>>,
}

impl RouteGraph {
    fn add(&mut self, node: Value) {
        let id = text(&node["id"]);
        if !self.node_positions.contains_key(id) {
            self.node_positions.insert(id.to_owned(), self.nodes.len());
            self.nodes.push(node);
        }
    }

    fn connect(&mut self, from: &str, to: &str, kind: &str) {
        if from != to
            && self.node_positions.contains_key(from)
            && self.node_positions.contains_key(to)
            && self
                .edge_ids
                .insert((from.to_owned(), to.to_owned(), kind.to_owned()))
        {
            self.edges
                .push(json!({ "from": from, "to": to, "kind": kind }));
        }
    }

    fn attach(&mut self, mut node: Value, parent: &str) {
        let parent = if self.node_positions.contains_key(parent) {
            parent
        } else {
            "problem"
        };
        let id = text(&node["id"]).to_owned();
        let timestamp = text(&node["at"]).to_owned();
        let edge = if node["kind"] == "decision" {
            "decision"
        } else {
            "evidence"
        };
        node["parentId"] = parent.into();
        self.add(node);
        let position = self
            .lane_positions
            .entry(parent.to_owned())
            .or_insert_with(|| {
                self.lanes.push(Vec::new());
                self.lanes.len() - 1
            });
        self.lanes[*position].push((id.clone(), timestamp));
        self.connect(parent, &id, edge);
    }

    fn sequence(&mut self) {
        for mut lane in std::mem::take(&mut self.lanes) {
            lane.sort_by(|a, b| a.1.cmp(&b.1));
            for pair in lane.windows(2) {
                self.connect(&pair[0].0, &pair[1].0, "sequence");
            }
        }
    }
}

struct PlanHistory<'a> {
    active: HashMap<&'a str, &'a Value>,
    active_order: Vec<&'a str>,
    recorded: HashMap<&'a str, &'a Value>,
    snapshots: HashMap<&'a str, &'a Value>,
    latest_routes: &'a [Value],
}

impl<'a> PlanHistory<'a> {
    fn new(plans: &'a [Value]) -> Self {
        let mut ordered: Vec<_> = plans.iter().collect();
        ordered.sort_by_key(|plan| plan["observation"].as_u64().unwrap_or_default());
        let mut history = Self {
            active: HashMap::new(),
            active_order: Vec::new(),
            recorded: HashMap::new(),
            snapshots: HashMap::new(),
            latest_routes: ordered
                .last()
                .map_or(&[], |plan| list(&plan["proofRoutes"])),
        };
        for plan in ordered {
            let added = list(&plan["added"]);
            let changed = list(&plan["changed"]);
            let removed = list(&plan["removed"]);
            for item in added
                .iter()
                .chain(
                    changed
                        .iter()
                        .flat_map(|change| [&change["before"], &change["after"]]),
                )
                .chain(removed)
            {
                history.recorded.insert(text(&item["id"]), item);
                if let Some(digest) = item["taskDigest"]
                    .as_str()
                    .filter(|digest| !digest.is_empty())
                {
                    history.snapshots.insert(digest, item);
                }
            }
            for item in added
                .iter()
                .chain(changed.iter().map(|change| &change["after"]))
            {
                let id = text(&item["id"]);
                if history.active.insert(id, item).is_none() {
                    history.active_order.push(id);
                }
            }
            for item in removed {
                let id = text(&item["id"]);
                if history.active.remove(id).is_some() {
                    history.active_order.retain(|key| *key != id);
                }
            }
        }
        history
    }

    fn task(&self, id: &str) -> &Value {
        self.active
            .get(id)
            .or_else(|| self.recorded.get(id))
            .copied()
            .unwrap_or(&Value::Null)
    }
}

fn indexed(items: &[Value]) -> HashMap<&str, &Value> {
    items.iter().map(|item| (text(&item["id"]), item)).collect()
}

fn first<'a>(values: &[&'a Value]) -> &'a Value {
    values
        .iter()
        .copied()
        .find(|value| !value.is_null())
        .unwrap_or(&Value::Null)
}

fn roadmap_nodes(
    graph: &mut RouteGraph,
    input: &Input,
    history: &PlanHistory<'_>,
    labels: &Labels<'_>,
) {
    let details = indexed(input.task_details.as_deref().unwrap_or_default());
    let guidance: HashMap<_, _> = input
        .guidance
        .iter()
        .map(|item| (format!("guidance:{}", text(&item["id"])), item))
        .collect();
    let problem = input.problem.as_ref().unwrap_or(&Value::Null);
    for roadmap in &input.roadmap.nodes {
        let raw_kind = text(&roadmap["kind"]);
        let kind = match raw_kind {
            "guidance" => "decision",
            "evaluation" => "acceptance",
            "end" => "outcome",
            other => other,
        };
        let status = match text(&roadmap["status"]) {
            known @ ("passed" | "failed" | "conditional" | "running" | "pending" | "human") => {
                known
            }
            _ => "recorded",
        };
        let id = text(&roadmap["id"]);
        let task = text(&roadmap["taskId"]);
        let mut node = node(id, kind, text(&roadmap["title"]), status);
        optional(&mut node, "taskId", &roadmap["taskId"]);
        timestamp(&mut node, &roadmap["at"]);
        let note = if raw_kind == "guidance" {
            guidance.get(id).copied()
        } else {
            None
        };
        let summary = match raw_kind {
            "task" => first(&[
                &roadmap["statement"],
                &roadmap["type"],
                &roadmap["objective"],
            ]),
            "problem" => &problem["statement"],
            _ => first(&[
                note.map_or(&Value::Null, |item| &item["text"]),
                &roadmap["detail"],
            ]),
        };
        optional(&mut node, "summary", summary);
        let mut sections = sections(&mut node, labels);
        match raw_kind {
            "task" => {
                let item = history.task(task);
                let detail = details.get(task).copied().unwrap_or(&Value::Null);
                let field = |key: &str| first(&[&detail[key], &item[key]]);
                sections.add("Lean 名称", text(&roadmap["theoremName"]), true);
                sections.add("要解决的问题", text(field("objective")), false);
                sections.add("数学陈述", text(field("informalStatement")), false);
                sections.add("Lean 声明", text(field("type")), true);
                sections.add("前提", &strings(field("premises"), "\n"), false);
                sections.add("推导思路", text(field("informalProof")), false);
                sections.add("参考资料", &strings(field("citations"), "\n"), false);
                sections.add(
                    "研究所服务的目标",
                    &strings(&item["consumerGoalIds"], "\n"),
                    false,
                );
                sections.add("研究发现", text(&detail["finding"]), false);
                sections.add("最近的反馈", text(&detail["feedback"]), false);
                if text(&detail["type"]).is_empty() && text(&item["type"]).is_empty() {
                    sections.add("Lean 声明", text(&roadmap["type"]), true);
                }
            }
            "problem" => {
                sections.add("原题", text(&problem["statement"]), false);
                sections.add("完整目标", text(&problem["formalStatement"]), true);
                sections.add("假设", &strings(&problem["assumptions"], "\n"), false);
                sections.add("要证明的目标", &input.targets.join("\n"), true);
            }
            _ => {
                if let Some(note) = note {
                    sections.add("你的指导", text(&note["text"]), false);
                    sections.add("投递状态", text(&roadmap["detail"]), false);
                    sections.add("接收者", &strings(&note["deliveredTo"], "\n"), false);
                    sections.add("针对的任务版本", text(&note["taskRef"]["version"]), true);
                } else {
                    sections.add("保存的状态", text(&roadmap["detail"]), false);
                }
            }
        }
        if let Some(index) = list(&roadmap["stepIndexes"]).last().and_then(Value::as_u64) {
            node["action"] = record_action(labels, index as usize, false);
        } else if !task.is_empty() {
            node["action"] = action(labels, "打开任务记录", &task_id(task));
        }
        graph.add(node);
    }

    // Keep original targets visible when a run never produced a plan.
    let owner = if graph.node_positions.contains_key("plan") {
        "plan"
    } else {
        "problem"
    };
    for target in &input.targets {
        if input
            .roadmap
            .nodes
            .iter()
            .any(|node| node["theoremName"] == *target)
        {
            continue;
        }
        let id = format!("target:{target}");
        let title = target.rsplit('.').next().unwrap_or(target);
        let mut node = node(&id, "task", title, "pending");
        let mut sections = sections(&mut node, labels);
        sections.add("目标", target, true);
        if let Some(source_type) = input.target_types.get(target) {
            sections.add("Lean 声明", source_type, true);
        }
        graph.add(node);
        graph.connect(owner, &id, "sequence");
    }
    for edge in &input.roadmap.edges {
        let kind = text(&edge["kind"]);
        if matches!(kind, "integration" | "guidance") && edge["active"] != true {
            continue;
        }
        let kind = match kind {
            "assignment" | "flow" => "sequence",
            "guidance" => "decision",
            other => other,
        };
        graph.connect(text(&edge["from"]), text(&edge["to"]), kind);
    }
    for id in &history.active_order {
        for goal in list(&history.active[id]["consumerGoalIds"]) {
            graph.connect(&task_id(id), &task_id(text(goal)), "reference");
        }
    }
}

fn name<'a>(names: &'a HashMap<String, String>, id: &'a str) -> &'a str {
    names.get(id).map_or(id, String::as_str)
}

#[wasm_bindgen]
pub fn build_workbench_solution_route(
    input: &str,
    translate: &Function,
) -> Result<String, JsValue> {
    let input: Input =
        serde_json::from_str(input).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let labels = Labels(translate);
    let history = PlanHistory::new(&input.plans);
    let mut graph = RouteGraph::default();
    roadmap_nodes(&mut graph, &input, &history, &labels);
    evidence::add(&mut graph, &input, &history, &labels);
    for route in input
        .proof_routes
        .as_deref()
        .unwrap_or(history.latest_routes)
    {
        let target = task_id(text(&route["targetTaskId"]));
        let closing = text(&route["closingTaskId"]);
        if let Some(&index) = graph.node_positions.get(&target) {
            let prerequisites = list(&route["prerequisiteTaskIds"])
                .iter()
                .map(|id| name(&input.names, text(id)))
                .collect::<Vec<_>>()
                .join(" + ");
            let description = format!(
                "{}\n{}\n→ {}",
                text(&route["id"]),
                prerequisites,
                name(&input.names, closing)
            );
            sections(&mut graph.nodes[index], &labels).add("备选证明路线", &description, false);
        }
        // A planned alternative is a reference until a checked integration uses it.
        graph.connect(&task_id(closing), &target, "reference");
    }
    graph.sequence();
    let mut result = json!({
        "schema": "theoremos.solution-route.v1", "id": input.id,
        "title": input.title.unwrap_or_else(|| labels.text("解题路线图")), "locale": input.locale,
        "basis": "recorded", "nodes": graph.nodes, "edges": graph.edges, "initial": "problem",
    });
    let coverage = input.coverage.as_ref().unwrap_or(&Value::Null);
    if input.roadmap.partial || coverage["sources"] == "partial" || coverage["checks"] == "partial"
    {
        result["partial"] = true.into();
    }
    Ok(result.to_string())
}
