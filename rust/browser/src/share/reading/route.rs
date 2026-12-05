use super::super::Share;
use crate::{browser::translated, solution_route_model::build_recorded_route};
use js_sys::Function;
use serde_json::{Value, json};
use theoremos_lean_source::outline::headings;

fn section(parts: &mut Vec<Value>, title: String, text: &str, code: bool) {
    if !text.trim().is_empty() {
        if code {
            parts.push(json!({ "title": title, "text": text, "code": true }));
        } else {
            parts.push(json!({ "title": title, "text": text }));
        }
    }
}

pub(super) fn recorded(share: &Share, language: &str, id: String, labels: &Function) -> Value {
    let t = |key| translated(labels, key, &[]);
    let task = share
        .formalization
        .as_ref()
        .map_or(&share.task, |candidate| &candidate.original);
    let reading = share.reading.as_ref();
    let mut parts = Vec::new();
    section(&mut parts, t("原题"), task, false);
    if let Some(reading) = reading {
        section(
            &mut parts,
            t("前提"),
            &reading.conditions.join("\n\n"),
            false,
        );
    }
    let goal = json!({
        "id": "problem", "kind": "problem", "title": share.title, "status": "recorded",
        "summary": task, "sections": parts,
    });
    let tasks: Vec<_> = reading.into_iter().flat_map(|reading| &reading.tasks).map(|task| {
        let mut parts = Vec::new();
        let conditions = task.conditions.iter().map(|item| format!("{} · {}", item.task_id, item.version))
            .collect::<Vec<_>>().join("\n");
        let receipts = task.proof.as_ref().map(|proof| proof.receipt_ids.join("\n"));
        let premises = task.premises.join("\n\n");
        for (label, text, code) in [
            ("数学陈述", task.statement.as_deref(), false),
            ("Lean 声明", task.lean_statement.as_deref(), true),
            ("前提", Some(premises.as_str()), false),
            ("输入版本", Some(conditions.as_str()), true),
            ("推导思路", task.reasoning.as_deref(), false),
            ("研究发现", task.finding.as_deref(), false),
            ("任务版本", Some(task.version.as_str()), true),
            ("检查回执", receipts.as_deref(), true),
            ("对应源码", task.source.as_ref().map(|source| source.code.as_str()), true),
        ] {
            if let Some(text) = text { section(&mut parts, t(label), text, code) }
        }
        let status = match task.status.as_str() {
            "verified" | "accepted" | "passed" | "kernel_verified" => "passed",
            "conditional" => "conditional",
            "failed" => "failed",
            _ => "recorded",
        };
        let dependencies: Vec<_> = task.dependencies.iter().map(|id| format!("task:{id}")).collect();
        let mut node = json!({
            "id": format!("task:{}", task.id), "kind": "task", "title": task.title,
            "status": status, "sections": parts, "dependencies": dependencies,
        });
        if let Some(summary) = task.statement.as_ref().or(task.reasoning.as_ref()) {
            node["summary"] = json!(summary);
        }
        if let Some(source) = &task.source {
            node["source"] = json!({ "name": source.file, "commit": source.commit, "sha256": source.sha256 });
        }
        node
    }).collect();
    let sections: Vec<_> = share
        .checks
        .iter()
        .map(|check| {
            let mut text = check.status.clone();
            for target in &check.targets {
                use std::fmt::Write as _;
                write!(text, "\n{}: {}", target.name, target.status).unwrap();
            }
            json!({ "title": check.label, "text": text })
        })
        .collect();
    let outcome = json!({
        "id": "acceptance", "kind": "acceptance", "title": t("独立验收完整原题"),
        "status": "passed", "sections": sections,
    });
    let source_fallback = tasks.is_empty();
    let mut model = build_recorded_route(
        id,
        &t("证明路线"),
        language,
        goal,
        tasks,
        Vec::new(),
        Some(outcome),
        false,
    );
    if source_fallback {
        let lines: Vec<_> = share.proof.split('\n').collect();
        let headings = headings(&share.proof);
        let mut declarations = Vec::new();
        let edges = model["edges"].as_array_mut().unwrap();
        for (index, heading) in headings.iter().enumerate() {
            let end = headings
                .get(index + 1)
                .map_or(lines.len(), |next| next.line - 1);
            let excerpt = lines
                .get(heading.line - 1..end)
                .unwrap_or_default()
                .join("\n");
            let mut parts = Vec::new();
            section(&mut parts, t("对应源码"), &excerpt, true);
            let id = format!("declaration:{}", heading.qualified_name);
            declarations.push(json!({
                "id": id, "kind": "declaration", "title": heading.qualified_name, "status": "recorded",
                "sections": parts, "source": { "name": "Submission.lean", "line": heading.line, "endLine": end },
            }));
            edges.push(json!({ "from": "problem", "to": id, "kind": "reference" }));
            edges.push(json!({ "from": id, "to": "acceptance", "kind": "evidence" }));
        }
        model["nodes"]
            .as_array_mut()
            .unwrap()
            .splice(1..1, declarations);
        model["basis"] = json!("source");
        model["partial"] = json!(true);
    }
    model
}
