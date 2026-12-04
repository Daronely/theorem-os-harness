use super::*;
use std::collections::HashMap;

fn status(v: &Value) -> bool {
    matches!(s(v), "active" | "paused" | "stopped")
}
fn groups(value: &Value) -> Result<Vec<Value>> {
    let raw = list(value);
    if raw.is_empty() {
        return Ok(vec![
            json!({"id":"main","objective":"Prove the original problem","status":"active","revision":0}),
        ]);
    }
    let mut groups = Vec::new();
    let mut seen = HashSet::new();
    let mut duplicate = None;
    for (index, g) in raw.iter().enumerate() {
        let g = omit_null(g);
        let field = if !g.is_object() && !g.is_array() {
            "group"
        } else if !valid_id(&g["id"]) {
            "id"
        } else if !nonempty(&g["objective"]) {
            "objective"
        } else if has(&g, "status") && !status(&g["status"]) {
            "status"
        } else if has(&g, "revision") && count(&g["revision"]).is_none() {
            "revision"
        } else if has(&g, "engineerId") && !valid_id(&g["engineerId"]) {
            "engineerId"
        } else if has(&g, "maxTurns") && count(&g["maxTurns"]).is_none() {
            "maxTurns"
        } else if has(&g, "maxConcurrent") && count(&g["maxConcurrent"]).unwrap_or(0) < 1 {
            "maxConcurrent"
        } else {
            ""
        };
        if !field.is_empty() {
            return Err(problem_error(
                "math_plan_invalid_group",
                json!({"index":index,"groupId":valid_id(&g["id"]).then_some(&g["id"]),"field":field}),
                "",
            ));
        }
        let mut result = pick(
            &g,
            &["id", "objective", "engineerId", "maxTurns", "maxConcurrent"],
        );
        result["status"] = g.get("status").cloned().unwrap_or(json!("active"));
        result["revision"] = g.get("revision").cloned().unwrap_or(json!(0));
        if !seen.insert(s(&g["id"]).to_owned()) && duplicate.is_none() {
            duplicate = Some(g["id"].clone())
        }
        groups.push(result)
    }
    if let Some(id) = duplicate {
        return Err(problem_error(
            "math_plan_duplicate_group",
            json!({"groupId":id}),
            "",
        ));
    }
    Ok(groups)
}
fn task_field(t: &Value) -> Option<&'static str> {
    let a = advisory(t);
    let invalid = [
        ("task", !t.is_object()),
        ("id", !valid_id(&t["id"])),
        (
            "kind",
            !matches!(s(&t["kind"]), "research" | "sketch" | "lemma" | "goal"),
        ),
        ("objective", !nonempty(&t["objective"])),
        ("dependsOn", !string_list(&t["dependsOn"])),
        (
            "revision",
            has(t, "revision") && count(&t["revision"]).is_none(),
        ),
        ("status", has(t, "status") && !status(&t["status"])),
        (
            "conditional",
            has(t, "conditional") && (!t["conditional"].is_boolean() || a),
        ),
        (
            "statementReview",
            has(t, "statementReview") && (!t["statementReview"].is_boolean() || a),
        ),
        (
            "reviewScope",
            has(t, "reviewScope")
                && (!a || !matches!(s(&t["reviewScope"]), "final-candidate" | "feasibility")),
        ),
        (
            "informalStatement",
            has(t, "informalStatement") && !nonempty(&t["informalStatement"])
                || t["statementReview"] == true && !truthy(&t["informalStatement"]),
        ),
        (
            "informalProof",
            has(t, "informalProof")
                && (!nonempty(&t["informalProof"]) || len(s(&t["informalProof"])) > 2000),
        ),
        (
            "citations",
            has(t, "citations")
                && (!(1..=8).contains(&list(&t["citations"]).len())
                    || list(&t["citations"])
                        .iter()
                        .any(|x| !nonempty(x) || len(s(x)) > 300)),
        ),
        ("ownerId", has(t, "ownerId") && !valid_id(&t["ownerId"])),
        (
            "preferredOwnerId",
            has(t, "preferredOwnerId")
                && (!valid_id(&t["preferredOwnerId"]) || t["kind"] != "goal" || has(t, "ownerId")),
        ),
        (
            "researchSource",
            has(t, "researchSource")
                && (!a
                    || !matches!(
                        s(&t["researchSource"]),
                        "mathlib" | "verified-library" | "public-literature"
                    )),
        ),
        (
            "consumerGoalIds",
            has(t, "consumerGoalIds")
                && (!a
                    || !t["consumerGoalIds"]
                        .as_array()
                        .is_some_and(|v| v.iter().all(valid_id))),
        ),
        (
            "premises",
            has(t, "premises") && !string_list(&t["premises"]),
        ),
        (
            "declaration",
            has(t, "declaration")
                && (t["declaration"] != "definition"
                    || t["kind"] != "lemma"
                    || t["conditional"] == true
                    || t["statementReview"] == true),
        ),
    ];
    invalid
        .into_iter()
        .find(|(_, bad)| *bad)
        .map(|(field, _)| field)
}
fn normalize_task(mut t: Value, p: &Value, groups: &[Value], editable: &[&Value]) -> Result<Value> {
    if truthy(&t) {
        if !t.is_object() {
            t = json!({})
        }
        if advisory(&t) && truthy(&t["theoremName"]) && nonempty(&t["type"]) {
            t["kind"] = "lemma".into()
        }
        if !has(&t, "dependsOn") {
            t["dependsOn"] = json!([])
        }
        if !has(&t, "proofPath") {
            let path = if t["kind"] == "goal" {
                list(&p["targets"])
                    .iter()
                    .find(|x| x["theoremName"] == t["theoremName"])
                    .and_then(|x| x.get("proofPath"))
            } else if editable.len() == 1 {
                Some(editable[0])
            } else {
                None
            };
            if let Some(path) = path {
                t["proofPath"] = path.clone();
            }
        }
    }
    if let Some(field) = task_field(&t) {
        return Err(problem_error(
            "math_plan_invalid_task",
            json!({"taskId":valid_id(&t["id"]).then_some(&t["id"]),"field":field}),
            if field == "status" {
                "Task policy status must be active, paused or stopped, or omitted. Host scheduling and proof-acceptance states are not plan fields."
            } else {
                ""
            },
        ));
    }
    let id = &t["id"];
    let name = &t["theoremName"];
    let path = &t["proofPath"];
    let typed = !advisory(&t);
    let lemma = t["kind"] == "lemma";
    let group_id = t.get("groupId").cloned().unwrap_or(json!("main"));
    if !groups.iter().any(|g| g["id"] == group_id)
        || has(&t, "sharing") && !matches!(s(&t["sharing"]), "group" | "problem")
    {
        return Err(problem_error(
            "math_plan_invalid_task_group",
            json!({"taskId":id,"groupId":group_id,"sharing":t["sharing"]}),
            "Use a declared group id and sharing \"group\" or \"problem\".",
        ));
    }
    let owned = list(&p["ownedFiles"]).contains(path);
    if typed && (!owned || !lean_name(name)) {
        return Err(problem_error(
            "math_plan_invalid_proof_target",
            json!({"taskId":id,"proofPath":path,"theoremName":name,"field":if !owned{"proofPath"}else{"theoremName"}}),
            "Use an owned proofPath and an ordinary qualified Lean name.",
        ));
    }
    if typed && has(&p["frozenFiles"], s(path)) {
        return Err(problem_error(
            "math_plan_frozen_proof_path",
            json!({"taskId":id,"proofPath":path}),
            "Submission/Library modules are frozen host libraries; put the task in another owned file that imports the module.",
        ));
    }
    if t["kind"] == "goal" && !list(&p["targets"]).iter().any(|x| same_target(&t, x)) {
        return Err(problem_error(
            "math_plan_changed_original_target",
            json!({"taskId":id,"proofPath":path,"theoremName":name}),
            "A goal task must name an original target exactly; use a lemma task for a helper statement.",
        ));
    }
    if lemma && trim(s(&t["type"])) == "FULL_CLOSED_LEAN_TYPE" {
        return Err(problem_error(
            "math_plan_placeholder_helper_type",
            json!({"taskId":id,"field":"type"}),
            "Supply the actual closed Lean type, or use an untyped research/sketch task for advisory findings.",
        ));
    }
    if lemma && !nonempty(&t["type"]) {
        return Err(problem_error(
            "math_plan_invalid_helper_type",
            json!({"taskId":id,"field":"type"}),
            "Supply the closed Lean type of the helper.",
        ));
    }
    if lemma
        && let Some(file) = p["declarations"]
            .as_object()
            .and_then(|m| {
                m.iter()
                    .find(|(_, items)| list(items).iter().any(|x| leaf(&x["name"]) == leaf(name)))
            })
            .map(|(k, _)| k)
    {
        let frozen = has(&p["frozenFiles"], file);
        return Err(problem_error(
            "math_plan_invalid_helper_type",
            json!({"taskId":id,"field":"theoremName","theoremName":name,"libraryFile":frozen.then_some(file)}),
            if frozen {
                "This name is already proved in a frozen Submission/Library module; import that module and use it instead of a new task, or choose a distinct helper name."
            } else {
                "A helper must not reuse the final name component of a frozen declaration."
            },
        ));
    }
    let mut out = pick(
        &t,
        &[
            "id",
            "kind",
            "objective",
            "conditional",
            "statementReview",
            "informalStatement",
            "informalProof",
            "citations",
            "reviewScope",
            "status",
            "ownerId",
            "preferredOwnerId",
            "researchSource",
            "premises",
            "groupId",
            "declaration",
            "family",
            "familyMember",
            "sharing",
        ],
    );
    out["dependsOn"] = unique(list(&t["dependsOn"])).into();
    out["revision"] = t.get("revision").cloned().unwrap_or(json!(0));
    if typed {
        out["proofPath"] = path.clone();
        out["theoremName"] = name.clone();
    }
    if lemma {
        out["type"] = t["type"].clone();
    }
    if has(&t, "consumerGoalIds") {
        let mut ids = unique(list(&t["consumerGoalIds"]));
        ids.sort_by(|a, b| s(a).cmp(s(b)));
        out["consumerGoalIds"] = ids.into();
    }
    if !has(&out, "sharing") && groups.len() > 1 {
        out["sharing"] = "group".into()
    }
    Ok(out)
}
/// Iterative DFS preserves error ordering even on long model-supplied dependency chains.
pub(super) fn check_edges<'a>(
    tasks: &'a [Value],
    edges: &HashMap<&'a str, Vec<&'a str>>,
    cycle_code: &str,
) -> Result<()> {
    let mut done = HashSet::new();
    let mut visiting = HashSet::new();
    for task in tasks {
        let root = s(&task["id"]);
        if done.contains(root) {
            continue;
        }
        let mut stack = vec![(root, 0)];
        visiting.insert(root);
        while let Some((id, index)) = stack.last_mut() {
            let current = *id;
            let Some(&next) = edges.get(current).and_then(|v| v.get(*index)) else {
                stack.pop();
                visiting.remove(current);
                done.insert(current);
                continue;
            };
            *index += 1;
            if visiting.contains(next) {
                let mut cycle = stack
                    .iter()
                    .skip_while(|(id, _)| *id != next)
                    .map(|(id, _)| *id)
                    .collect::<Vec<_>>();
                cycle.push(next);
                return Err(problem_error(cycle_code, json!({"cycle":cycle}), ""));
            }
            if !edges.contains_key(next) {
                return Err(problem_error(
                    "math_plan_missing_dependency",
                    json!({"taskId":current,"dependsOn":next}),
                    "",
                ));
            }
            if !done.contains(next) {
                visiting.insert(next);
                stack.push((next, 0))
            }
        }
    }
    Ok(())
}
pub(super) fn parse(v: &Value, p: &Value) -> Result<Value> {
    if !v["tasks"].is_array() {
        let hint = if v["tasks"].is_object() {
            "tasks must be the complete array of task objects; a revision omits tasks and puts baseVersion, upsert and remove at the top level"
        } else if !has(v, "tasks") {
            "include the complete tasks array, or use a revision with baseVersion and upsert/remove; when only answering decisions, use {\"baseVersion\":\"CURRENT_PLAN_VERSION\",\"upsert\":[]} plus the required decisions in the same JSON object"
        } else {
            "Supply the complete array of task objects."
        };
        return Err(problem_error(
            "math_plan_invalid",
            json!({"field":"tasks"}),
            hint,
        ));
    }
    if list(&v["tasks"]).is_empty() {
        return Err(failure(
            "math_plan_invalid",
            "tasks",
            "Supply a nonempty array of task objects.",
        ));
    }
    let groups = groups(&v["groups"])?;
    if !string_list(&p["ownedFiles"]) || !p["targets"].is_array() || !p["declarations"].is_object()
    {
        return Err(exception("math_plan_workspace_context_invalid"));
    }

    let editable = list(&p["ownedFiles"])
        .iter()
        .filter(|f| s(f).ends_with(".lean") && !has(&p["frozenFiles"], s(f)))
        .collect::<Vec<_>>();
    let tasks = families::expand(list(&v["tasks"]).iter().map(omit_null).collect())?
        .into_iter()
        .map(|t| normalize_task(t, p, &groups, &editable))
        .collect::<Result<Vec<_>>>()?;
    let mut ids = HashMap::new();
    for t in &tasks {
        if ids.insert(s(&t["id"]), t).is_some() {
            return Err(problem_error(
                "math_plan_duplicate_task",
                json!({"taskId":t["id"]}),
                "",
            ));
        }
    }
    let mut names = HashSet::new();
    for t in &tasks {
        if !advisory(t) && !names.insert(leaf(&t["theoremName"])) {
            return Err(problem_error(
                "math_plan_duplicate_task",
                json!({"taskId":t["id"],"theoremName":t["theoremName"]}),
                "Typed tasks need distinct final theorem name components.",
            ));
        }
    }
    for target in list(&p["targets"]) {
        if !tasks
            .iter()
            .any(|t| t["kind"] == "goal" && same_target(t, target))
        {
            return Err(problem_error(
                "math_plan_incomplete_original_coverage",
                pick(target, &["proofPath", "theoremName"]),
                "Each original target needs exactly one goal task.",
            ));
        }
    }
    for t in &tasks {
        for id in list(&t["consumerGoalIds"]) {
            let Some(c) = ids.get(s(id)).filter(|c| c["kind"] == "goal") else {
                return Err(problem_error(
                    "math_plan_invalid_task",
                    json!({"taskId":t["id"],"field":"consumerGoalIds"}),
                    "Reference original goal tasks.",
                ));
            };
            if group(t) != group(c) && c["sharing"] == "group" {
                return Err(problem_error(
                    "math_plan_dependency_not_shared",
                    json!({"taskId":t["id"],"consumerGoalId":id}),
                    "",
                ));
            }
        }
    }
    let edges = tasks
        .iter()
        .map(|t| (s(&t["id"]), list(&t["dependsOn"]).iter().map(s).collect()))
        .collect::<HashMap<_, _>>();
    check_edges(&tasks, &edges, "math_plan_dependency_cycle")?;
    for t in &tasks {
        for id in list(&t["dependsOn"]) {
            let dep = ids[s(id)];
            if group(t) != group(dep) && dep["sharing"] == "group" {
                return Err(problem_error(
                    "math_plan_dependency_not_shared",
                    json!({"taskId":t["id"],"dependsOn":id}),
                    "A cross-group dependency needs sharing \"problem\" on its input.",
                ));
            }
            if t["kind"] == "goal" && dep["kind"] == "goal" && t["proofPath"] == dep["proofPath"] {
                let decls = list(&p["declarations"][s(&t["proofPath"])]);
                let pos = |t: &Value| {
                    decls
                        .iter()
                        .position(|x| leaf(&x["name"]) == leaf(&t["theoremName"]))
                };
                if pos(dep) > pos(t) {
                    return Err(exception(format!(
                        "math_plan_forward_goal_dependency: {} precedes {} in {}. Extract the shared argument into a named lemma before both original goals; preserve original declaration order and other goal proofs.",
                        s(&t["id"]),
                        s(id),
                        s(&t["proofPath"])
                    )));
                }
            }
        }
    }
    let routes = super::routes::parse(v.get("proofRoutes"), &tasks, &ids, edges)?;
    let mut out = json!({"tasks":tasks,"groups":groups});
    if !routes.is_empty() {
        out["proofRoutes"] = routes.into()
    }
    Ok(out)
}
pub(super) fn check_types(plan: &Value, base: &Value) -> Result<()> {
    static DECL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:@\[[^\]]*\]\s*)*(?:(?:private|protected|noncomputable|nonrec|unsafe|partial|public|meta)\s+)*(?:theorem|lemma|def|abbrev|example)(?:\s|$)").unwrap()
    });
    let previous = list(&base["tasks"])
        .iter()
        .map(|t| (s(&t["id"]), t))
        .collect::<HashMap<_, _>>();
    for t in list(&plan["tasks"]) {
        if t["kind"] != "lemma"
            || previous
                .get(s(&t["id"]))
                .is_some_and(|x| x["kind"] == t["kind"] && x["type"] == t["type"])
        {
            continue;
        }
        if DECL.is_match(trim(&theoremos_lean::declarations::masked(s(&t["type"])))) {
            let id = s(&t["id"]);
            return Err(failure(
                "math_plan_invalid_helper_type",
                format!("tasks[{id}].type"),
                format!(
                    "Task {id}: helper type starts with a Lean declaration command. Supply a closed type term, for example `∀ (n : Nat), n = n`, instead of `theorem name (n : Nat) : n = n`. Keep the declaration name in theoremName and explicitly quantify every parameter and instance in type. Revise the task contract; the host has not changed its statement or inferred missing binders."
                ),
            ));
        }
    }
    Ok(())
}
