use crate::solution_route_model::build_recorded_route;
use serde_json::{Value, json};

pub(crate) fn array(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

pub(crate) fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn label<'a>(english: bool, zh: &'a str, en: &'a str) -> &'a str {
    if english { en } else { zh }
}

pub(crate) fn outcome(status: &str, english: bool) -> &str {
    let (zh, en) = match status {
        "evaluated_passed" => ("完整原题验收通过", "Full problem accepted"),
        "evaluated_failed" | "evaluated_rejected" => ("验收未通过", "Acceptance failed"),
        "limit_reached" => ("达到预算后结束", "Stopped at the budget limit"),
        "incomplete" => ("仍有待证步骤", "Proof steps remain"),
        "not-assessed" => ("尚无独立验收记录", "No independent acceptance recorded"),
        "queued" => ("排队中", "Queued"),
        "running" => ("研究中", "Researching"),
        "completed" => ("本次研究已结束", "This attempt has finished"),
        "cancelled" => ("已取消", "Cancelled"),
        "error" => ("运行出错", "Run error"),
        "failed" => ("未能完成", "Failed to finish"),
        _ => return status,
    };
    label(english, zh, en)
}

fn section(title: &str, text: &str) -> Value {
    json!({"title": title, "text": text})
}

fn code(title: &str, text: &str) -> Value {
    json!({"title": title, "text": text, "code": true})
}

fn task_status(task: &Value) -> &'static str {
    let checks = array(&task["checks"]);
    if checks.iter().any(|check| check["passed"] == true) {
        "passed"
    } else if task["proofStatus"] == "conditional" {
        "conditional"
    } else if task["proofStatus"] == "failed" || !checks.is_empty() {
        "failed"
    } else {
        match task["status"].as_str() {
            Some("working" | "running") => "running",
            Some("completed" | "integrated" | "done") => "recorded",
            _ => "pending",
        }
    }
}

fn task_node(task: &Value, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let id = string(&task["id"]);
    let objective = string(&task["objective"]);
    let statement = string(&task["statement"]);
    let mut sections = vec![section(t("目标", "Objective"), objective)];
    let premises = array(&task["premises"]);
    if !premises.is_empty() {
        sections.push(section(t("前提", "Premises"), &joined(premises)));
    }
    for (key, title) in [
        ("derivation", t("怎样推出", "Derivation")),
        ("finding", t("研究结论", "Finding")),
        ("feedback", t("反馈与阻碍", "Feedback and blockers")),
    ] {
        let text = string(&task[key]);
        if !text.is_empty() {
            sections.push(section(title, text));
        }
    }
    sections.push(code(
        t("任务版本", "Task version"),
        string(&task["version"]),
    ));
    if let Some(commit) = task["commit"].as_str().filter(|s| !s.is_empty()) {
        sections.push(code("Commit", commit));
    }
    json!({
        "id": format!("task:{id}"), "kind": "task", "taskId": id, "title": task["title"],
        "status": task_status(task), "summary": if statement.is_empty() { objective } else { statement },
        "dependencies": array(&task["dependsOn"]).iter().map(|id| format!("task:{}", string(id))).collect::<Vec<_>>(),
        "sections": sections, "action": {"label": t("查看任务与源码", "Open task and source"), "target": id}
    })
}

