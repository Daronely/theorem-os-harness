use super::{
    Input, Labels, PlanHistory, RouteGraph, Sections, first, list, name, node, optional,
    record_action, sections, strings, task_id, text, timestamp,
};
use crate::workbench_trajectory_timeline::{index_proof_deliveries, matching_proof_delivery};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(super) fn add(
    graph: &mut RouteGraph,
    input: &Input,
    history: &PlanHistory<'_>,
    labels: &Labels<'_>,
) {
    let deliveries = index_proof_deliveries(&input.deliveries);
    let mut matched_deliveries = HashSet::new();
    let mut delivery_steps = HashMap::new();
    for (index, step) in input.steps.iter().enumerate() {
        let kind = text(&step["kind"]);
        if kind == "delivery" {
            delivery_steps.insert(text(&step["delivery"]["id"]), index);
            continue;
        }
        let id = record_id(step, kind);
        let event = &step["event"];
        match kind {
            "attempt" | "proof" => {
                let delivery = if kind == "attempt" {
                    let reference = &step["ref"];
                    deliveries
                        .get(&(text(&step["taskId"]), text(&reference["version"]["commit"])))
                        .and_then(|candidates| {
                            matching_proof_delivery(candidates, reference.get("check"))
                        })
                } else {
                    None
                };
                if let Some(item) = delivery {
                    matched_deliveries.insert(text(&item["id"]));
                }
                let snapshot = delivery
                    .and_then(|item| history.snapshots.get(text(&item["taskDigest"])).copied());
                let parent = if kind == "proof" {
                    "proof".to_owned()
                } else {
                    task_id(text(&step["taskId"]))
                };
                graph.attach(
                    attempt(step, kind, index, &id, delivery, snapshot, labels),
                    &parent,
                );
            }
            "plan" | "edit" => {
                graph.attach(plan(step, kind, index, &id, &input.names, labels), "plan");
                if kind == "edit" {
                    for task in list(&step["edit"]["affectedTasks"]) {
                        graph.connect(&id, &task_id(text(task)), "decision");
                    }
                }
            }
            "recheck" => {
                let results = list(&step["results"]);
                let status = if results.iter().any(|result| result["passed"] != true) {
                    "failed"
                } else if results.iter().any(|result| result["conditional"] == true) {
                    "conditional"
                } else {
                    "passed"
                };
                let mut node = step_node(
                    step,
                    index,
                    &id,
                    "check",
                    &labels.text("重新检查"),
                    status,
                    labels,
                );
                recheck_sections(&mut sections(&mut node, labels), results, &input.names);
                let parent = match results {
                    [only] => task_id(text(&only["taskId"])),
                    _ => "plan".into(),
                };
                graph.attach(node, &parent);
            }
            "approval" => {
                let approved = event["type"] == "plan_approved";
                let title = if approved {
                    "你批准了研究计划，Agent 开始工作"
                } else {
                    "研究计划等你批准"
                };
                let mut node = step_node(
                    step,
                    index,
                    &id,
                    "decision",
                    &labels.text(title),
                    if approved { "human" } else { "pending" },
                    labels,
                );
                sections(&mut node, labels).add("保存的记录", text(&event["message"]), false);
                graph.add(node);
                graph.connect("plan", &id, "decision");
            }
            "evaluation" => {
                let mut node = step_node(
                    step,
                    index,
                    &id,
                    "acceptance",
                    &labels.text("独立验收完整原题"),
                    text(&step["outcome"]),
                    labels,
                );
                let status = step["status"]
                    .as_str()
                    .map_or_else(|| labels.text("验收中"), str::to_owned);
                sections(&mut node, labels).add("独立验收结论", &status, false);
                graph.attach(node, "evaluation");
            }
            "notice" | "stop" | "end" => {
                let (record_kind, status) = match kind {
                    "notice" => ("finding", "recorded"),
                    "stop" if event["type"] != "cancelled" => ("outcome", "failed"),
                    "end" if step["status"] == "error" => ("outcome", "failed"),
                    _ => ("outcome", "recorded"),
                };
                let title = if kind == "end" {
                    labels.text("运行结束")
                } else {
                    text(&event["message"]).to_owned()
                };
                let mut node = step_node(step, index, &id, record_kind, &title, status, labels);
                let task = text(&event["details"]["taskId"]);
                let parent = if kind == "end" || task.is_empty() {
                    "problem".to_owned()
                } else {
                    task_id(task)
                };
                if kind != "end" {
                    sections(&mut node, labels).add("保存的记录", &title, false);
                }
                graph.attach(node, &parent);
            }
            _ => {}
        }
    }
    for delivery in &input.deliveries {
        let id = text(&delivery["id"]);
        if !matched_deliveries.contains(id) {
            unmatched_delivery(graph, delivery, delivery_steps.get(id).copied(), labels);
        }
    }
}

fn identity(value: &Value) -> String {
    match value {
        Value::Null => "NaN".to_owned(),
        Value::String(value) => value.clone(),
        value => value.to_string(),
    }
}

