use super::*;
use std::collections::HashMap;

pub(super) fn lift(v: &mut Value) -> Result<()> {
    if !v["tasks"].is_object() || (!has(&v["tasks"], "upsert") && !has(&v["tasks"], "remove")) {
        return Ok(());
    }
    let nested = v.as_object_mut().unwrap().shift_remove("tasks").unwrap();
    for (key, x) in nested.as_object().unwrap() {
        if let Some(old) = v.get(key)
            && (old != x || x.is_array() || x.is_object())
        {
            return Err(failure(
                "math_plan_patch_invalid",
                format!("tasks.{key}"),
                format!(
                    "{key} appears both at the top level and inside tasks; put baseVersion, upsert and remove at the top level and omit tasks."
                ),
            ));
        }
    }
    extend(v, nested);
    Ok(())
}
pub(super) fn is_patch(v: &Value) -> Result<bool> {
    let patch =
        has(v, "upsert") || has(v, "remove") || (has(v, "retireRoutes") && !has(v, "tasks"));
    if patch && has(v, "tasks") {
        return Err(failure(
            "math_plan_patch_invalid",
            "tasks",
            "use either a complete tasks list or upsert/remove, not both.",
        ));
    }
    Ok(patch)
}
pub(super) fn expand(v: &Value, base: &Value) -> Result<Value> {
    let current = list(&base["tasks"]);
    if current.is_empty() {
        return Err(failure(
            "math_plan_patch_without_base",
            "baseVersion",
            "Publish a complete tasks list for the first plan.",
        ));
    }
    if !v["baseVersion"].is_string() {
        return Err(failure(
            "math_plan_patch_invalid",
            "baseVersion",
            "Set baseVersion to the current accepted plan version.",
        ));
    }
    for (key, msg) in [
        ("upsert", "Supply an array of task objects."),
        ("remove", "Supply an array of task IDs."),
    ] {
        if has(v, key) && !v[key].is_array() {
            return Err(failure("math_plan_patch_invalid", key, msg));
        }
    }
    let upserts = list(&v["upsert"]);
    let removals = list(&v["remove"]);
    if let Some(i) = upserts
        .iter()
        .position(|t| !t.is_object() || !t["id"].is_string())
    {
        return Err(failure(
            "math_plan_patch_invalid",
            format!("upsert[{i}].id"),
            "Supply a task ID.",
        ));
    }
    if let Some(i) = removals.iter().position(|t| !t.is_string()) {
        return Err(failure(
            "math_plan_patch_invalid",
            format!("remove[{i}]"),
            "Supply a task ID.",
        ));
    }
    if v["baseVersion"] != base["version"] {
        return Err(failure(
            "math_plan_patch_version_conflict",
            "baseVersion",
            format!(
                "baseVersion {} is not the accepted plan {}; rewrite this patch against the current accepted graph.",
                s(&v["baseVersion"]),
                s(&base["version"])
            ),
        ));
    }
    let mut changed = HashMap::new();
    let mut removed = HashSet::new();
    for (i, t) in upserts.iter().enumerate() {
        if changed.insert(s(&t["id"]), t).is_some() {
            return Err(failure(
                "math_plan_patch_duplicate_task",
                format!("upsert[{i}].id"),
                "List each task ID only once.",
            ));
        }
    }
    for (i, t) in removals.iter().enumerate() {
        if !removed.insert(s(t)) {
            return Err(failure(
                "math_plan_patch_duplicate_task",
                format!("remove[{i}]"),
                "List each task ID only once.",
            ));
        }
    }
    let prior = current
        .iter()
        .map(|t| (s(&t["id"]), t))
        .collect::<HashMap<_, _>>();
    for (i, id) in removals.iter().map(s).enumerate() {
        if changed.contains_key(id) {
            return Err(failure(
                "math_plan_patch_conflicting_task",
                format!("remove[{i}]"),
                format!("{id} is both upserted and removed."),
            ));
        }
    }
    for (i, id) in removals.iter().map(s).enumerate() {
        if !prior.contains_key(id) {
            return Err(failure(
                "math_plan_patch_unknown_task",
                format!("remove[{i}]"),
                format!("{id} is not in the accepted graph."),
            ));
        }
    }
    let mut tasks = Vec::new();
    for t in current
        .iter()
        .filter(|t| !removed.contains(s(&t["id"])))
        .chain(upserts.iter().filter(|t| !prior.contains_key(s(&t["id"]))))
    {
        let id = s(&t["id"]);
        let Some(patch) = changed.get(id) else {
            tasks.push(t.clone());
            continue;
        };
        let old = prior.get(id);
        let mut next = if old.is_some_and(|old| !has(patch, "kind") || old["kind"] == patch["kind"])
        {
            t.clone()
        } else {
            json!({})
        };
        extend(&mut next, (*patch).clone());
        next = omit_null(&next);
        if old.is_none() && next["status"] == "pending" {
            next.as_object_mut().unwrap().shift_remove("status");
        }
        tasks.push(next);
    }
    for t in &tasks {
        for id in list(&t["dependsOn"]).iter().filter_map(Value::as_str) {
            if removed.contains(id) {
                return Err(exception(format!(
                    "math_plan_patch_dangling_dependency: {} still depends on removed {id}.",
                    s(&t["id"])
                )));
            }
        }
    }
    let replace = |key: &str| {
        v.get(key)
            .or_else(|| base.get(key))
            .filter(|x| !x.is_null())
            .cloned()
            .unwrap_or(json!([]))
    };
    Ok(json!({"tasks":tasks,"groups":replace("groups"),"proofRoutes":replace("proofRoutes")}))
}
