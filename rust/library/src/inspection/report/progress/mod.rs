//! Reconstruct advisory goal paths and the recorded mathematical frontier.
mod routes;
mod snapshot;
use super::*;
use std::collections::{HashMap, HashSet};

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn group(task: &Value) -> &str {
    task["groupId"].as_str().unwrap_or("main")
}
fn advisory(t: &Value) -> bool {
    matches!(t["kind"].as_str(), Some("research" | "sketch"))
}
fn proof(n: &Value) -> &Value {
    n.get("integratedCheck").unwrap_or(&n["proof"])
}
fn nodes(tasks: &[Value]) -> HashMap<&str, &Value> {
    tasks.iter().map(|n| (s(&n["task"]["id"]), n)).collect()
}
fn versions(tasks: &[Value]) -> HashMap<&str, String> {
    tasks
        .iter()
        .map(|n| (s(&n["task"]["id"]), task_version(&n["task"])))
        .collect()
}
fn name_matches(known: &Value, name: &Value) -> bool {
    known.as_str().is_some_and(|known| {
        known == name.as_str().unwrap_or("undefined")
            || known.ends_with(&format!(".{}", name.as_str().unwrap_or("undefined")))
    })
}
fn add<'a>(ids: &mut Vec<&'a str>, id: &'a str) {
    if !ids.contains(&id) {
        ids.push(id)
    }
}
fn route_inputs(r: &Value) -> impl DoubleEndedIterator<Item = &str> {
    rows(&r["prerequisiteTaskIds"])
        .iter()
        .map(s)
        .chain([s(&r["closingTaskId"])])
}
fn routes_for(tasks: &[Value], options: &Value) -> Vec<Value> {
    options["proofRoutes"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| {
            tasks
                .iter()
                .flat_map(|n| rows(&n["alternativeRoutes"]).iter().cloned())
                .collect()
        })
}
struct Graph<'a> {
    nodes: HashMap<&'a str, &'a Value>,
    versions: HashMap<&'a str, String>,
    status: HashMap<&'a str, &'static str>,
    settled: HashMap<&'a str, bool>,
    routes: &'a [Value],
}
impl<'a> Graph<'a> {
    fn new(tasks: &'a [Value], routes: &'a [Value], environment: &Value) -> Self {
        let nodes = nodes(tasks);
        let versions = versions(tasks);
        let status = nodes
            .iter()
            .map(|(&id, &n)| (id, proof_status(n, environment, &versions[id])))
            .collect();
        let mut g = Self {
            nodes,
            versions,
            status,
            settled: HashMap::new(),
            routes,
        };
        for n in tasks {
            g.settle(s(&n["task"]["id"]));
        }
        g
    }
    fn refs_current(&self, n: &Value) -> bool {
        rows(&proof(n)["references"]["tasks"]).iter().all(|r| {
            self.versions
                .get(s(&r["taskId"]))
                .is_none_or(|v| r["taskDigest"] == *v)
        })
    }
    fn alternatives(&self, id: &str) -> Vec<&'a Value> {
        self.routes
            .iter()
            .filter(|r| r["targetTaskId"] == id)
            .collect()
    }
    fn settle(&mut self, id: &'a str) -> bool {
        if let Some(&done) = self.settled.get(id) {
            return done;
        }
        let Some(&n) = self.nodes.get(id) else {
            return false;
        };
        self.settled.insert(id, false);
        let done = if advisory(&n["task"]) {
            let alternatives = self.alternatives(id);
            n["status"] == "completed"
                && rows(&n["task"]["dependsOn"])
                    .iter()
                    .all(|d| self.settle(s(d)))
                && (alternatives.is_empty()
                    || alternatives
                        .into_iter()
                        .any(|r| route_inputs(r).all(|d| self.settle(d))))
        } else {
            n["status"] == "integrated" && self.status[id] == "checked" && self.refs_current(n)
        };
        self.settled.insert(id, done);
        done
    }
    fn done(&self, id: &str) -> bool {
        self.settled.get(id) == Some(&true)
    }
    fn inputs(&self, n: &'a Value) -> Vec<&'a str> {
        let mut ids = vec![];
        for id in rows(&n["task"]["dependsOn"]).iter().map(s).chain(
            self.alternatives(s(&n["task"]["id"]))
                .into_iter()
                .flat_map(route_inputs),
        ) {
            add(&mut ids, id)
        }
        ids
    }
    fn checked_inputs(&self, n: &'a Value) -> Vec<&'a str> {
        self.inputs(n)
            .into_iter()
            .filter(|id| {
                self.nodes
                    .get(id)
                    .is_some_and(|n| n["task"]["kind"] == "lemma")
                    && self.done(id)
            })
            .collect()
    }
    fn open(
        &self,
        roots: impl DoubleEndedIterator<Item = &'a str>,
    ) -> (Vec<&'a str>, Vec<&'a str>) {
        let mut stack: Vec<_> = roots.rev().collect();
        let mut visited = HashSet::new();
        let (mut frontier, mut missing) = (vec![], vec![]);
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(n) = self.nodes.get(id) else {
                missing.push(id);
                continue;
            };
            if self.done(id) {
                continue;
            }
            let dependencies: Vec<_> = rows(&n["task"]["dependsOn"])
                .iter()
                .map(s)
                .filter(|id| !self.done(id))
                .collect();
            if dependencies.is_empty() {
                frontier.push(id)
            } else {
                stack.extend(dependencies.into_iter().rev())
            }
        }
        (frontier, missing)
    }
}
pub fn continuation(tasks: &[Value], options: &Value) -> Value {
    let routes = routes_for(tasks, options);
    let graph = Graph::new(tasks, &routes, &options["environmentDigest"]);
    let active = |n: &Value| {
        n["task"]["status"].as_str().unwrap_or("active") == "active"
            && options.get("groups").is_none_or(|groups| {
                rows(groups).iter().any(|g| {
                    g["group"]["id"] == group(&n["task"]) && g["group"]["status"] == "active"
                })
            })
    };
    let mut consumers: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in tasks {
        for id in graph.inputs(n) {
            consumers.entry(id).or_default().push(s(&n["task"]["id"]))
        }
    }
    let mut paths: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut frontier_goals: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut order = vec![];
    let mut goals = vec![];
    for goal in tasks
        .iter()
        .filter(|n| n["task"]["kind"] == "goal" && active(n))
    {
        let id = s(&goal["task"]["id"]);
        let mut reachable = vec![];
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(input) = stack.pop() {
            if !seen.insert(input) {
                continue;
            }
            reachable.push(input);
            paths.entry(input).or_default().push(id);
            if let Some(node) = graph.nodes.get(input) {
                stack.extend(graph.inputs(node).into_iter().rev())
            }
        }
        let (mut frontier, mut missing) = graph.open([id].into_iter());
        let mut alternatives = vec![];
        let mut route_frontier = vec![];
        let mut route_missing = vec![];
        let mut ready = false;
        for route in graph.alternatives(id) {
            let (open, absent) = if graph.done(id) {
                (vec![], vec![])
            } else {
                graph.open(route_inputs(route))
            };
            ready |= open.is_empty() && absent.is_empty();
            for &id in &open {
                add(&mut route_frontier, id)
            }
            for &id in &absent {
                add(&mut route_missing, id)
            }
            alternatives.push(json!({
                "routeId": route["id"],
                "frontier": open,
                "missingDependencies": absent,
                "parkedBy": rows(&goal["parkedRoutes"][s(&route["id"])]),
            }));
        }
        if !graph.done(id) && !alternatives.is_empty() && !ready {
            frontier.retain(|&input| input != id);
            for next in route_frontier {
                add(&mut frontier, next)
            }
            for next in route_missing {
                add(&mut missing, next)
            }
        }
        for &input in &frontier {
            if !frontier_goals.contains_key(input) {
                order.push(input)
            }
            frontier_goals.entry(input).or_default().push(id)
        }
        let mut result = json!({
            "taskId": id,
            "status": goal["status"],
            "recordedProof": graph.status[id],
            "frontier": frontier,
            "missingDependencies": missing,
            "checkedDependencies": reachable.iter().copied().filter(|&d|d!=id && graph.nodes.get(d).is_some_and(|n|n["task"]["kind"]=="lemma") && graph.done(d)).collect::<Vec<_>>(),
            "advisoryDependencies": reachable.iter().copied().filter(|&d|graph.nodes.get(d).is_some_and(|n|n["status"]=="completed" && advisory(&n["task"]))).collect::<Vec<_>>(),
        });
        if !alternatives.is_empty() {
            result["routeCombination"] = "any".into();
            result["alternatives"] = alternatives.into()
        }
        goals.push(result);
    }
    let frontier: Vec<_> = order
        .iter()
        .map(|id| {
            let n = graph.nodes[id];
            let mut result = json!({
                "taskId": id,
                "kind": n["task"]["kind"],
                "status": n["status"],
                "control": n["task"].get("status").cloned().unwrap_or("active".into()),
                "goalIds": frontier_goals[id],
                "attempts": n["attempts"],
                "checkedInputs": graph.checked_inputs(n),
            });
            if !rows(&n["routeParking"]).is_empty() {
                result["parkedBy"] = n["routeParking"].clone()
            }
            result
        })
        .collect();
    let mut reuse = vec![];
    let mut candidates = vec![];
    let mut unconnected = vec![];
    let mut missing = vec![];
    for n in tasks {
        let t = &n["task"];
        let id = s(&t["id"]);
        if t["kind"] == "lemma" && graph.done(id) {
            let mut proof_consumers = vec![];
            let mut statements = vec![];
            let mut conditional = vec![];
            let matches = |r: &Value| {
                let same = |file: &Value, name: &Value| {
                    r["file"] == *file && nonempty(name) && name_matches(&r["name"], name)
                };
                same(&t["proofPath"], &t["theoremName"])
                    || rows(&proof(n)["changes"])
                        .iter()
                        .any(|d| same(&d["file"], &d["name"]))
            };
            for consumer in tasks {
                let other = s(&consumer["task"]["id"]);
                let refs = &proof(consumer)["references"];
                if std::ptr::eq(n, consumer)
                    || !graph.refs_current(consumer)
                    || !rows(&refs["tasks"])
                        .iter()
                        .any(|r| r["taskId"] == id && r["taskDigest"] == graph.versions[id])
                {
                    continue;
                }
                let used = rows(&refs["proof"]).iter().any(&matches);
                let statement = rows(&refs["statement"]).iter().any(&matches);
                if !used && !statement {
                    continue;
                }
                if graph.status[other] == "conditional" && consumer["status"] == "conditional" {
                    conditional.push(other)
                } else if graph.done(other) && graph.status[other] == "checked" {
                    if used {
                        proof_consumers.push(other)
                    }
                    if statement {
                        statements.push(other)
                    }
                }
            }
            reuse.push(json!({
                "taskId": id,
                "plannedConsumers": consumers.get(id).cloned().unwrap_or_default(),
                "plannedGoalIds": paths.get(id).cloned().unwrap_or_default(),
                "proofConsumers": proof_consumers,
                "statementConsumers": statements,
                "conditionalConsumers": conditional,
            }));
        }
        let alternatives = graph.alternatives(id);
        if active(n)
            && n["status"] == "pending"
            && matches!(t["kind"].as_str(), Some("lemma" | "goal"))
            && paths.contains_key(id)
            && !graph.checked_inputs(n).is_empty()
            && rows(&t["dependsOn"]).iter().all(|d| graph.done(s(d)))
            && rows(&n["routeParking"]).is_empty()
            && (alternatives.is_empty()
                || alternatives.iter().any(|r| {
                    rows(&n["parkedRoutes"][s(&r["id"])]).is_empty()
                        && route_inputs(r).all(|d| graph.done(d))
                }))
        {
            candidates.push(id)
        }
        if active(n) && t["kind"] != "goal" && !paths.contains_key(id) {
            unconnected.push(id)
        }
        if graph.done(id)
            && matches!(t["kind"].as_str(), Some("lemma" | "goal"))
            && !proof(n)["references"]["tasks"].is_array()
        {
            missing.push(id)
        }
    }
    let mut result = json!({
        "evidence": "recorded-not-replayed",
        "goals": goals,
        "frontier": frontier,
        "reuse": reuse,
        "continuationCandidates": candidates,
        "unconnectedTasks": unconnected,
        "referenceCoverageMissing": missing,
    });
    if !routes.is_empty() {
        result["proofRoutes"] =
            routes::Evidence::new(tasks, &options["environmentDigest"]).describe(&routes, tasks)
    }
    result
}
pub use snapshot::snapshot;
