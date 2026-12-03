//! Team research, resource allowances, and delivery attribution.
use super::*;

pub(super) fn skill(out: &mut String, report: &Value) {
    let team = &report["agentTeam"];
    let execution = if team.is_object() {
        "Lead organizes persistent proof writers through the shared mathematical research skill."
    } else {
        "One researcher with a versioned mathematical research skill."
    };
    section(
        out,
        "Research execution",
        &format!(
            "{execution} Research sources, notes, experiments and recorded declaration artifacts describe its work. This mode has no cooperative task graph or role assignment progress."
        ),
    );
    let skill = &report["configuration"]["researchSkill"];
    if skill.is_object() {
        write!(
            out,
            "\nSkill: {}; digest: {}; loading: {}.\n",
            cell(&display(&skill["name"])),
            display(&skill["digest"]),
            display(&skill["loading"])
        )
        .unwrap();
    }
    section(
        out,
        "Research session",
        &table(
            &["Session", "Phase", "Turns", "Last activity", "At"],
            rows(&report["workers"]).iter().map(|w| {
                let mut row = fields(w, &["id", "phase", "turns"]);
                row.push(display(&w["lastActivity"]["event"]));
                row.push(date(&w["lastActivity"]["at"]));
                row
            }),
        ),
    );
    out.push_str("\nRecorded activity does not establish current process liveness or mathematical progress.\n");
    if team.is_object() {
        details(out, team);
    }
    let workers = rows(&report["workers"]);
    let recoveries: Vec<_> = workers
        .iter()
        .filter(|w| w["recovery"].is_object())
        .map(|w| {
            let mut row = fields(w, &["id"]);
            row.extend(fields(
                &w["recovery"],
                &["phase", "reason", "cycles", "waitedMs"],
            ));
            row
        })
        .collect();
    if !recoveries.is_empty() {
        section(
            out,
            "Session recovery",
            &table(
                &["Session", "Recovery", "Reason", "Cycles", "Waited ms"],
                recoveries,
            ),
        );
    }
    let failures: Vec<_> = workers
        .iter()
        .filter(|w| !w["lastFailure"].is_null() || truth(&w["error"]))
        .map(|w| {
            vec![
                display(&w["id"]),
                either(&w["failureCategory"], &w["lastFailure"]["category"]),
                either(&w["error"], &w["lastFailure"]["reason"]),
            ]
        })
        .collect();
    if !failures.is_empty() {
        section(
            out,
            "Execution failures",
            &table(&["Session", "Category", "Last failure"], failures),
        );
    }
}