fn record_id(step: &Value, kind: &str) -> String {
    let reference = &step["ref"];
    let timestamp = &step["at"];
    let value = match kind {
        "plan" => identity(&step["plan"]["observation"]),
        "edit" => text(&step["edit"]["id"]).to_owned(),
        "notice" | "stop" | "approval" => identity(&step["event"]["sequence"]),
        "attempt" => {
            let reused = step["reused"] == true;
            let stamp = if reused {
                timestamp
            } else {
                first(&[&reference["check"]["at"], timestamp])
            };
            format!(
                "{}:{}:{reused}:{}",
                text(&step["taskId"]),
                text(&reference["version"]["commit"]),
                identity(stamp)
            )
        }
        "proof" => format!(
            "{}:{}",
            text(&reference["version"]["commit"]),
            identity(timestamp)
        ),
        _ => identity(timestamp),
    };
    format!("record:{kind}:{value}")
}

fn step_node(
    step: &Value,
    index: usize,
    id: &str,
    kind: &str,
    title: &str,
    status: &str,
    labels: &Labels<'_>,
) -> Value {
    let mut node = node(id, kind, title, status);
    timestamp(&mut node, &step["at"]);
    node["action"] = record_action(labels, index, false);
    node
}

fn attempt(
    step: &Value,
    kind: &str,
    index: usize,
    id: &str,
    delivery: Option<&Value>,
    snapshot: Option<&Value>,
    labels: &Labels<'_>,
) -> Value {
    let proof = kind == "proof";
    let reference = &step["ref"];
    let check = &reference["check"];
    let version = &reference["version"];
    let outcome = text(&step["outcome"]);
    let title = if proof {
        labels.text(if step["assembled"] == true {
            "组装完整证明"
        } else {
            "完整证明"
        })
    } else {
        let mut title = labels.attempt(&step["number"]);
        if step["reused"] == true {
            title.push_str(" · ");
            title.push_str(&labels.text("沿用上次检查"));
        }
        title
    };
    let mut node = step_node(
        step,
        index,
        id,
        if proof { "check" } else { "attempt" },
        &title,
        outcome,
        labels,
    );
    let summary = if proof {
        &check["headline"]
    } else {
        first(&[&step["note"], &check["headline"]])
    };
    optional(&mut node, "summary", summary);
    if !proof {
        optional(&mut node, "taskId", &step["taskId"]);
    }
    let conclusion = check["headline"].as_str().map_or_else(
        || {
            labels.text(match outcome {
                "passed" => "Lean 检查通过",
                "conditional" => "有条件通过：依赖的任务还没有证完",
                "failed" => "未通过",
                _ => "检查中",
            })
        },
        str::to_owned,
    );
    let mut sections = sections(&mut node, labels);
    sections.add("Agent", text(&step["workerId"]), false);
    sections.add("检查结论", &conclusion, false);
    let snapshot = snapshot.unwrap_or(&Value::Null);
    sections.add("这一版的声明", text(&snapshot["type"]), true);
    sections.add("这一版的思路", text(&snapshot["informalProof"]), false);
    if let Some(delivery) = delivery {
        delivery_sections(&mut sections, delivery);
    } else if !proof {
        sections.add("提交说明", text(&step["note"]), false);
    }
    sections.add("提交版本", text(&version["commit"]), true);
    sections.add("检查回执", &strings(&check["receiptIds"], "\n"), true);
    if !proof {
        sections.add("上一版", text(&step["previous"]["version"]["commit"]), true);
    }
    if !version.is_null() {
        let path = first(&[&check["file"], &version["file"]])
            .as_str()
            .unwrap_or("Submission.lean");
        let mut source = json!({ "name": path, "commit": version["commit"] });
        if let Some(delivery) = delivery {
            optional(&mut source, "sha256", &delivery["sourceDigest"]);
        }
        node["source"] = source;
        node["action"] = record_action(labels, index, !version["source"].is_null());
    }
    node
}

fn recheck_sections(
    sections: &mut Sections<'_>,
    results: &[Value],
    names: &HashMap<String, String>,
) {
    for result in results {
        let reference = &result["ref"];
        let outcome = if result["passed"] == true {
            if result["conditional"] == true {
                "有条件通过"
            } else {
                "通过"
            }
        } else {
            "未通过"
        };
        let mut conclusion = sections.labels.text(outcome);
        let headline = text(&reference["check"]["headline"]);
        if !headline.is_empty() {
            conclusion.push('\n');
            conclusion.push_str(headline);
        }
        sections.push(
            &format!(
                "{} · {}",
                name(names, text(&result["taskId"])),
                sections.labels.text("重新检查")
            ),
            &conclusion,
            false,
        );
        sections.add("提交版本", text(&reference["version"]["commit"]), true);
        sections.add(
            "检查回执",
            &strings(&reference["check"]["receiptIds"], "\n"),
            true,
        );
    }
}

fn item_name(item: &Value) -> &str {
    text(first(&[&item["name"], &item["id"]]))
}

fn item_type(item: &Value) -> &str {
    text(first(&[&item["type"], &item["objective"]]))
}

