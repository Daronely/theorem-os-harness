//! Historical route selection for research-gap admission. An archived receipt
//! can rank a route, but cannot supply a fresh in-process task acceptance.
use super::*;

struct Evidence<'a> {
    environment: Option<&'a str>,
    nodes: HashMap<&'a str, &'a Value>,
    checked: HashMap<&'a str, bool>,
    settled: HashMap<&'a str, bool>,
}
fn proof(node: &Value) -> &Value {
    node.get("integratedCheck").unwrap_or(&node["proof"])
}
fn verified(node: &Value) -> bool {
    let p = proof(node);
    let verification = &p["verification"];
    p["passed"] == true
        && p["taskDigest"] == task_version(&node["task"])
        && arr(&p["conditions"]).is_empty()
        && verification["status"] == "kernel_verified"
        && truthy(&verification["targetCommit"])
        && !arr(&verification["results"]).is_empty()
        && arr(&verification["results"]).iter().all(|receipt| {
            receipt["status"] == "kernel_verified"
                && receipt["targetCommit"] == verification["targetCommit"]
                && truthy(&receipt["receiptId"])
        })
}
fn inputs(route: &Value) -> impl Iterator<Item = &str> {
    arr(&route["prerequisiteTaskIds"])
        .iter()
        .chain([&route["closingTaskId"]])
        .filter_map(Value::as_str)
}
impl<'a> Evidence<'a> {
    fn new(nodes: &[&'a Value]) -> Self {
        Self {
            environment: None,
            nodes: nodes
                .iter()
                .filter_map(|&n| Some((n["task"]["id"].as_str()?, n)))
                .collect(),
            checked: HashMap::new(),
            settled: HashMap::new(),
        }
    }
    // A supplied environment also binds every referenced proof to that historical run.
    fn checked(&mut self, id: &'a str) -> bool {
        if let Some(&cached) = self.checked.get(id) {
            return cached;
        }
        self.checked.insert(id, false);
        let Some(&node) = self.nodes.get(id) else {
            return false;
        };
        let task = &node["task"];
        let p = proof(node);
        let refs = p.get("references");
        let receipts = arr(&p["verification"]["results"]);
        if !verified(node)
            || receipts.iter().any(|receipt| {
                if receipt["receiptId"].as_str().is_none_or(str::is_empty) {
                    return true;
                }
                [
                    ("proofPath", &task["proofPath"]),
                    ("theoremName", &task["theoremName"]),
                    ("statementHash", &p["taskDigest"]),
                    ("leanStatementHash", &p["taskDigest"]),
                ]
                .iter()
                .any(|(key, expected)| receipt.get(key).is_some_and(|v| v != *expected))
            })
        {
            return false;
        }
        if let Some(environment) = self.environment {
            let observed = p["projection"]
                .get("environmentDigest")
                .or_else(|| refs.and_then(|v| v.get("environmentDigest")));
            if observed.and_then(Value::as_str) != Some(environment) || refs.is_none() {
                return false;
            }
        }
        if let Some(refs) = refs {
            let Some(name) = refs["root"]["name"].as_str() else {
                return false;
            };
            let theorem = task["theoremName"].as_str().unwrap_or("undefined");
            if refs["scope"] == "statement"
                || refs["root"]["file"] != task["proofPath"]
                || !(name == theorem || name.ends_with(&format!(".{theorem}")))
            {
                return false;
            }
        }
        if let Some(projection) = p.get("projection")
            && (["environmentDigest", "problemReceiptDigest", "sourceDigest"]
                .iter()
                .any(|k| projection[k].as_str().is_none_or(str::is_empty))
                || refs.is_some_and(|r| r["environmentDigest"] != projection["environmentDigest"]))
        {
            return false;
        }
        let bound = refs.and_then(|r| r.get("tasks"));
        if !arr(&task["dependsOn"]).is_empty() && bound.is_none() {
            return false;
        }
        let ok = bound.is_none_or(|refs| {
            arr(refs).iter().all(|reference| {
                let Some(id) = reference["taskId"].as_str() else {
                    return false;
                };
                self.nodes
                    .get(id)
                    .is_some_and(|n| reference["taskDigest"] == task_version(&n["task"]))
                    && self.checked(id)
            })
        });
        self.checked.insert(id, ok);
        ok
    }
    fn settled(&mut self, id: &'a str) -> bool {
        if let Some(&cached) = self.settled.get(id) {
            return cached;
        }
        self.settled.insert(id, false);
        let Some(&node) = self.nodes.get(id) else {
            return false;
        };
        let task = &node["task"];
        let ok = if super::admission::advisory(task) {
            let routes = arr(&node["alternativeRoutes"]);
            node["status"] == "completed"
                && arr(&task["dependsOn"])
                    .iter()
                    .all(|v| v.as_str().is_some_and(|id| self.settled(id)))
                && (routes.is_empty()
                    || routes.iter().any(|r| {
                        arr(&node["parkedRoutes"][r["id"].as_str().unwrap()]).is_empty()
                            && inputs(r).all(|id| self.settled(id))
                    }))
        } else {
            node["status"] == "integrated"
                && verified(node)
                && arr(&proof(node)["references"]["tasks"]).iter().all(|r| {
                    self.nodes
                        .get(r["taskId"].as_str().unwrap())
                        .is_none_or(|n| r["taskDigest"] == task_version(&n["task"]))
                })
        };
        self.settled.insert(id, ok);
        ok
    }
    fn rank(&mut self, node: &Value, route: &'a Value) -> (bool, bool, bool, bool, bool) {
        let mut pending = inputs(route).collect::<Vec<_>>();
        let checked = |e: &mut Self, id: &'a str| {
            e.nodes.get(id).is_some_and(|n| n["status"] == "integrated") && e.checked(id)
        };
        let closing_checked = checked(self, route["closingTaskId"].as_str().unwrap());
        let any_checked = closing_checked || pending.iter().any(|id| checked(self, id));
        let mut visited = HashSet::new();
        let mut blocked = false;
        let mut running = false;
        while let Some(id) = pending.pop() {
            if !visited.insert(id) {
                continue;
            }
            let Some(&input) = self.nodes.get(id) else {
                blocked = true;
                continue;
            };
            if self.settled(id) {
                continue;
            }
            blocked |= input["status"] == "blocked"
                || !arr(&input["routeParking"]).is_empty()
                || input["task"].get("status").is_some_and(|s| s != "active");
            running |= input["status"] == "running";
            pending.extend(
                arr(&input["task"]["dependsOn"])
                    .iter()
                    .filter_map(Value::as_str),
            );
        }
        (
            blocked,
            !closing_checked,
            !any_checked,
            running,
            route["id"] != node["assignment"]["routeId"],
        )
    }
    fn route(&mut self, node: &'a Value) -> Option<&'a Value> {
        let routes = arr(&node["alternativeRoutes"]);
        let assigned = routes
            .iter()
            .find(|r| r["id"] == node["assignment"]["routeId"]);
        if assigned.is_some() && node["status"] != "pending" {
            return assigned;
        }
        routes
            .iter()
            .filter(|r| arr(&node["parkedRoutes"][r["id"].as_str().unwrap()]).is_empty())
            .map(|r| (self.rank(node, r), r))
            .min_by_key(|(rank, _)| *rank)
            .map(|(_, r)| r)
    }
}
/// An original goal closes only when its recorded integrated check and referenced tasks are current.
pub fn closed_goals(state: &Value) -> HashSet<String> {
    let tasks: Vec<_> = arr(&state["cooperation"]["tasks"])
        .iter()
        .filter(|n| n.get("capacityExploration").is_none())
        .collect();
    let mut evidence = Evidence::new(&tasks);
    evidence.environment = state["environmentDigest"]
        .as_str()
        .filter(|v| !v.is_empty());
    fn closed<'a>(e: &mut Evidence<'a>, id: &'a str, seen: &mut HashSet<&'a str>) -> bool {
        let Some(&node) = e.nodes.get(id) else {
            return false;
        };
        if !seen.insert(id)
            || node["status"] != "integrated"
            || node.get("integratedCheck").is_none()
            || !e.checked(id)
        {
            return false;
        }
        let ok = arr(&node["integratedCheck"]["references"]["tasks"])
            .iter()
            .all(|t| t["taskId"].as_str().is_some_and(|id| closed(e, id, seen)));
        seen.remove(id);
        ok
    }
    tasks
        .into_iter()
        .filter(|n| n["task"]["kind"] == "goal")
        .filter_map(|n| n["task"]["id"].as_str())
        .filter(|id| closed(&mut evidence, id, &mut HashSet::new()))
        .map(str::to_owned)
        .collect()
}