fn details(out: &mut String, team: &Value) {
    let workers = rows(&team["workers"]);
    let native: Vec<_> = std::iter::once(("lead".to_owned(), &team["native"]))
        .chain(workers.iter().map(|w| (display(&w["id"]), &w["native"])))
        .filter(|(_, n)| n.is_object())
        .collect();
    if !native.is_empty() {
        section(
            out,
            "Native execution records",
            &table(
                &[
                    "Agent",
                    "Last native status",
                    "Last writer stop source",
                    "Last writer stopped at",
                ],
                native.iter().map(|(id, n)| {
                    let status = &n["status"];
                    vec![
                        id.clone(),
                        if status.is_object()
                            || status.is_array()
                            || n.get("status") == Some(&Value::Null)
                        {
                            status.to_string()
                        } else {
                            display(status)
                        },
                        display(&n["writerStop"]["source"]),
                        date(&n["writerStop"]["at"]),
                    ]
                }),
            ),
        );
        out.push_str("\nThese are historical native states and confirmed writer stops, not current process liveness or proof acceptance.\n");
    }
    let settings: Vec<_> = native
        .iter()
        .filter_map(|(id, n)| {
            n.get("runtimeConfiguration")
                .filter(|v| v.is_object())
                .map(|config| {
                    vec![
                        id.clone(),
                        display(&config["source"]),
                        config["overrides"].to_string(),
                    ]
                })
        })
        .collect();
    if !settings.is_empty() {
        section(
            out,
            "Native execution settings",
            &table(&["Agent", "Configuration source", "Overrides"], settings),
        );
        out.push_str("\nThese are requested thread settings. They do not claim a native configuration readback.\n");
    }
    let budget = &team["budget"];
    section(
        out,
        "Team budget",
        &table(
            &["Dimension", "Remaining", "Lead reserve", "Child allowance"],
            [("tokens", "Tokens"), ("turns", "Turns")].map(|(key, label)| {
                let unknown = if key == "turns" && budget["turnLimitKnown"] != true {
                    "unknown"
                } else {
                    "unlimited"
                };
                vec![
                    label.into(),
                    default(&budget["remaining"][key], unknown),
                    display(&budget["leadReserve"][key]),
                    default(&budget["childRemaining"][key], unknown),
                ]
            }),
        ),
    );
    out.push_str("\nProvider-observed request admission: already admitted requests can exceed these allowances.\n");
    let overview = &team["overview"];
    section(
        out,
        "Team runtime overview",
        &table(
            &[
                "Agent",
                "Activity",
                "Reported tokens",
                "Usage complete",
                "Pending requests",
                "Pending delivery",
            ],
            rows(&overview["workers"]).iter().map(|w| {
                vec![
                    display(&w["id"]),
                    display(&w["activity"]),
                    display(&w["usage"]["reportedTotalTokens"]),
                    display(&w["usage"]["usageComplete"]),
                    default(&w["usage"]["pendingRequests"], "unknown"),
                    display(&w["pendingDelivery"]["taskId"]),
                ]
            }),
        ),
    );
    write!(
        out,
        "\nBounded overview: {} members and {} tasks omitted; complete recorded tasks follow.\n",
        display(&overview["omissions"]["workers"]),
        display(&overview["omissions"]["tasks"])
    )
    .unwrap();
    section(
        out,
        "Agent collaboration",
        &table(
            &["Agent", "Saved status", "Tasks", "Checked deliveries"],
            workers.iter().map(|w| {
                vec![
                    display(&w["id"]),
                    display(&w["status"]),
                    rows(&w["tasks"])
                        .iter()
                        .map(|t| format!("{}: {}", display(&t["id"]), display(&t["status"])))
                        .collect::<Vec<_>>()
                        .join(", "),
                    rows(&team["deliveries"])
                        .iter()
                        .filter(|d| d["agentId"] == w["id"])
                        .map(|d| display(&d["id"]))
                        .collect::<Vec<_>>()
                        .join(", "),
                ]
            }),
        ),
    );
    section(
        out,
        "Selected integrations",
        &table(
            &["Delivery", "Recipient", "Saved status", "Commit", "Error"],
            rows(&team["adoptions"])
                .iter()
                .map(|a| fields(a, &["deliveryId", "targetId", "status", "commit", "error"])),
        ),
    );
    out.push_str(
        "\nLocal delivery and integration records do not grant original-problem acceptance.\n",
    );
    if let Some(c) = team.get("contributions").filter(|c| c.is_object()) {
        deliveries(out, c);
    }
}
fn deliveries(out: &mut String, contributions: &Value) {
    let mut references = vec![];
    for d in rows(&contributions["declarations"]) {
        let mut submission = vec![default(&d["kind"], "theorem")];
        if truth(&d["taskId"]) {
            submission.push(display(&d["taskId"]));
        }
        if truth(&d["objectiveRevision"]) {
            submission.push(format!("rev {}", display(&d["objectiveRevision"])));
        }
        let chain = std::iter::once(&d["deliveryId"])
            .chain(rows(&d["forwardedFrom"]))
            .map(display)
            .collect::<Vec<_>>()
            .join(" / ");
        for t in rows(&d["targets"]) {
            references.push(vec![
                display(&d["agentId"]),
                format!("{}: {}", display(&d["file"]), display(&d["name"])),
                display(&t["name"]),
                display(&t["relation"]),
                submission
                    .iter()
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" / "),
                chain.clone(),
                [&t["receiptId"], &t["reason"]]
                    .into_iter()
                    .filter(|v| truth(v))
                    .map(display)
                    .collect::<Vec<_>>()
                    .join("; "),
            ]);
        }
    }
    section(
        out,
        "Final proof references to member deliveries",
        &table(
            &[
                "Member",
                "Delivered declaration",
                "Original target",
                "Relation",
                "Submission",
                "Delivery / forwarded from",
                "Lean receipt or reason",
            ],
            references,
        ),
    );
    out.push_str("\nRelations concern the exact transferred source. A forwarded declaration is not evidence of authorship. Not-referenced concerns the recorded proof term only; old receipts may not distinguish direct from indirect.\n");
    if !rows(&contributions["unavailableDeliveries"]).is_empty() {
        writeln!(
            out,
            "\nUnavailable delivery evidence: {}",
            joined(&contributions["unavailableDeliveries"], ", ")
        )
        .unwrap();
    }
    if !rows(&contributions["advisoryMessages"]).is_empty() {
        section(
            out,
            "Member messages (use not established)",
            &table(
                &["From", "To", "Mailbox status", "Recorded message"],
                rows(&contributions["advisoryMessages"]).iter().map(|m| {
                    vec![
                        display(&m["from"]),
                        display(&m["to"]),
                        display(&m["status"]),
                        either(&m["text"], &m["id"]),
                    ]
                }),
            ),
        );
    }
}