fn joined(values: &[Value]) -> String {
    values
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

fn decision_node(decision: &Value, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let (title, summary) = match decision["kind"].as_str() {
        Some("plan-edit") => (
            t("人工修改计划", "Human plan edit"),
            t(
                "对保存的研究计划作出修改",
                "A recorded change to the research plan",
            ),
        ),
        Some("plan-approval") => (
            t("人工批准计划", "Human plan approval"),
            t(
                "批准一个明确版本的研究计划",
                "Approval of a specific research plan version",
            ),
        ),
        _ => (t("人工指导", "Human guidance"), string(&decision["text"])),
    };
    let mut sections = vec![
        section(t("投递", "Delivery"), string(&decision["delivery"])),
        section(
            t("采纳决定", "Adoption decision"),
            string(&decision["decision"]),
        ),
    ];
    for (key, title) in [
        ("reason", t("理由", "Reason")),
        ("execution", t("执行", "Execution")),
    ] {
        if let Some(text) = decision[key].as_str().filter(|s| !s.is_empty()) {
            sections.push(section(title, text));
        }
    }
    let refs = array(&decision["evidenceRefs"]);
    if !refs.is_empty() {
        sections.push(code(t("引用证据", "Referenced evidence"), &joined(refs)));
    }
    json!({
        "id": format!("decision:{}", string(&decision["id"])), "kind": "decision",
        "status": "human", "title": title, "summary": summary, "sections": sections
    })
}

pub(crate) fn model(id: String, brief: &Value, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let tasks = array(&brief["tasks"]);
    let decisions = array(&brief["decisions"]);
    let statement = string(&brief["statement"]);
    let accepted = brief["accepted"] == true;
    let mut records = Vec::new();
    for task in tasks {
        let task_id = string(&task["id"]);
        for check in array(&task["checks"]) {
            let id = string(&check["id"]);
            let status = if check["passed"] == true {
                "passed"
            } else {
                "failed"
            };
            records.push(json!({
                "id": format!("check:{id}"), "kind": "check", "parentId": format!("task:{task_id}"),
                "status": status, "title": t("任务检查", "Task check"),
                "sections": [code(t("检查回执", "Check receipt"), id)],
                "action": {"label": t("查看对应源码", "Open checked source"), "target": task_id}
            }));
        }
    }
    records.extend(
        decisions
            .iter()
            .map(|decision| decision_node(decision, english)),
    );
    let original = t("原题", "Problem");
    let mut model = build_recorded_route(
        id,
        string(&brief["title"]),
        t("zh", "en"),
        json!({
            "id": "problem", "kind": "problem", "status": "recorded", "title": original,
            "summary": statement, "sections": [section(original, statement), code("Lean", string(&brief["leanStatement"]))]
        }),
        tasks.iter().map(|task| task_node(task, english)).collect(),
        records,
        Some(json!({
            "id": "acceptance", "kind": "acceptance", "status": if accepted { "passed" } else { "pending" },
            "title": t("独立验收", "Independent acceptance"),
            "summary": if accepted { t("Lean 陈述证明通过", "Lean statement accepted") } else { outcome(string(&brief["status"]), english) },
            "sections": [section(t("保存的验收状态", "Recorded acceptance status"), outcome(string(&brief["acceptance"]["status"]), english))]
        })),
        tasks.is_empty(),
    );
    let mut edges = model["edges"]
        .take()
        .as_array_mut()
        .map(std::mem::take)
        .unwrap_or_default();
    edges.retain(|edge| {
        edge["kind"] != "sequence"
            || !(string(&edge["from"]).starts_with("decision:")
                || string(&edge["to"]).starts_with("decision:"))
    });
    for route in array(&brief["routes"]) {
        let closing = format!("task:{}", string(&route["closingTaskId"]));
        let target = format!("task:{}", string(&route["targetTaskId"]));
        let mut add = |from: &str, to: &str, kind: &str| {
            let known = |id: &str| array(&model["nodes"]).iter().any(|node| node["id"] == id);
            if from != to
                && known(from)
                && known(to)
                && !edges
                    .iter()
                    .any(|edge| edge["from"] == from && edge["to"] == to)
            {
                edges.push(json!({"from": from, "to": to, "kind": kind}));
            }
        };
        for prerequisite in array(&route["prerequisites"]) {
            add(
                &format!("task:{}", string(prerequisite)),
                &closing,
                "dependency",
            );
        }
        add(&closing, &target, "integration");
    }
    for decision in decisions {
        let from = format!("decision:{}", string(&decision["id"]));
        for reference in array(&decision["taskRefs"]) {
            if !tasks.iter().any(|task| {
                task["id"] == reference["id"] && task["version"] == reference["version"]
            }) {
                continue;
            }
            let to = format!("task:{}", string(&reference["id"]));
            let execution = reference["relation"] == "execution";
            if let Some(edge) = edges
                .iter_mut()
                .find(|edge| edge["from"] == from && edge["to"] == to)
            {
                if execution {
                    edge["kind"] = "decision".into();
                }
            } else {
                edges.push(json!({"from": from, "to": to, "kind": if execution { "decision" } else { "reference" }}));
            }
        }
    }
    model["edges"] = edges.into();
    model
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TaskChange<'a> {
    pub(crate) id: &'a str,
    pub(crate) kind: &'static str,
    pub(crate) changes: Vec<&'static str>,
}

pub(crate) struct Comparison<'a> {
    pub(crate) tasks: Vec<TaskChange<'a>>,
    pub(crate) edges: Vec<(&'a str, &'a str, &'static str)>,
}

pub(crate) fn find_task<'a>(brief: &'a Value, id: &str) -> Option<&'a Value> {
    array(&brief["tasks"]).iter().find(|task| task["id"] == id)
}

