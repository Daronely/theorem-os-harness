use super::*;
use std::collections::HashMap;

fn dependencies<'a>(id: &str, nodes: &HashMap<&'a str, &'a Value>) -> HashSet<&'a str> {
    let mut result = HashSet::new();
    let mut stack = vec![nodes[id]];
    while let Some(node) = stack.pop() {
        for dep in list(&node["dependsOn"]).iter().map(s) {
            if result.insert(dep) {
                stack.push(nodes[dep])
            }
        }
    }
    result
}
pub(super) fn parse<'a>(
    value: Option<&'a Value>,
    tasks: &'a [Value],
    nodes: &HashMap<&'a str, &'a Value>,
    mut edges: HashMap<&'a str, Vec<&'a str>>,
) -> Result<Vec<Value>> {
    let Some(value) = value else {
        return Ok(vec![]);
    };
    let routes = value
        .as_array()
        .ok_or_else(|| exception("math_plan_invalid_proof_routes"))?;
    for (index, r) in routes.iter().enumerate() {
        if !keys_only(
            r,
            &["id", "targetTaskId", "closingTaskId", "prerequisiteTaskIds"],
        ) {
            return Err(problem_error(
                "math_plan_invalid_proof_route",
                json!({"index":index}),
                "A route has exactly id, targetTaskId, prerequisiteTaskIds and closingTaskId.",
            ));
        }
        let deps = &r["prerequisiteTaskIds"];
        if ["id", "targetTaskId", "closingTaskId"]
            .iter()
            .any(|k| !valid_id(&r[k]))
            || !deps
                .as_array()
                .is_some_and(|v| v.iter().all(valid_id) && unique(v).len() == v.len())
        {
            return Err(problem_error(
                "math_plan_invalid_proof_route",
                json!({"index":index,"routeId":valid_id(&r["id"]).then_some(&r["id"])}),
                "",
            ));
        }
        let target = s(&r["targetTaskId"]);
        let close = s(&r["closingTaskId"]);
        if nodes.get(target).is_none_or(|t| t["kind"] != "goal") {
            return Err(problem_error(
                "math_plan_invalid_proof_route_target",
                json!({"routeId":r["id"],"targetTaskId":target}),
                "The target must be a goal task.",
            ));
        }
        for id in std::iter::once(close).chain(list(deps).iter().map(s)) {
            if nodes.get(id).is_none_or(|t| t["kind"] != "lemma") {
                return Err(problem_error(
                    "math_plan_invalid_proof_route_input",
                    json!({"routeId":r["id"],"taskId":id}),
                    "Route inputs must be typed lemma tasks in this plan.",
                ));
            }
        }
        if nodes[close]["declaration"] == "definition" {
            return Err(problem_error(
                "math_plan_invalid_proof_route_input",
                json!({"routeId":r["id"],"taskId":close}),
                "A route closes with a typed proposition, not a definition.",
            ));
        }
        edges.get_mut(target).unwrap().push(close);
    }
    let mut ids = HashSet::new();
    let mut pairs = HashSet::new();
    for r in routes {
        if !ids.insert(s(&r["id"]))
            || !pairs.insert((s(&r["targetTaskId"]), s(&r["closingTaskId"])))
        {
            return Err(problem_error(
                "math_plan_duplicate_proof_route",
                json!({"routeId":r["id"]}),
                "",
            ));
        }
    }
    graph::check_edges(tasks, &edges, "math_plan_proof_route_cycle")?;
    for r in routes {
        let target = s(&r["targetTaskId"]);
        let close = s(&r["closingTaskId"]);
        let inputs = list(&r["prerequisiteTaskIds"]);
        let deps = dependencies(close, nodes);
        if let Some(missing) = inputs.iter().map(s).find(|id| !deps.contains(id)) {
            return Err(problem_error(
                "math_plan_proof_route_missing_prerequisite",
                json!({"routeId":r["id"],"taskId":missing}),
                "Each prerequisite must be a transitive dependency of the closing task.",
            ));
        }
        for id in std::iter::once(close).chain(inputs.iter().map(s)) {
            if id == target || dependencies(id, nodes).contains(target) {
                return Err(problem_error(
                    "math_plan_proof_route_cycle",
                    json!({"routeId":r["id"],"taskId":id}),
                    "",
                ));
            }
            if group(nodes[id]) != group(nodes[target]) && nodes[id]["sharing"] == "group" {
                return Err(problem_error(
                    "math_plan_proof_route_input_not_shared",
                    json!({"routeId":r["id"],"taskId":id}),
                    "",
                ));
            }
        }
    }
    Ok(routes.clone())
}
