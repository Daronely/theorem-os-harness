use super::*;
use serde_json::Map;
use std::collections::HashMap;

fn invalid(detail: Value) -> Value {
    problem_error(
        "math_plan_goal_path_invalid",
        detail,
        r#"Use "goalPath":{"adopt":["CANDIDATE_ID"],"decline":[{"taskId":"STALLED_INPUT","reason":"..."}]} beside baseVersion."#,
    )
}

fn conflict(candidate: &Value, field: &str) -> Value {
    problem_error(
        "math_plan_goal_path_conflict",
        json!({"candidateId":candidate["id"],"field":field}),
        "The revision sets this field differently from the adopted candidate; drop one.",
    )
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    list(value).iter().filter_map(Value::as_str)
}

fn task_id(task: &Value) -> &str {
    s(&task["id"])
}

fn task_by_id<'a>(tasks: &'a [Value], id: &str) -> Option<&'a Value> {
    tasks.iter().find(|task| task_id(task) == id)
}

fn sorted_items(value: &Value, deduplicate: bool) -> Value {
    let Some(items) = value.as_array() else {
        return value.clone();
    };
    let mut items = if deduplicate {
        unique(items)
    } else {
        items.clone()
    };
    // Dependencies and premises are strings. JS sorts them by UTF-16 code units.
    items.sort_by(|a, b| s(a).encode_utf16().cmp(s(b).encode_utf16()));
    items.into()
}

fn task_contract(task: Option<&Value>) -> Value {
    let Some(task) = task else { return Value::Null };
    let mut contract = pick(task, &["kind", "type", "declaration", "family"]);
    if let Some(text) = task["type"].as_str() {
        contract["type"] = trim(text).into();
    }
    for key in ["dependsOn", "premises"] {
        contract[key] = if task[key].is_null() {
            json!([])
        } else {
            sorted_items(&task[key], true)
        };
    }
    contract["conditional"] = (task["conditional"] == true).into();
    contract
}

fn route_contracts(routes: &Value, related: &HashSet<&str>) -> Vec<String> {
    let mut result = list(routes)
        .iter()
        .filter(|r| {
            r["targetTaskId"]
                .as_str()
                .is_some_and(|id| related.contains(id))
        })
        .map(|r| {
            let mut contract = pick(r, &["targetTaskId", "closingTaskId", "prerequisiteTaskIds"]);
            if r["prerequisiteTaskIds"].is_array() {
                contract["prerequisiteTaskIds"] = sorted_items(&r["prerequisiteTaskIds"], false);
            }
            canonical_json(&contract)
        })
        .collect::<Vec<_>>();
    result.sort();
    result
}

fn feasibility(task: Option<&Value>, groups: &Value, related: &HashSet<&str>) -> bool {
    let Some(task) = task else {
        return false;
    };
    let active = |item: &Value| item["status"].is_null() || item["status"] == "active";
    if !advisory(task)
        || task["reviewScope"] != "feasibility"
        || !active(task)
        || !strings(&task["dependsOn"]).any(|dep| related.contains(dep))
    {
        return false;
    }
    let items = list(groups);
    if items.is_empty() {
        return group(task) == "main";
    }
    items.iter().any(|g| g["id"] == group(task) && active(g))
}

fn applied_revision(candidate: &Value, stalled: &[&Value], base: &Value, expanded: &Value) -> bool {
    let task = s(&candidate["taskId"]);
    let previous = list(&base["tasks"]);
    let next = list(&expanded["tasks"]);
    let mut inputs: HashMap<&str, Vec<&str>> = previous
        .iter()
        .map(|t| (task_id(t), strings(&t["dependsOn"]).collect()))
        .collect();
    for route in list(&base["proofRoutes"]) {
        let deps = inputs.entry(s(&route["targetTaskId"])).or_default();
        deps.push(s(&route["closingTaskId"]));
        deps.extend(strings(&route["prerequisiteTaskIds"]));
    }
    let mut path = HashSet::new();
    let mut queue: Vec<&str> = stalled
        .iter()
        .filter(|g| {
            list(&g["frontier"])
                .iter()
                .any(|entry| entry["taskId"] == task)
        })
        .map(|g| s(&g["taskId"]))
        .collect();
    while let Some(id) = queue.pop() {
        if path.insert(id)
            && let Some(deps) = inputs.get(id)
        {
            queue.extend(deps);
        }
    }
    // Follow consumers of the stalled input only within its original goal's argument.
    let mut related = HashSet::from([task]);
    queue.push(task);
    while let Some(id) = queue.pop() {
        let parent = families::parent(previous, id).map(task_id);
        for consumer in previous.iter().map(task_id).filter(|id| path.contains(id)) {
            if (inputs.get(consumer).is_some_and(|deps| deps.contains(&id))
                || Some(consumer) == parent)
                && related.insert(consumer)
            {
                queue.push(consumer);
            }
        }
    }
    if related
        .iter()
        .any(|id| task_contract(task_by_id(previous, id)) != task_contract(task_by_id(next, id)))
    {
        return true;
    }
    if route_contracts(&base["proofRoutes"], &related)
        != route_contracts(&expanded["proofRoutes"], &related)
    {
        return true;
    }
    next.iter().any(|item| {
        let old = task_by_id(previous, task_id(item));
        feasibility(Some(item), &expanded["groups"], &related)
            && (!feasibility(old, &base["groups"], &related)
                || task_contract(old) != task_contract(Some(item)))
    })
}