fn edges(brief: &Value) -> Vec<(&str, &str)> {
    use std::collections::HashSet;
    let task_ids: HashSet<_> = array(&brief["tasks"])
        .iter()
        .map(|task| string(&task["id"]))
        .collect();
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |from, to| {
        if from != to && task_ids.contains(from) && task_ids.contains(to) && seen.insert((from, to))
        {
            result.push((from, to));
        }
    };
    for task in array(&brief["tasks"]) {
        for dep in array(&task["dependsOn"]) {
            add(string(dep), string(&task["id"]));
        }
    }
    for route in array(&brief["routes"]) {
        let closing = string(&route["closingTaskId"]);
        for dep in array(&route["prerequisites"]) {
            add(string(dep), closing);
        }
        add(closing, string(&route["targetTaskId"]));
    }
    result
}

fn task_changes(before: &Value, after: &Value) -> Vec<&'static str> {
    let differs = |fields: &[&str]| fields.iter().any(|key| before.get(key) != after.get(key));
    let dependencies = |task: &Value| {
        let mut deps: Vec<_> = array(&task["dependsOn"])
            .iter()
            .map(|id| string(id).to_owned())
            .collect();
        deps.sort_unstable();
        deps
    };
    let checks = |task: &Value| {
        let mut checks: Vec<_> = array(&task["checks"])
            .iter()
            .map(|check| (string(&check["id"]).to_owned(), check["passed"].as_bool()))
            .collect();
        checks.sort_unstable();
        checks
    };
    [
        (
            "statement",
            differs(&["statement", "objective", "premises"]),
        ),
        ("dependencies", dependencies(before) != dependencies(after)),
        ("derivation", differs(&["derivation", "finding"])),
        (
            "proof",
            differs(&[
                "version",
                "commit",
                "sourceDigest",
                "environmentDigest",
                "status",
                "proofStatus",
            ]),
        ),
        ("checks", checks(before) != checks(after)),
        ("feedback", differs(&["feedback"])),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect()
}

