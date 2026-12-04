use super::*;

fn order(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}
fn by_key(items: &mut [Value], key: &str) {
    items.sort_by(|a, b| order(s(&a[key]), s(&b[key])))
}
fn by_content(items: &mut [Value]) {
    items.sort_by_cached_key(|v| canonical_json(v).encode_utf16().collect::<Vec<_>>())
}
fn sorted(values: &Value) -> Vec<Value> {
    let mut values = rows(values).to_vec();
    values.sort_by(|a, b| order(s(a), s(b)));
    values.dedup();
    values
}
fn references(value: &Value) -> Vec<Value> {
    let mut items: Vec<_> = rows(value)
        .iter()
        .map(|v| pick(v, &["taskId", "taskDigest"]))
        .collect();
    by_key(&mut items, "taskId");
    items
}
fn obligations(tasks: &[Value], evidence: &mut routes::Evidence<'_>) -> Vec<Value> {
    let mut result = vec![];
    for n in tasks.iter().filter(|n| !advisory(&n["task"])) {
        let t = &n["task"];
        let id = s(&t["id"]);
        let p = proof(n);
        let refs = &p["references"];
        let conditions = references(&p["conditions"]);
        let status = evidence.status(id);
        let mut row = json!({
            "taskId": id,
            "taskDigest": task_version(t),
            "kind": t["kind"],
            "groupId": group(t),
            "recordedProof": status,
            "closed": evidence.settled(id,None),
            "conditions": conditions,
            "referenceCoverage": if refs["tasks"].is_array(){"available"}else{"missing"},
        });
        if !p.is_null() {
            let mut body = json!({"recordedProof":status,"conditions":conditions});
            if !refs.is_null() {
                copy(&mut body, refs, &["root", "scope"]);
                body["tasks"] = references(&refs["tasks"]).into();
                let mut inputs = rows(&refs["inputs"]).to_vec();
                by_content(&mut inputs);
                body["inputs"] = inputs.into()
            }
            row["evidenceDigest"] = digest(&body).into()
        }
        result.push(row);
    }
    by_key(&mut result, "taskId");
    result
}
fn goals(
    tasks: &[Value],
    view: &[Value],
    routes: &[Value],
    environment: &Value,
    obligations: &[Value],
) -> Vec<Value> {
    let nodes = nodes(tasks);
    let versions = versions(tasks);
    let inputs = |n: &Value| -> Vec<String> {
        rows(&n["task"]["dependsOn"])
            .iter()
            .map(s)
            .chain(
                routes
                    .iter()
                    .filter(|r| r["targetTaskId"] == n["task"]["id"])
                    .flat_map(route_inputs),
            )
            .map(str::to_owned)
            .collect()
    };
    let mut parents: HashMap<String, Vec<&str>> = HashMap::new();
    for n in tasks {
        for input in inputs(n) {
            add(parents.entry(input).or_default(), s(&n["task"]["id"]))
        }
    }
    let projection = continuation(
        view,
        &json!({"environmentDigest":environment,"proofRoutes":routes}),
    );
    let mut reports = vec![];
    for g in rows(&projection["goals"]) {
        let id = s(&g["taskId"]);
        let mut reachable = HashSet::new();
        let mut stack = vec![id.to_owned()];
        while let Some(id) = stack.pop() {
            if !reachable.insert(id.clone()) {
                continue;
            }
            if let Some(n) = nodes.get(id.as_str()) {
                stack.extend(inputs(n))
            }
        }
        let frontier = |values: &Value| {
            let mut seen = HashSet::new();
            let mut results = vec![];
            let mut stack: Vec<_> = rows(values).iter().map(s).collect();
            while let Some(id) = stack.pop() {
                if !reachable.contains(id) || !seen.insert(id) {
                    continue;
                }
                if nodes.get(id).is_none_or(|n| !advisory(&n["task"])) {
                    results.push(json!({"taskId":id,"taskDigest":versions.get(id)}))
                } else if let Some(ancestors) = parents.get(id) {
                    stack.extend(ancestors)
                }
            }
            by_key(&mut results, "taskId");
            results
        };
        let mut result = json!({
            "taskId": id,
            "taskDigest": versions.get(id),
            "closed": obligations.iter().any(|o|o["taskId"]==id && o["closed"]==true),
            "frontier": frontier(&g["frontier"]),
            "missingDependencies": sorted(&g["missingDependencies"]),
        });
        if let Some(a) = g["alternatives"].as_array() {
            let mut alternatives: Vec<_> = a
                .iter()
                .map(|r| {
                    json!({
                        "routeId": r["routeId"],
                        "frontier": frontier(&r["frontier"]),
                        "missingDependencies": sorted(&r["missingDependencies"]),
                        "parkedBy": sorted(&r["parkedBy"]),
                    })
                })
                .collect();
            by_key(&mut alternatives, "routeId");
            result["routeCombination"] = "any".into();
            result["alternatives"] = alternatives.into()
        }
        reports.push(result);
    }
    by_key(&mut reports, "taskId");
    reports
}
pub fn snapshot(tasks: &[Value], options: &Value) -> Value {
    let capacity: HashSet<_> = tasks
        .iter()
        .filter(|n| n["capacityExploration"].is_object())
        .map(|n| s(&n["task"]["id"]))
        .collect();
    let tasks: Vec<_> = tasks
        .iter()
        .filter(|n| !capacity.contains(s(&n["task"]["id"])))
        .cloned()
        .collect();
    let environment = &options["environmentDigest"];
    let mut evidence = routes::Evidence::new(&tasks, environment);
    let obligations = obligations(&tasks, &mut evidence);
    let routes = routes_for(&tasks, options);
    let view: Vec<_> = tasks
        .iter()
        .map(|n| {
            let mut row = n.clone();
            let task = &n["task"];
            if task["kind"] == "goal" {
                row["task"]["status"] = "active".into()
            }
            if !advisory(task)
                && n["status"] == "integrated"
                && !obligations
                    .iter()
                    .any(|o| o["taskId"] == task["id"] && o["closed"] == true)
            {
                row["status"] = "pending".into()
            }
            row
        })
        .collect();
    let goals = goals(&tasks, &view, &routes, environment, &obligations);
    let mut blockers = vec![];
    for b in rows(&options["blockers"])
        .iter()
        .filter(|b| !capacity.contains(s(&b["taskId"])))
    {
        let mut item = pick(
            b,
            &[
                "id",
                "taskId",
                "taskDigest",
                "groupId",
                "mechanism",
                "scope",
                "evidenceStatus",
                "basis",
                "status",
            ],
        );
        for key in ["routeId", "reopenedReason"] {
            if nonempty(&b[key]) {
                item[key] = b[key].clone()
            }
        }
        item["evidenceRefs"] = sorted(&b["evidenceRefs"]).into();
        let mut reopen = rows(&b["reopenOn"]).to_vec();
        by_content(&mut reopen);
        item["reopenOn"] = reopen.into();
        blockers.push(item)
    }
    by_key(&mut blockers, "id");
    let nodes = nodes(&tasks);
    let descriptions = routes::Evidence::new(&view, environment).describe(&routes, &view);
    let mut route_reports = rows(&descriptions["routes"]).to_vec();
    for r in &mut route_reports {
        for k in [
            "prerequisiteTaskIds",
            "remainingPrerequisiteTaskIds",
            "referenceCoverageMissing",
        ] {
            r[k] = sorted(&r[k]).into()
        }
        by_key(r["prerequisiteStatuses"].as_array_mut().unwrap(), "taskId");
        r["parkedBy"] = nodes
            .get(s(&r["targetTaskId"]))
            .map(|n| sorted(&n["parkedRoutes"][s(&r["routeId"])]))
            .unwrap_or_default()
            .into()
    }
    by_key(&mut route_reports, "routeId");
    let mut advisory: Vec<_> = tasks
        .iter()
        .filter(|n| advisory(&n["task"]))
        .map(|n| {
            let t = &n["task"];
            let mut item = json!({
                "taskId": t["id"],
                "taskDigest": task_version(t),
                "kind": t["kind"],
                "completed": n["status"]=="completed",
            });
            if n.get("finding")
                .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|v| !v.is_empty()))
            {
                item["findingDigest"] = digest(&n["finding"]).into()
            }
            item
        })
        .collect();
    by_key(&mut advisory, "taskId");
    let mut body = json!({
        "schema": "theoremos.obligation-snapshot.v1",
        "evidence": "recorded-not-replayed",
        "acceptance": "not-assessed",
        "obligations": obligations,
        "goals": goals,
        "blockers": blockers,
        "routes": route_reports,
        "advisory": advisory,
    });
    if nonempty(environment) {
        body["environmentDigest"] = environment.clone()
    }
    body["digest"] = digest(&body).into();
    body
}
