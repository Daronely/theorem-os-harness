//! Recorded cooperative proof obligations, route changes, and task reports.
use super::*;

pub(super) fn render(out: &mut String, report: &Value) {
    let progress = &report["progress"];
    section(
        out,
        "Recorded progress",
        &format!(
            "{} checked proof tasks; {} conditional; {} completed research tasks.\n\nOpen proof tasks: {}. Dispatch counts include retries and do not measure mathematical progress.",
            display(&progress["checkedProofTasks"]),
            display(&progress["conditionalProofTasks"]),
            display(&progress["completedResearchTasks"]),
            names(&progress["openProofTasks"], "none")
        ),
    );
    let continuation = &report["continuation"];
    section(
        out,
        "Proof continuation",
        &table(
            &[
                "Original goal",
                "Recorded proof",
                "Open dependency frontier",
                "Missing tasks",
            ],
            rows(&continuation["goals"]).iter().map(|goal| {
                vec![
                    display(&goal["taskId"]),
                    display(&goal["recordedProof"]),
                    names(&goal["frontier"], "none"),
                    names(&goal["missingDependencies"], "none"),
                ]
            }),
        ),
    );
    mathematical(out, &report["mathematics"]);
    writeln!(
        out,
        "\nConsumers with checked inputs and completed planned dependencies: {}.",
        names(&continuation["continuationCandidates"], "none")
    )
    .unwrap();
    maybe_table(
        out,
        "Recorded lemma reuse",
        &[
            "Lemma",
            "Planned consumers",
            "Verified proof consumers",
            "Statement references",
            "Conditional consumers",
        ],
        rows(&continuation["reuse"]).iter().map(|item| {
            vec![
                display(&item["taskId"]),
                names(&item["plannedConsumers"], "none"),
                names(&item["proofConsumers"], "none recorded"),
                names(&item["statementConsumers"], "none recorded"),
                names(&item["conditionalConsumers"], "none recorded"),
            ]
        }),
        "No integrated lemmas with current recorded receipts.",
    );
    writeln!(out,"\nTasks without a planned path to an active original goal: {}. This does not establish that a result is mathematically unhelpful.",names(&continuation["unconnectedTasks"],"none")).unwrap();
    if !rows(&continuation["referenceCoverageMissing"]).is_empty() {
        writeln!(
            out,
            "\nActual-reference evidence unavailable for: {}.",
            joined(&continuation["referenceCoverageMissing"], ", ")
        )
        .unwrap();
    }
    scheduling::workers(out, report);
    maybe_table(
        out,
        "Routes",
        &["Route", "Objective", "Control", "Engineer", "Turns"],
        rows(&report["groups"]).iter().map(|r| {
            let mut row = fields(&r["group"], &["id", "objective", "status", "engineerId"]);
            row.push(display(&r["turns"]));
            row
        }),
        "No cooperative routes recorded.",
    );
    maybe_table(
        out,
        "Tasks",
        &[
            "Task",
            "Kind",
            "Owner",
            "Execution",
            "Proof record",
            "Planned dependencies",
        ],
        rows(&report["tasks"]).iter().map(|task| {
            let mut row = fields(task, &["id", "kind", "owner", "status"]);
            let proof = &task["proof"];
            let mut status = display(&proof["status"]);
            if truth(&proof["failureCategory"]) {
                write!(status, " ({})", display(&proof["failureCategory"])).unwrap();
            }
            row.extend([status, joined(&task["plannedDependencies"], ", ")]);
            row
        }),
        "No cooperative tasks recorded.",
    );
    for task in rows(&report["tasks"]) {
        task_details(out, task);
    }
    let reviews=rows(&report["statementReviews"]).iter().map(|r|format!("Task: {}; recorded status: {}\n\nIntent: {}\n\nLean: {}\n\nBacktranslation: {}\n\n{}",display(&r["taskId"]),display(&r["status"]),default(&r["intendedStatement"],"undefined"),default(&r["leanStatement"],"undefined"),default(&r["translation"]["mathematics"],"pending"),default(&r["summary"],""))).collect::<Vec<_>>();
    section(
        out,
        "Statement reviews",
        &if reviews.is_empty() {
            "No statement reviews recorded.".into()
        } else {
            reviews.join("\n\n---\n\n")
        },
    );
    let review = &report["review"];
    section(
        out,
        "Candidate review",
        &if truth(review) {
            format!(
                "{}; commit: {}\n\n{}",
                display(&review["status"]),
                default(&review["commit"], "undefined"),
                default(&review["summary"], "")
            )
        } else {
            "No candidate review recorded.".into()
        },
    );
    maybe_table(
        out,
        "Human edits",
        &[
            "Edit",
            "Application",
            "Proof recheck",
            "Affected tasks",
            "Reason",
        ],
        rows(&report["edits"]).iter().map(|edit| {
            vec![
                display(&edit["id"]),
                display(&edit["status"]),
                display(&edit["recheck"]["status"]),
                if edit["affectedTasks"].is_array() {
                    joined(&edit["affectedTasks"], ", ")
                } else {
                    "—".into()
                },
                display(&edit["reason"]),
            ]
        }),
        "No human edits recorded.",
    );
}
fn mathematical(out: &mut String, math: &Value) {
    let changes: Vec<_> = rows(&math["recentChanges"])
        .iter()
        .filter(|r| r["kind"] == "transition")
        .collect();
    let changes = &changes[changes.len().saturating_sub(12)..];
    let extract = |list: &Value, path: &str, separator: &str| {
        nonempty(
            rows(list)
                .iter()
                .map(|e| display(e.pointer(path).unwrap_or(&Value::Null)))
                .collect::<Vec<_>>()
                .join(separator),
            "none",
        )
    };
    maybe_table(
        out,
        "Mathematical changes",
        &[
            "At",
            "Locally checked obligations",
            "Reopened obligations",
            "Goal frontiers changed",
            "Blockers parked / reopened",
            "Advisory completed",
        ],
        changes.iter().map(|r| {
            let frontiers = rows(&r["goalFrontiers"])
                .iter()
                .map(|change| {
                    format!(
                        "{}: {} → {}",
                        display(&change["goalId"]),
                        extract(&change["before"]["frontier"], "/taskId", ", "),
                        extract(&change["after"]["frontier"], "/taskId", ", ")
                    )
                })
                .collect::<Vec<_>>()
                .join("; ");
            vec![
                date(&r["at"]),
                extract(&r["obligations"]["closed"], "/after/taskId", ", "),
                extract(&r["obligations"]["reopened"], "/after/taskId", ", "),
                nonempty(frontiers, "none"),
                format!(
                    "{} / {}",
                    extract(&r["blockers"]["parked"], "/after/id", ", "),
                    extract(&r["blockers"]["reopened"], "/after/id", ", ")
                ),
                extract(&r["advisory"]["completed"], "/after/taskId", ", "),
            ]
        }),
        "No mathematical transitions recorded in this checkpoint.",
    );
    out.push_str("\nLocal obligation checks, advisory findings and original-goal frontiers are separate. The retained window contains at most 64 changes; the event journal retains emitted transitions. Official acceptance is shown only under Evaluation.\n");
    let snapshot = &math["snapshot"];
    if !rows(&snapshot["routes"]).is_empty() {
        section(
            out,
            "Alternative proof routes",
            &table(
                &[
                    "Route",
                    "Original goal",
                    "All prerequisites",
                    "Still open",
                    "Closing declaration",
                    "Closing evidence",
                    "Evidence ready",
                    "Branch control",
                    "Parked by",
                    "Original connection",
                ],
                rows(&snapshot["routes"]).iter().map(|r| {
                    vec![
                        display(&r["routeId"]),
                        display(&r["targetTaskId"]),
                        names(&r["prerequisiteTaskIds"], "none"),
                        names(&r["remainingPrerequisiteTaskIds"], "none"),
                        display(&r["closingTaskId"]),
                        display(&r["closingStatus"]),
                        display(&r["ready"]),
                        if rows(&r["parkedBy"]).is_empty() {
                            "active"
                        } else {
                            "parked"
                        }
                        .into(),
                        names(&r["parkedBy"], "none"),
                        display(&r["connection"]),
                    ]
                }),
            ),
        );
        out.push_str("\nRoutes are alternatives (OR); prerequisites within each route are required together (AND). Checked helpers enable an original-goal attempt; the goal still needs its own check.\n");
    }
    if !rows(&snapshot["blockers"]).is_empty() {
        section(
            out,
            "Local route blockers",
            &table(
                &[
                    "Blocker",
                    "Task",
                    "Alternative branch",
                    "Mechanism",
                    "Affected inference",
                    "Scheduling state",
                    "Evidence",
                    "Reopen conditions",
                ],
                rows(&snapshot["blockers"]).iter().map(|b| {
                    vec![
                        display(&b["id"]),
                        display(&b["taskId"]),
                        default(&b["routeId"], "whole task"),
                        display(&b["mechanism"]),
                        display(&b["scope"]),
                        display(&b["status"]),
                        display(&b["evidenceStatus"]),
                        b["reopenOn"].to_string(),
                    ]
                }),
            ),
        );
        out.push_str("\nParking applies to the recorded alternative branch or whole task shown above. Other branches can continue. An advisory obstruction does not refute the original theorem.\n");
    }
}
fn task_details(out: &mut String, task: &Value) {
    section(
        out,
        &format!("Task: {}", cell(&display(&task["id"]))),
        &display(&task["objective"]),
    );
    writeln!(
        out,
        "\nControl: {}; dispatches (including retries): {}; version: {}",
        display(&task["control"]),
        display(&task["attempts"]),
        display(&task["version"])
    )
    .unwrap();
    for (field, label) in [
        ("theorem", "Declaration"),
        ("type", "Lean type"),
        ("informalStatement", "Mathematical intent"),
        ("informalProof", "Intended argument"),
    ] {
        if truth(&task[field]) {
            writeln!(out, "\n{label}: {}", display(&task[field])).unwrap();
        }
    }
    for (field, label) in [("citations", "Citations"), ("premises", "Premises")] {
        if !rows(&task[field]).is_empty() {
            writeln!(out, "\n{label}: {}", joined(&task[field], "; ")).unwrap();
        }
    }
    if truth(&task["feedback"]) {
        writeln!(
            out,
            "\nCurrent feedback ({}): {}",
            default(&task["feedbackCategory"], "undefined"),
            display(&task["feedback"])
        )
        .unwrap();
    }
    if !rows(&task["parkedBy"]).is_empty() {
        writeln!(
            out,
            "\nParked by local blockers: {}",
            joined(&task["parkedBy"], ", ")
        )
        .unwrap();
    }
    if let Some(routes) = task["parkedRoutes"].as_object() {
        for (id, blockers) in routes {
            if !rows(blockers).is_empty() {
                writeln!(
                    out,
                    "\nAlternative branch {} parked by local blockers: {}",
                    cell(id),
                    rows(blockers)
                        .iter()
                        .map(|b| cell(&display(b)))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
                .unwrap();
            }
        }
    }
    if truth(&task["finding"]) {
        writeln!(out, "\nResearch finding: {}", display(&task["finding"])).unwrap();
    }
    let proof = &task["proof"];
    if proof.get("commit").is_some() {
        writeln!(
            out,
            "\nRecorded commit: {}\n\nReceipt IDs: {}",
            display(&proof["commit"]),
            names(&proof["receiptIds"], "none")
        )
        .unwrap();
        if !rows(&proof["conditions"]).is_empty() {
            writeln!(
                out,
                "\nOpen conditions: {}",
                rows(&proof["conditions"])
                    .iter()
                    .map(|c| display(&c["taskId"]))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
            .unwrap();
        }
        writeln!(
            out,
            "\nActual Lean references: {}",
            if truth(&proof["actualReferences"]) {
                proof["actualReferences"].to_string()
            } else {
                "not recorded".into()
            }
        )
        .unwrap();
    }
}