pub(crate) fn compare<'a>(before: &'a Value, after: &'a Value) -> Option<Comparison<'a>> {
    use std::collections::HashSet;
    let statement = |brief: &Value| {
        string(&brief["statement"])
            .replace("\r\n", "\n")
            .replace('\r', "\n")
    };
    if string(&before["environmentDigest"]).is_empty()
        || ["sourceDigest", "environment", "environmentDigest"]
            .into_iter()
            .any(|key| before[key] != after[key])
        || statement(before) != statement(after)
        || before["formalization"]["evidenceDigest"] != after["formalization"]["evidenceDigest"]
    {
        return None;
    }
    let mut seen = HashSet::new();
    let tasks = array(&before["tasks"])
        .iter()
        .chain(array(&after["tasks"]))
        .map(|task| string(&task["id"]))
        .filter(|id| seen.insert(*id))
        .map(|id| {
            let (kind, changes) = match (find_task(before, id), find_task(after, id)) {
                (Some(a), Some(b)) => {
                    let changes = task_changes(a, b);
                    (
                        if changes.is_empty() {
                            "unchanged"
                        } else {
                            "changed"
                        },
                        changes,
                    )
                }
                (Some(_), None) => ("removed", Vec::new()),
                _ => ("added", Vec::new()),
            };
            TaskChange { id, kind, changes }
        })
        .collect();
    let a = edges(before);
    let b = edges(after);
    let earlier: HashSet<_> = a.iter().copied().collect();
    let later: HashSet<_> = b.iter().copied().collect();
    let edges = a
        .into_iter()
        .map(|(from, to)| {
            (
                from,
                to,
                if later.contains(&(from, to)) {
                    "unchanged"
                } else {
                    "removed"
                },
            )
        })
        .chain(
            b.into_iter()
                .filter(|edge| !earlier.contains(edge))
                .map(|(from, to)| (from, to, "added")),
        )
        .collect();
    Some(Comparison { tasks, edges })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn build_problem_solution_route(
    brief: &str,
    english: bool,
) -> Result<String, wasm_bindgen::JsValue> {
    let brief: Value = serde_json::from_str(brief).map_err(|error| error.to_string())?;
    let id = format!("problem:{}", string(&brief["selectedRunId"]));
    Ok(model(id, &brief, english).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief() -> Value {
        json!({
            "statement": "First line\nSecond line", "sourceDigest": "source", "environment": "Lean",
            "environmentDigest": "env", "formalization": { "evidenceDigest": "formal" }, "title": "Example",
            "tasks": [
                {"id": "a", "version": "v1", "status": "completed", "checks": []},
                {"id": "b", "version": "v2", "checks": [{"id": "receipt", "passed": true}], "dependsOn": ["a"]},
                {"id": "c", "version": "v3", "checks": []}
            ],
            "routes": [],
            "decisions": [{"id": "human", "taskRefs": [
                {"id": "a", "version": "v1", "relation": "execution"},
                {"id": "b", "version": "old", "relation": "execution"}
            ]}]
        })
    }

    #[test]
    fn route_binds_decisions_to_exact_versions_and_preserves_checked_tasks() {
        let route = model("fixture".into(), &brief(), true);
        assert!(
            array(&route["nodes"])
                .iter()
                .any(|node| node["id"] == "task:a" && node["status"] == "recorded")
        );
        assert!(
            array(&route["nodes"])
                .iter()
                .any(|node| node["id"] == "check:receipt" && node["parentId"] == "task:b")
        );
        assert!(
            array(&route["nodes"])
                .iter()
                .any(|node| node["id"] == "acceptance" && node["status"] == "pending")
        );
        let edges = array(&route["edges"]);
        assert!(edges.contains(&json!({"from": "task:a", "to": "task:b", "kind": "dependency"})));
        assert!(
            edges.contains(&json!({"from": "decision:human", "to": "task:a", "kind": "decision"}))
        );
        assert!(
            !edges
                .iter()
                .any(|edge| edge["from"] == "decision:human" && edge["to"] == "task:b")
        );
    }

    #[test]
    fn compares_check_and_route_changes_only_with_the_same_frozen_identity() {
        let before = brief();
        let mut after = before.clone();
        after["statement"] = "First line\r\nSecond line".into();
        after["tasks"][1]["version"] = "v3".into();
        after["tasks"][1]["derivation"] = "Revised proof".into();
        after["tasks"][1]["checks"] = json!([]);
        after["routes"] =
            json!([{"prerequisites": ["a"], "closingTaskId": "b", "targetTaskId": "c"}]);
        let comparison = compare(&before, &after).unwrap();
        assert_eq!(
            comparison.tasks[1].changes,
            ["derivation", "proof", "checks"]
        );
        assert_eq!(
            comparison.edges,
            [("a", "b", "unchanged"), ("b", "c", "added")]
        );
        for key in [
            "environmentDigest",
            "sourceDigest",
            "environment",
            "statement",
            "formalization",
        ] {
            let mut other = after.clone();
            other[key] = Value::Null;
            assert!(compare(&before, &other).is_none(), "{key}");
        }
    }
}
