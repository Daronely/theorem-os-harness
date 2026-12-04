//! Render the common inspection sections in their historical presentation order.
use super::*;

pub fn render(report: &Value) -> String {
    let config = &report["configuration"];
    let team = &report["agentTeam"];
    let skill = config["researchMode"] == "skill" && config["workers"].as_f64() == Some(1.);
    let mut text = String::from(
        "# Mathematics research run\n\nStored evidence only; this report does not rerun Lean or grant proof acceptance.\n",
    );
    let problem = &report["problem"];
    let workers = if team.is_object() {
        (1 + rows(&team["workers"]).len()).to_string()
    } else {
        display(&config["workers"])
    };
    section(
        &mut text,
        "Run",
        &table(
            &[
                "Problem",
                "Phase",
                "Recorded outcome",
                "Model",
                "Agents",
                "Turns",
            ],
            [vec![
                display(&problem["id"]),
                display(&report["phase"]),
                display(&report["recordedOutcome"]),
                display(&config["model"]),
                workers,
                display(&report["turns"]),
            ]],
        ),
    );
    writeln!(
        text,
        "\nObservation: {}; result: {}.",
        display(&report["snapshot"]["stateDigest"]),
        default(&report["snapshot"]["resultDigest"], "absent")
    )
    .unwrap();
    writeln!(
        text,
        "\n{}\n\nRun: {}",
        default(&problem["statement"], "undefined"),
        display(&report["runId"])
    )
    .unwrap();
    if !skill {
        writeln!(
            text,
            "\nPlan version: {}",
            default(&report["planVersion"], "not yet planned")
        )
        .unwrap();
    }
    let budget = &report["tokenBudget"];
    let mut row = vec![if truth(&budget["maxTotalTokens"]) {
        display(&budget["maxTotalTokens"])
    } else {
        "unlimited".into()
    }];
    row.extend(fields(
        budget,
        &[
            "reportedTotalTokens",
            "usageComplete",
            "overrunTokens",
            "status",
        ],
    ));
    section(
        &mut text,
        "Model usage",
        &table(
            &[
                "Shared token allowance",
                "Reported tokens",
                "Complete usage",
                "Observed overrun",
                "Dispatch status",
            ],
            [row],
        ),
    );
    text.push_str("\nThe allowance stops new model turns using provider reports. In-flight turns may exceed it; missing reports leave consumption incomplete. No monetary cost is inferred.\n");
    text.push_str(&table(
        &[
            "Reported input tokens",
            "Cached input subset",
            "Reported output tokens",
        ],
        [["inputTokens", "cachedInputTokens", "outputTokens"]
            .iter()
            .map(|key| default(&report["usage"][key], "unknown"))
            .collect()],
    ));
    let requests = &report["requestUsage"];
    section(
        &mut text,
        "Request receipts",
        &table(
            &[
                "Observed requests",
                "Reported usage",
                "Pending",
                "Missing usage",
                "Historical requests without receipts",
            ],
            [fields(
                requests,
                &[
                    "observedRequests",
                    "reportedRequests",
                    "pendingRequests",
                    "missingRequests",
                    "unidentifiedHistoricalRequests",
                ],
            )],
        ),
    );
    if let Some(reasons) = requests["missingReasons"]
        .as_object()
        .filter(|m| !m.is_empty())
    {
        text.push_str(&table(
            &["Missing reason", "Requests"],
            reasons.iter().map(|(k, v)| vec![k.clone(), display(v)]),
        ));
    }
    if truth(&requests["nativeRecordsWithUnknownRequests"]) {
        text.push_str("\nSome native records lack individual request identities; observed requests are not a complete provider request count.\n");
    }
    if report["artifacts"].is_object() {
        text.push_str(&artifacts(&report["artifacts"]));
    }
    if !skill && report["contributionFlow"].is_object() {
        text.push_str(&contributions(&report["contributionFlow"]));
    }
    let knowledge = &report["knowledge"];
    let searches = rows(&knowledge["retrievals"]);
    let included = searches.iter().filter(|r| r["included"] == true).count();
    let total = |status: &str| {
        rows(&knowledge["originalUses"])
            .iter()
            .chain(rows(&knowledge["uses"]))
            .filter(|u| u["status"] == status)
            .count()
            .to_string()
    };
    section(
        &mut text,
        "Knowledge observations",
        &table(
            &[
                "Catalog",
                "Retrieval coverage",
                "Included sections",
                "Omitted sections",
                "Reported attempts",
                "Checked references",
            ],
            [vec![
                display(&knowledge["status"]),
                display(&knowledge["retrievalCoverage"]),
                included.to_string(),
                (searches.len() - included).to_string(),
                total("reported-attempt"),
                total("checked-reference"),
            ]],
        ),
    );
    if truth(&knowledge["catalogDigest"]) {
        writeln!(text,"\nPinned catalog: {}. Dropped retrieval observations: {}. Usage origins are model-reported; checked references confirm a declaration in a recorded proof, not historical authorship or current acceptance.",display(&knowledge["catalogDigest"]),display(&knowledge["droppedRetrievals"])).unwrap();
    }
    section(
        &mut text,
        "Original targets",
        &table(
            &["Declaration", "File"],
            rows(&problem["targets"])
                .iter()
                .map(|t| fields(t, &["theoremName", "proofPath"])),
        ),
    );
    if skill {
        team::skill(&mut text, report)
    } else {
        cooperative::render(&mut text, report);
    }
    if let Some(error) = report["error"].as_str().filter(|s| !s.is_empty()) {
        section(&mut text, "Current blocker", error);
    }
    let evaluator = &report["evaluator"];
    let evaluation = if truth(evaluator) {
        serde_json::to_string_pretty(evaluator).unwrap()
    } else {
        "No matching final evaluation recorded.".into()
    };
    section(&mut text, "Evaluation", &evaluation);
    text
}