pub(super) fn complete_dependencies(
    source: &Value,
    target: Option<&Value>,
    nodes: &[&Value],
) -> bool {
    let mut evidence = Evidence::new(nodes);
    let id = source["id"].as_str().unwrap_or("");
    let mut pending = arr(&source["dependsOn"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    if let Some(&record) = evidence.nodes.get(id)
        && std::ptr::eq(&record["task"], source)
        && let Some(route) = evidence.route(record)
    {
        pending.extend(inputs(route))
    }
    if let Some(target) = target.and_then(Value::as_str) {
        pending.push(target)
    }
    let mut seen = HashSet::from([id]);
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(&record) = evidence.nodes.get(id) else {
            return false;
        };
        pending.extend(
            arr(&record["task"]["dependsOn"])
                .iter()
                .filter_map(Value::as_str),
        );
        if let Some(route) = evidence.route(record) {
            pending.extend(inputs(route))
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dependency_in_selected_nested_route_invalidates_gap() {
        let nodes = [
            json!({"task":{"id":"research","kind":"research","dependsOn":["goal"]},"status":"completed"}),
            json!({"task":{"id":"goal","kind":"goal","dependsOn":[]},"status":"pending","alternativeRoutes":[
              {"id":"broken","closingTaskId":"missing","prerequisiteTaskIds":[]},
              {"id":"available","closingTaskId":"lemma","prerequisiteTaskIds":[]}
            ]}),
            json!({"task":{"id":"lemma","kind":"lemma","dependsOn":[]},"status":"pending"}),
        ];
        let refs = nodes.iter().collect::<Vec<_>>();
        assert!(complete_dependencies(&nodes[0]["task"], None, &refs));
        let mut parked = nodes.clone();
        parked[1]["parkedRoutes"] = json!({"available":["blocker"]});
        assert!(!complete_dependencies(
            &parked[0]["task"],
            None,
            &parked.iter().collect::<Vec<_>>()
        ));
        let mut assigned = nodes;
        assigned[1]["status"] = json!("running");
        assigned[1]["assignment"] = json!({"routeId":"broken"});
        assert!(!complete_dependencies(
            &assigned[0]["task"],
            None,
            &assigned.iter().collect::<Vec<_>>()
        ));
    }
}
