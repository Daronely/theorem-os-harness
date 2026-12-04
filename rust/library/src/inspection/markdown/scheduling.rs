//! Display dispatch and failure observations already recorded in a checkpoint.
use super::*;

pub(super) fn workers(out: &mut String, report: &Value) {
    let s = &report["scheduling"];
    section(
        out,
        "Scheduling",
        &format!(
            "Recorded active dispatches: {}; proof assignments: {}; preparing: {}; stopping: {}; idle: {}. These checkpoint observations do not establish current process liveness or mathematical progress.",
            display(&s["working"]),
            display(&s["proofAssignments"]),
            display(&s["preparing"]),
            display(&s["stopping"]),
            display(&s["idle"])
        ),
    );
    let workers = rows(&report["workers"]);
    section(
        out,
        "Workers",
        &table(
            &[
                "Worker",
                "Role",
                "Session role",
                "Scheduling",
                "Phase",
                "Task",
                "Last activity",
                "At",
            ],
            workers.iter().map(|w| {
                vec![
                    display(&w["id"]),
                    display(&w["role"]),
                    display(&w["sessionRole"]),
                    default(&w["scheduling"]["status"], "unknown"),
                    display(&w["phase"]),
                    display(&w["task"]),
                    display(&w["lastActivity"]["event"]),
                    date(&w["lastActivity"]["at"]),
                ]
            }),
        ),
    );
    section(
        out,
        "Recorded dispatch waits",
        &table(
            &[
                "Worker",
                "Observation",
                "Stage / gate",
                "Observed at",
                "Ended at",
                "Plan version",
                "Candidates shown / total",
                "Recorded exclusions",
            ],
            workers.iter().map(wait),
        ),
    );
    out.push_str("\nThese are stored dispatch observations; scheduling is not replayed. Stale means a recorded plan or task identity differs from this checkpoint. An Ended at timestamp marks a completed historical observation. Observed at is an observation time, not the start of a cause or a waiting duration. No reason is inferred from scheduling.since; absent observations remain unknown.\n");
    let recoveries: Vec<_> = workers
        .iter()
        .filter_map(|w| {
            w["recovery"].as_object().map(|_| {
                let r = &w["recovery"];
                vec![
                    display(&w["id"]),
                    if r["phase"] == "recovered" {
                        "recovered (history)".into()
                    } else {
                        display(&r["phase"])
                    },
                    display(&r["category"]),
                    display(&r["reason"]),
                    display(&r["cycles"]),
                    if r["phase"] == "cooling-down" {
                        date(&r["nextRetryAt"])
                    } else {
                        "—".into()
                    },
                    display(&r["waitedMs"]),
                ]
            })
        })
        .collect();
    if !recoveries.is_empty() {
        section(
            out,
            "Session recovery",
            &table(
                &[
                    "Worker",
                    "Recovery",
                    "Category",
                    "Reason",
                    "Cycles",
                    "Next retry",
                    "Waited ms",
                ],
                recoveries,
            ),
        );
    }
    let failures: Vec<_> = workers
        .iter()
        .filter(|w| truth(&w["lastFailure"]) || truth(&w["error"]))
        .map(|w| {
            let f = &w["lastFailure"];
            vec![
                display(&w["id"]),
                either(&w["failureCategory"], &f["category"]),
                either(&w["error"], &f["reason"]),
                display(&f["diagnostic"]["code"]),
                display(&f["diagnostic"]["httpStatusCode"]),
                date(&f["at"]),
            ]
        })
        .collect();
    if !failures.is_empty() {
        section(
            out,
            "Execution failures",
            &table(
                &[
                    "Worker",
                    "Category",
                    "Last failure",
                    "Provider code",
                    "HTTP status",
                    "At",
                ],
                failures,
            ),
        );
    }
}
fn wait(worker: &Value) -> Vec<String> {
    let dispatch = &worker["dispatchWait"];
    let w = &dispatch["observation"];
    let mut row = vec![display(&worker["id"]), display(&dispatch["status"])];
    if !w.is_object() {
        row.extend(["—", "—", "—", "—", "—", "not recorded"].map(str::to_owned));
        return row;
    }
    let mut stage = display(&w["stage"]);
    if truth(&w["gate"]) {
        write!(stage, " / {}", display(&w["gate"])).unwrap();
    }
    let candidates = rows(&w["candidates"]);
    let mut counts = format!("{} / {}", candidates.len(), display(&w["candidateCount"]));
    if truth(&w["omittedCandidates"]) {
        write!(counts, " ({} omitted)", display(&w["omittedCandidates"])).unwrap();
    }
    let exclusions = nonempty(
        candidates
            .iter()
            .map(|c| {
                format!(
                    "{}@{}: {}",
                    display(&c["taskId"]),
                    display(&c["taskDigest"]),
                    display(&c["reason"])
                )
            })
            .collect::<Vec<_>>()
            .join("; "),
        "none recorded",
    );
    row.extend([
        stage,
        date(&w["observedAt"]),
        date(&w["endedAt"]),
        default(&w["planVersion"], "unrecorded"),
        counts,
        exclusions,
    ]);
    row
}
