//! Render the exact tasks, assignments and receipts behind archived contributions.
use super::*;

fn task(record: &Value) -> String {
    format!(
        "{}@{}",
        display(&record["taskId"]),
        default(&record["taskDigest"], "unknown")
    )
}
fn observation(input: &Value, suffix: &str) -> String {
    if input["status"] == "recorded" {
        format!("{}{suffix}", display(&input["value"]))
    } else {
        format!(
            "{} ({})",
            display(&input["status"]),
            display(&input["reason"])
        )
    }
}
fn evidence(item: &Value) -> String {
    if item["kind"] == "journal" {
        format!("journal line {}", display(&item["line"]))
    } else {
        display(&item["path"])
    }
}
fn recorded_ids(v: &Value) -> String {
    nonempty(joined(v, ", "), "none recorded")
}

pub fn render(flow: &Value) -> String {
    let mut text = String::new();
    section(
        &mut text,
        "Contribution flow",
        &format!(
            "Evidence: {}; journal binding: {}; execution history: {}.",
            display(&flow["evidence"]),
            display(&flow["coverage"]["journal"]),
            display(&flow["coverage"]["executionHistory"])
        ),
    );
    text.push_str("\nTimes are recorded Unix milliseconds; elapsed values require exact identities and both endpoints. The first observed start belongs to the supplied journal prefix. Missing evidence and clock/order conflicts remain unknown or ambiguous.\n");
    let sources = rows(&flow["sources"]);
    let obligations = rows(&flow["obligations"]);
    let source_rows = sources.iter().map(|s| {
        vec![
            display(&s["deliveryId"]),
            task(s),
            display(&s["status"]),
            display(&s["currentTaskVersion"]),
            observation(&s["created"], ""),
            observation(&s["publication"], ""),
            nonempty(
                rows(&s["proposals"])
                    .iter()
                    .map(|p| {
                        format!(
                            "{}@{}",
                            display(&p["task"]["id"]),
                            display(&p["taskDigest"])
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                "none recorded",
            ),
        ]
    });
    let source_text = if sources.is_empty() {
        "No research deliveries recorded.".into()
    } else {
        table(
            &[
                "Delivery",
                "Source task / version",
                "Status",
                "Current version",
                "Created",
                "Published in this run",
                "Proposals",
            ],
            source_rows,
        )
    };
    section(&mut text, "Research sources", &source_text);
    let obligation_rows = obligations.iter().map(|item| {
        let mut row = vec![
            task(item),
            display(&item["currentTaskVersion"]),
            display(&item["status"]),
            rows(&item["attempts"]).len().to_string(),
            recorded_ids(&item["checkIds"]),
        ];
        for key in [
            "plannedConsumers",
            "proofConsumers",
            "statementConsumers",
            "conditionalConsumers",
        ] {
            row.push(recorded_ids(&item["uses"][key]));
        }
        row.push(display(&item["referenceCoverage"]));
        row
    });
    let obligation_text = if obligations.is_empty() {
        "No typed contribution obligations recorded.".into()
    } else {
        table(
            &[
                "Task / version",
                "Current version",
                "Execution",
                "Assignments",
                "Check IDs",
                "Planned consumers",
                "Proof consumers",
                "Statement consumers",
                "Conditional consumers",
                "Reference coverage",
            ],
            obligation_rows,
        )
    };
    section(
        &mut text,
        "Versioned contribution obligations",
        &obligation_text,
    );
    // A source and its obligation can name the same assignment. The most recent
    // value keeps the position of its first observation in the historical report.
    let mut indexes = std::collections::HashMap::new();
    let mut attempts = Vec::new();
    for item in obligations
        .iter()
        .chain(sources)
        .flat_map(|item| rows(&item["attempts"]))
    {
        let key = (
            item["taskId"].as_str(),
            item["taskDigest"].as_str(),
            item["assignmentKey"].as_str(),
        );
        if let Some(&index) = indexes.get(&key) {
            attempts[index] = item;
        } else {
            indexes.insert(key, attempts.len());
            attempts.push(item);
        }
    }
    if !attempts.is_empty() {
        section(
            &mut text,
            "Contribution execution observations",
            &table(
                &[
                    "Task / version",
                    "Assignment",
                    "Worker",
                    "Identity",
                    "Assignment occurrences",
                    "Assigned",
                    "Observed starts",
                    "First observed start",
                    "Assignment to start",
                ],
                attempts.iter().map(|a| {
                    vec![
                        task(a),
                        display(&a["assignmentKey"]),
                        display(&a["workerId"]),
                        display(&a["identity"]["status"]),
                        rows(&a["assignments"]).len().to_string(),
                        observation(&a["assigned"], ""),
                        rows(&a["starts"]).len().to_string(),
                        observation(&a["firstObservedStart"], ""),
                        observation(&a["assignedToFirstObservedStartMs"], " ms"),
                    ]
                }),
            ),
        );
        let mut starts = vec![];
        let mut ready = vec![];
        for attempt in attempts {
            for s in rows(&attempt["starts"]) {
                starts.push(vec![
                    display(&attempt["assignmentKey"]),
                    display(&s["turnId"]),
                    display(&s["threadId"]),
                    observation(&s["at"], ""),
                    evidence(&s["evidence"]),
                ]);
            }
            for r in rows(&attempt["ready"]) {
                ready.push(vec![
                    display(&r["id"]),
                    task(attempt),
                    display(&attempt["assignmentKey"]),
                    display(&r["status"]),
                    display(&r["evidenceKind"]),
                    r["conditions"].to_string(),
                    display(&r["snapshotCommit"]),
                    observation(&r["requested"], ""),
                    observation(&r["frozen"], ""),
                    recorded_ids(&r["checkIds"]),
                    observation(&r["readyToCheckMs"], " ms"),
                    observation(&r["frozenToCheckMs"], " ms"),
                ]);
            }
        }
        if !starts.is_empty() {
            section(
                &mut text,
                "Recorded task starts",
                &table(&["Assignment", "Turn", "Thread", "At", "Evidence"], starts),
            );
        }
        if !ready.is_empty() {
            section(
                &mut text,
                "Readiness and frozen checks",
                &table(
                    &[
                        "Ready ID",
                        "Task / version",
                        "Assignment",
                        "Status",
                        "Evidence kind",
                        "Conditions",
                        "Snapshot",
                        "Requested",
                        "First frozen",
                        "Check IDs",
                        "Ready to verification start",
                        "Frozen to verification start",
                    ],
                    ready,
                ),
            );
        }
    }
    if !rows(&flow["checks"]).is_empty() {
        let checks = rows(&flow["checks"]).iter().map(|c| {
            vec![
                display(&c["id"]),
                task(c),
                display(&c["commit"]),
                nonempty(joined(&c["receiptIds"], ", "), "unknown"),
                rows(&c["storedAs"])
                    .iter()
                    .map(|s| format!("{}: {}", display(&s["kind"]), display(&s["recordedProof"])))
                    .collect::<Vec<_>>()
                    .join("; "),
                recorded_ids(&c["readyIds"]),
                display(&c["evidenceKind"]),
                c["conditions"].to_string(),
                observation(&c["started"], ""),
                observation(&c["checked"], ""),
                observation(&c["integrated"], ""),
                observation(&c["checkDurationMs"], " ms"),
                observation(&c["checkedToIntegratedMs"], " ms"),
            ]
        });
        section(
            &mut text,
            "Contribution check observations",
            &table(
                &[
                    "Check ID",
                    "Task / version",
                    "Source commit",
                    "Lean receipts",
                    "Stored as / proof status",
                    "Ready IDs",
                    "Evidence kind",
                    "Conditions",
                    "Verification start",
                    "Verification end",
                    "Integrated",
                    "Check duration",
                    "Check end to integration",
                ],
                checks,
            ),
        );
        text.push_str("\nA stored check can appear at multiple paths under one Check ID. Ready IDs identify submissions; Lean receipts identify checks. Worker snapshots and merged commits are connected only by their exact recorded check identities. Cached verification can predate readiness; no waiting time is inferred in that case.\n");
    }
    if !rows(&flow["modelReportedUses"]).is_empty() {
        section(
            &mut text,
            "Model-reported contribution origins",
            &table(
                &[
                    "Entry",
                    "Consumer",
                    "Declaration",
                    "Status",
                    "Origin",
                    "Delivery",
                ],
                rows(&flow["modelReportedUses"]).iter().map(|u| {
                    vec![
                        display(&u["id"]),
                        display(&u["consumer"]["taskId"]),
                        display(&u["declaration"]["name"]),
                        display(&u["status"]),
                        display(&u["attribution"]),
                        u.get("deliveryId")
                            .map_or_else(|| "run-original".into(), display),
                    ]
                }),
            ),
        );
        text.push_str("\nReported origins do not establish historical authorship. Recorded proof, statement and conditional consumers are shown separately above.\n");
    }
    if !rows(&flow["unresolved"]).is_empty() {
        section(
            &mut text,
            "Unresolved contribution records",
            &table(
                &["Event", "Evidence", "Reason"],
                rows(&flow["unresolved"]).iter().map(|r| {
                    vec![
                        display(&r["event"]),
                        evidence(&r["evidence"]),
                        display(&r["reason"]),
                    ]
                }),
            ),
        );
    }
    text
}
