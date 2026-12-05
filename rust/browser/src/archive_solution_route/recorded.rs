use super::{Language, Process, Record, Run, action, goal, optional};
use crate::solution_route_model::build_recorded_route;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    id: String,
    theorem: Option<String>,
    objective: String,
    status: String,
    check_status: Option<String>,
    dependencies: Vec<String>,
    attempts: u32,
    proof_commit: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Event {
    kind: String,
    at: String,
    task_id: Option<String>,
    status: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Delivery {
    id: String,
    kind: String,
    status: String,
    at: String,
    task_id: Option<String>,
    summary: String,
    worker_id: Option<String>,
    role: Option<String>,
    commit: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Review {
    status: String,
    summary: Option<String>,
}

fn status(value: Option<&str>) -> &'static str {
    match value {
        Some(
            "kernel_verified" | "evaluated_passed" | "passed" | "accepted" | "integrated"
            | "verified",
        ) => "passed",
        Some(
            "failed" | "evaluated_failed" | "runtime_error" | "changes_requested" | "blocked"
            | "limit_reached",
        ) => "failed",
        Some("running" | "researching" | "assigned" | "checking") => "running",
        Some("pending") => "pending",
        Some("conditional") => "conditional",
        _ => "recorded",
    }
}

pub(super) fn build(record: &Record, process: &Process, run: &Run, lang: Language) -> Value {
    let known: HashSet<_> = run.tasks.iter().map(|task| task.id.as_str()).collect();
    let owner = |task: Option<&str>| {
        task.filter(|id| known.contains(*id))
            .map_or_else(|| "problem".to_owned(), |id| format!("task:{id}"))
    };
    let open = |node: &str, step: &str, code: bool| {
        let mut target = json!({ "run": run.run_id, "node": node, "step": step });
        if code {
            target["code"] = "source".into();
        }
        action(lang.text("打开原始记录", "Open the saved record"), target)
    };
    let checks = run.checks.as_deref().unwrap_or_default();
    let tasks = run.tasks.iter().map(|task| {
        let id = format!("task:{}", task.id);
        let check_status = task.check_status.as_deref().or_else(|| {
            checks.iter().filter(|check| check.scope == "task" && check.task_id.as_deref() == Some(task.id.as_str()))
                .max_by(|left, right| left.at.cmp(&right.at)).map(|check| check.status.as_str())
        });
        let dependencies: Vec<_> = task.dependencies.iter().filter(|id| known.contains(id.as_str()))
            .map(|id| format!("task:{id}")).collect();
        let state = format!("{} · {} {}", task.status, task.attempts, lang.text("次尝试", "attempts"));
        let mut sections = vec![
            lang.section("任务目标", "Task objective", &task.objective),
            lang.section("保存的任务状态", "Saved task state", &state),
        ];
        if let Some(verdict) = check_status.filter(|value| !value.is_empty()) {
            sections.push(lang.section("对应的检查结果", "Corresponding check result", verdict));
        }
        if !task.dependencies.is_empty() {
            sections.push(lang.code_section("保存的任务依赖", "Saved task dependencies", &task.dependencies.join("\n")));
        }
        if let Some(theorem) = task.theorem.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.code_section("声明", "Declaration", theorem));
        }
        if let Some(commit) = task.proof_commit.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.code_section("证明版本", "Proof commit", commit));
        }
        json!({ "id": id, "kind": "task", "taskId": task.id, "title": task.theorem.as_deref().unwrap_or(&task.id),
            "summary": task.objective, "status": status(if task.status == "completed" { check_status } else { Some(&task.status) }),
            "dependencies": dependencies, "sections": sections, "action": open(&id, "", false) })
    }).collect();
    let mut records = Vec::new();
    for (index, event) in run.events.iter().enumerate() {
        let check = event.kind == "lean-check";
        if check && !checks.is_empty() {
            continue;
        }
        let plan = event.kind == "plan-edit";
        let kind = if plan {
            "plan"
        } else if check {
            "check"
        } else {
            "finding"
        };
        let title = if plan {
            lang.text("调整任务计划", "Revise the task plan")
        } else {
            &event.kind
        };
        let id = format!("event:{index}");
        let parent = owner(event.task_id.as_deref());
        let mut sections = vec![lang.section("事件类型", "Recorded event", &event.kind)];
        if let Some(message) = event.message.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.section("保存的内容", "Saved content", message));
        }
        if let Some(verdict) = event.status.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.section("状态", "Status", verdict));
        }
        let mut node = json!({ "id": id, "kind": kind, "title": title, "status": status(event.status.as_deref()),
            "at": event.at, "parentId": parent, "sections": sections });
        optional(&mut node, "taskId", event.task_id.as_deref());
        optional(&mut node, "summary", event.message.as_deref());
        if plan
            || check
            || event
                .message
                .as_ref()
                .is_some_and(|value| !value.is_empty())
        {
            node["action"] = open(if plan { "plan" } else { &parent }, &id, false);
        }
        records.push(node);
    }
    for delivery in run.deliveries.as_deref().unwrap_or_default() {
        let (kind, title) = match delivery.kind.as_str() {
            "review" => ("review", lang.text("审阅意见", "Review")),
            "proof" => ("proof", lang.text("证明候选", "Proof candidate")),
            "failure" => ("attempt", lang.text("受阻尝试", "Blocked attempt")),
            _ => (
                "finding",
                lang.text("研究发现与进展", "Research finding and progress"),
            ),
        };
        let parent = owner(delivery.task_id.as_deref());
        let to = if delivery.task_id.as_ref().is_some_and(|id| !id.is_empty()) {
            &parent
        } else if kind == "review" {
            "review"
        } else {
            "problem"
        };
        let id = format!("delivery:{}", delivery.id);
        let mut sections = vec![
            lang.section(
                "完整研究记录",
                "Complete saved research record",
                &delivery.summary,
            ),
            lang.section(
                "交付类型与状态",
                "Delivery kind and status",
                &format!("{} · {}", delivery.kind, delivery.status),
            ),
        ];
        let contributor = [delivery.worker_id.as_deref(), delivery.role.as_deref()]
            .into_iter()
            .flatten()
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if !contributor.is_empty() {
            sections.push(lang.section("记录的参与者", "Recorded contributor", &contributor));
        }
        if let Some(commit) = delivery.commit.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.code_section("源码版本", "Source commit", commit));
        }
        let mut node = json!({ "id": id, "kind": kind, "title": title, "status": status(Some(&delivery.status)),
            "at": delivery.at, "parentId": parent, "summary": delivery.summary,
            "sections": sections, "action": open(to, &id, false) });
        optional(&mut node, "taskId", delivery.task_id.as_deref());
        records.push(node);
    }
    for check in checks {
        let parent = owner(check.task_id.as_deref());
        let original = check.scope == "original";
        let to = if original { "original" } else { &parent };
        let title = if original {
            lang.text("完整原题检查", "Whole-problem check")
        } else {
            lang.text("任务证明检查", "Task proof check")
        };
        let dig = check
            .source_digest
            .as_deref()
            .filter(|value| !value.is_empty());
        let source =
            dig.and_then(|digest| process.sources.get(digest).map(|source| (digest, source)));
        let id = format!("check:{}", check.id);
        let mut sections = vec![lang.section("检查结果", "Check result", &check.status)];
        if let Some(diagnostics) = check
            .diagnostics
            .as_deref()
            .filter(|value| !value.is_empty())
        {
            sections.push(lang.code_section(
                "完整检查反馈",
                "Complete check feedback",
                diagnostics,
            ));
        }
        if !check.receipt_ids.is_empty() {
            sections.push(lang.code_section(
                "保存的回执",
                "Saved receipts",
                &check.receipt_ids.join("\n"),
            ));
        }
        if let Some(digest) = dig {
            sections.push(lang.code_section(
                "检查的源码 SHA-256",
                "Checked source SHA-256",
                digest,
            ));
        }
        let mut node = json!({ "id": id, "kind": "check", "title": title, "status": status(Some(&check.status)),
            "at": check.at, "parentId": parent, "summary": check.status, "sections": sections,
            "action": open(to, &id, source.is_some()) });
        optional(&mut node, "taskId", check.task_id.as_deref());
        if let Some((digest, source)) = source {
            let mut source = json!({ "name": source.path, "sha256": digest });
            optional(&mut source, "commit", check.commit.as_deref());
            node["source"] = source;
        }
        records.push(node);
    }
    if let Some(review) = &run.review {
        let mut sections = vec![lang.section("审阅状态", "Review status", &review.status)];
        if let Some(summary) = review.summary.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.section("审阅正文", "Review text", summary));
        }
        let mut node = json!({ "id": "review-state", "kind": "review", "title": lang.text("保存的审阅结论", "Saved review conclusion"),
            "status": status(Some(&review.status)), "parentId": "problem", "sections": sections, "action": open("review", "", false) });
        optional(&mut node, "at", run.finished_at.as_deref());
        optional(&mut node, "summary", review.summary.as_deref());
        records.push(node);
    }
    let accepted = record.campaign.as_ref().filter(|campaign| {
        campaign.run_id == run.run_id && run.result_status.as_deref() == Some("evaluated_passed")
    });
    let outcome = if accepted.is_some()
        || run
            .result_status
            .as_ref()
            .is_some_and(|value| !value.is_empty())
        || run
            .finished_at
            .as_ref()
            .is_some_and(|value| !value.is_empty())
    {
        let saved = run.result_status.as_deref().unwrap_or(&run.phase);
        let mut sections = vec![lang.section("保存的结果", "Saved outcome", saved)];
        if let Some(reason) = run.reason.as_deref().filter(|value| !value.is_empty()) {
            sections.push(lang.section("结束原因", "Reason the run ended", reason));
        }
        let (id, kind, title) = if let Some(campaign) = accepted {
            sections.push(lang.code_section(
                "最终证明 SHA-256",
                "Final proof SHA-256",
                &campaign.proof_sha256,
            ));
            sections.push(lang.code_section(
                "独立验收回执",
                "Independent acceptance receipts",
                &campaign.kernel_receipt_ids.join("\n"),
            ));
            (
                "acceptance",
                "acceptance",
                lang.text(
                    "完整原题通过本地独立验收",
                    "Original problem passed independent local acceptance",
                ),
            )
        } else {
            ("end", "outcome", lang.text("本轮结果", "Run outcome"))
        };
        Some(json!({ "id": id, "kind": kind, "title": title,
            "status": status(Some(saved)), "at": run.finished_at.as_deref().unwrap_or(&record.updated_at),
            "summary": run.reason.as_deref().unwrap_or(saved), "sections": sections, "action": open(id, id, false) }))
    } else {
        None
    };
    let partial = run.tasks.is_empty() && records.is_empty();
    let mut route = build_recorded_route(
        format!("{}:recorded:{}", record.id, run.run_id),
        lang.text("真实解题路线", "Recorded solution route"),
        lang.code(),
        goal(record, lang),
        tasks,
        records,
        outcome,
        partial,
    );
    let edges = route["edges"]
        .as_array_mut()
        .expect("the route builder supplies edges");
    if accepted.is_some() {
        let integrated: HashSet<_> = run
            .tasks
            .iter()
            .filter(|task| task.status == "integrated")
            .map(|task| format!("task:{}", task.id))
            .collect();
        edges.retain(|edge| {
            edge["kind"] != "integration"
                || edge["from"]
                    .as_str()
                    .is_some_and(|from| integrated.contains(from))
        });
    } else {
        for edge in edges
            .iter_mut()
            .filter(|edge| edge["kind"] == "integration")
        {
            edge["kind"] = "sequence".into();
        }
    }
    route
}