fn plan(
    step: &Value,
    kind: &str,
    index: usize,
    id: &str,
    names: &HashMap<String, String>,
    labels: &Labels<'_>,
) -> Value {
    let edit = kind == "edit";
    let title = if edit {
        "你修改了计划"
    } else if step["first"] == true {
        "拟定计划"
    } else {
        "调整计划"
    };
    let status = if edit {
        if step["edit"]["status"] == "rejected" {
            "failed"
        } else {
            "human"
        }
    } else {
        "recorded"
    };
    let mut node = step_node(
        step,
        index,
        id,
        if edit { "decision" } else { "plan" },
        &labels.text(title),
        status,
        labels,
    );
    let plan = &step["plan"];
    let mut sections = sections(&mut node, labels);
    let added = list(&plan["added"])
        .iter()
        .map(|item| {
            format!(
                "{}\n{}\n{}",
                item_name(item),
                item_type(item),
                text(&item["informalProof"])
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    sections.add("新增任务", &added, false);
    let changed = list(&plan["changed"])
        .iter()
        .map(|change| {
            let before = &change["before"];
            let after = &change["after"];
            format!(
                "{}\n{}\n→ {}\n{}\n{}: {} → {}",
                item_name(after),
                item_type(before),
                item_type(after),
                text(&after["informalProof"]),
                labels.text("依赖"),
                strings(&before["dependsOn"], ", "),
                strings(&after["dependsOn"], ", ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    sections.add("修改的任务", &changed, false);
    let removed = list(&plan["removed"])
        .iter()
        .map(item_name)
        .collect::<Vec<_>>()
        .join("\n");
    sections.add("移除任务", &removed, false);
    if edit {
        sections.add(
            "涉及任务",
            &strings(&step["edit"]["affectedTasks"], "\n"),
            false,
        );
        recheck_sections(&mut sections, list(&step["results"]), names);
    }
    node
}

fn delivery_sections(sections: &mut Sections<'_>, delivery: &Value) {
    sections.add("交付内容", text(&delivery["summary"]), false);
    if delivery["finding"] != delivery["summary"] {
        sections.add("研究全文", text(&delivery["finding"]), false);
    }
    sections.add("声明", text(&delivery["statement"]), true);
    sections.add("使用的前提", &strings(&delivery["premises"], "\n"), false);
    let dependencies = list(&delivery["dependencies"])
        .iter()
        .map(|item| format!("{} · {}", text(&item["taskId"]), text(&item["taskDigest"])))
        .collect::<Vec<_>>()
        .join("\n");
    sections.add("输入版本", &dependencies, true);
    sections.add(
        "尚待证明",
        &strings(&delivery["remainingObligations"], "\n"),
        false,
    );
    sections.add("证据引用", &strings(&delivery["evidenceRefs"], "\n"), true);
    let references = &delivery["actualReferences"];
    let uses = list(&references["statement"])
        .iter()
        .chain(list(&references["proof"]))
        .map(|item| format!("{} · {}", text(&item["name"]), text(&item["file"])))
        .collect::<Vec<_>>()
        .join("\n");
    sections.add("实际引用", &uses, true);
    let receipts = list(&delivery["evidence"]["verification"]["results"])
        .iter()
        .map(|item| text(&item["receiptId"]))
        .collect::<Vec<_>>()
        .join("\n");
    sections.add("检查回执", &receipts, true);
    sections.add("任务版本", text(&delivery["taskDigest"]), true);
}

fn unmatched_delivery(
    graph: &mut RouteGraph,
    delivery: &Value,
    step_index: Option<usize>,
    labels: &Labels<'_>,
) {
    let id = format!("delivery:{}", text(&delivery["id"]));
    let kind = text(&delivery["kind"]);
    let title = match kind {
        "review" => "审阅意见",
        "failure" => "失败报告",
        "proof" => "完整证明",
        _ => "研究发现",
    };
    let status = match text(&delivery["status"]) {
        "verified" | "accepted" => "passed",
        "failed" | "changes_requested" => "failed",
        "conditional" => "conditional",
        _ => "recorded",
    };
    let node_kind = if matches!(kind, "review" | "statement-review") {
        "review"
    } else {
        "finding"
    };
    let mut node = node(&id, node_kind, &labels.text(title), status);
    optional(&mut node, "taskId", &delivery["taskId"]);
    optional(&mut node, "summary", &delivery["summary"]);
    delivery_sections(&mut sections(&mut node, labels), delivery);
    timestamp(&mut node, &delivery["createdAt"]);
    if let Some(index) = step_index {
        node["action"] = record_action(labels, index, false);
    }
    let commit = text(&delivery["commit"]);
    if !commit.is_empty() {
        let mut source = json!({ "name": "Submission.lean", "commit": commit });
        optional(&mut source, "sha256", &delivery["sourceDigest"]);
        node["source"] = source;
    }
    let task = text(&delivery["taskId"]);
    let parent = if !task.is_empty() {
        task_id(task)
    } else if kind == "review" {
        format!("review:{}", text(&delivery["producer"]))
    } else {
        "problem".to_owned()
    };
    graph.attach(node, &parent);
    for dependency in list(&delivery["dependencies"]) {
        graph.connect(&task_id(text(&dependency["taskId"])), &id, "reference");
    }
}