struct Revision<'a> {
    tasks: &'a [Value],
    removed: HashSet<&'a str>,
    upserts: Map<String, Value>,
    groups: Option<Value>,
}

impl Revision<'_> {
    fn patch(
        &mut self,
        candidate: &Value,
        id: &str,
        field: &str,
        update: impl FnOnce(&Value, bool) -> Option<Value>,
    ) -> Result<()> {
        if self.removed.contains(id) {
            return Err(conflict(candidate, "remove"));
        }
        let entry = self
            .upserts
            .entry(id.to_owned())
            .or_insert_with(|| json!({"id":id}));
        let current = entry
            .get(field)
            .or_else(|| task_by_id(self.tasks, id).and_then(|task| task.get(field)));
        entry[field] = update(current.unwrap_or(&Value::Null), has(entry, field))
            .ok_or_else(|| conflict(candidate, field))?;
        Ok(())
    }

    fn mechanical(&mut self, candidate: &Value, base: &Value) -> Result<()> {
        let id = s(&candidate["taskId"]);
        match s(&candidate["action"]) {
            "resume" => {
                let parent = families::parent(self.tasks, id).map_or(id, task_id);
                self.patch(candidate, parent, "status", |v, supplied| {
                    (!supplied || v.is_null() || v == "active").then(|| json!("active"))
                })?;
            }
            "connect" => self.patch(candidate, id, "dependsOn", |current, _| {
                let mut deps = current.as_array()?.clone();
                deps.extend_from_slice(list(&candidate["relatedTaskIds"]));
                Some(unique(&deps).into())
            })?,
            "assume" => {
                for consumer in strings(&candidate["relatedTaskIds"]) {
                    self.patch(candidate, consumer, "conditional", |v, supplied| {
                        (!supplied || v != false).then_some(json!(true))
                    })?;
                }
            }
            "reopen-route" => {
                let wanted = task_by_id(self.tasks, id).map_or("main", group);
                if let Some(groups) = self.groups.as_ref().filter(|g| truthy(g)) {
                    let items = groups
                        .as_array()
                        .ok_or_else(|| exception("groups.find is not a function"))?;
                    if let Some(g) = items.iter().find(|g| g["id"] == wanted)
                        && !g["status"].is_null()
                        && g["status"] != "active"
                    {
                        return Err(conflict(candidate, "groups"));
                    }
                } else {
                    let mut groups = list(&base["groups"]).to_vec();
                    for g in &mut groups {
                        if g["id"] == wanted {
                            g["status"] = "active".into();
                        }
                    }
                    self.groups = Some(groups.into());
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Strip the goal-path answer from the revision and expand the current review's mechanical choices.
pub(super) fn apply(input: &mut Value, review: &Value, base: &Value) -> Result<Option<Value>> {
    if !has(input, "goalPath") {
        return Ok(None);
    }
    if has(input, "tasks") {
        return Err(problem_error(
            "math_plan_goal_path_requires_revision",
            json!({}),
            "Answer a stalled goal in a revision with baseVersion; a complete tasks list cannot carry goalPath.",
        ));
    }
    let answer = input
        .as_object_mut()
        .unwrap()
        .shift_remove("goalPath")
        .unwrap();
    if input["upsert"].is_null() {
        input["upsert"] = json!([]);
    }
    let stalled: Vec<_> = list(&review["goals"])
        .iter()
        .filter(|goal| goal["stalled"] == true)
        .collect();
    if stalled.is_empty() || base.is_null() {
        return Ok(None);
    }
    if !answer.is_object()
        || ["adopt", "decline"]
            .iter()
            .any(|k| has(&answer, k) && !answer[k].is_array())
    {
        return Err(invalid(json!({"field":"goalPath"})));
    }
    let adopt = list(&answer["adopt"]);
    let mut ids = HashSet::new();
    if adopt
        .iter()
        .any(|v| v.as_str().is_none_or(|id| !ids.insert(id)))
    {
        return Err(invalid(json!({"field":"adopt"})));
    }
    if !input["upsert"].is_array()
        || list(&input["upsert"]).iter().any(|t| !t["id"].is_string())
        || has(input, "remove") && !input["remove"].is_array()
    {
        // The regular patch validator reports the specific field after the goal-path answer was stripped.
        return Ok(None);
    }
    let mut candidates = Map::new();
    let mut frontier = HashSet::new();
    for goal in &stalled {
        for item in list(&goal["candidates"]) {
            candidates.insert(task_id(item).to_owned(), item.clone());
        }
        frontier.extend(
            list(&goal["frontier"])
                .iter()
                .filter_map(|f| f["taskId"].as_str()),
        );
    }
    let upserts: Map<_, _> = list(&input["upsert"])
        .iter()
        .map(|t| (task_id(t).to_owned(), t.clone()))
        .collect();
    let removed: HashSet<_> = strings(&input["remove"]).collect();
    let touched: HashSet<_> = upserts
        .keys()
        .cloned()
        .chain(removed.iter().map(|id| (*id).to_owned()))
        .collect();
    let mut revision = Revision {
        tasks: list(&base["tasks"]),
        removed,
        upserts,
        groups: input.get("groups").cloned(),
    };
    let mut adopted = Vec::new();
    let mut declined = Vec::new();
    let mut expanded = None;
    for id in strings(&answer["adopt"]) {
        let Some(candidate) = candidates.get(id) else {
            let input_id = id.split(':').nth(1).filter(|part| !part.is_empty());
            if input_id.is_some_and(|task| !frontier.contains(task)) {
                continue;
            }
            let alternatives: Vec<_> = candidates
                .keys()
                .filter(|key| input_id.is_none() || key.split(':').nth(1) == input_id)
                .take(8)
                .collect();
            return Err(problem_error(
                "math_plan_goal_path_unknown_candidate",
                json!({"candidateId":id,"candidates":alternatives}),
                "Adopt an id listed in goalPath.goals[].candidates of the current review.",
            ));
        };
        if candidate["mechanical"] == true {
            revision.mechanical(candidate, base)?;
        } else {
            let task = s(&candidate["taskId"]);
            let visible = match s(&candidate["action"]) {
                "reopen-route" => revision.groups.is_some(),
                "revise" | "decompose" => {
                    if expanded.is_none() {
                        expanded = Some(patch::expand(input, base)?);
                    }
                    applied_revision(candidate, &stalled, base, expanded.as_ref().unwrap())
                }
                _ => {
                    touched.contains(task)
                        || revision.tasks.iter().any(|t| {
                            touched.contains(task_id(t))
                                && strings(&t["dependsOn"]).any(|dep| dep == task)
                        })
                        || families::parent(revision.tasks, task)
                            .is_some_and(|parent| touched.contains(task_id(parent)))
                }
            };
            if !visible {
                return Err(problem_error(
                    "math_plan_goal_path_unapplied",
                    json!({"candidateId":id}),
                    "This candidate is not mechanical: change the relevant mathematical contract, dependencies or route, or assign an active feasibility check of this input; objective edits and revision counters do not apply it. Otherwise decline it.",
                ));
            }
        }
        adopted.push(pick(candidate, &["id", "action", "taskId"]));
    }
    let mut declined_ids = HashSet::new();
    for entry in list(&answer["decline"]) {
        let task = entry["taskId"].as_str();
        let reason = s(&entry["reason"]);
        if task.is_none() || trim(reason).is_empty() || len(reason) > 500 {
            return Err(invalid(json!({"field":"decline","maxReasonChars":500})));
        }
        let task = task.unwrap();
        if !frontier.contains(task) {
            continue;
        }
        if !declined_ids.insert(task) {
            return Err(invalid(
                json!({"field":"decline","taskId":task,"duplicate":true}),
            ));
        }
        if adopted.iter().any(|item| item["taskId"] == task) {
            return Err(problem_error(
                "math_plan_goal_path_conflict",
                json!({"taskId":task,"field":"decline"}),
                "Either adopt a candidate for this input or decline it.",
            ));
        }
        declined.push(json!({"taskId":task,"reason":trim(reason)}));
    }
    let groups = revision.groups;
    input["upsert"] = revision
        .upserts
        .into_iter()
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .into();
    if let Some(groups) = groups {
        input["groups"] = groups;
    }
    Ok(Some(json!({"adopted":adopted,"declined":declined})))
}
