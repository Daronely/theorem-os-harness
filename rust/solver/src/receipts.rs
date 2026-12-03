//! Match the ordered Lean results to the fixed verification request.
use regex::Regex;
use serde_json::{Value, json};
use sha2::Digest;
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::{
    declarations::whitespace,
    diagnostics::parse_lean_diagnostic_output,
    verification::{MEMORY_LIMIT, STACK_LIMIT},
};

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

pub fn ordinary_lean_exit(result: &Value) -> bool {
    let error = result["error"].as_str().unwrap_or_default();
    error.is_empty()
        || matches!(
            error.trim_matches(whitespace),
            "Lean exited with status 1" | "Lean exited with status 1."
        )
}

fn failed_at(result: &Value, batch: &Value) -> bool {
    result["status"] == "failed"
        && result["targetCommit"] == batch["targetCommit"]
        && result["cleanupError"].as_str().is_none_or(str::is_empty)
}

pub fn resource_limited(batch: &Value) -> bool {
    batch["status"] == "failed"
        && rows(&batch["results"]).iter().any(|result| {
            failed_at(result, batch)
                && matches!(result["error"].as_str(), Some(MEMORY_LIMIT | STACK_LIMIT))
        })
}

fn source_rejected(result: &Value) -> bool {
    let error = result["error"].as_str().unwrap_or_default();
    let axioms = rows(&result["axioms"]);
    let reported_draft = matches!(
        error,
        "Proof source contains sorry or admit." | "Helper source contains sorry or admit."
    ) && ["sorryCount", "admitCount"].iter().any(|key| {
        result[*key]
            .as_f64()
            .is_some_and(|n| n > 0. && n <= 9_007_199_254_740_991. && n.fract() == 0.)
    });
    let explicit_axioms = !axioms.is_empty()
        && error
            == format!(
                "Proof source declares explicit axioms: {}.",
                axioms
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
    let unsupported_axioms = error.starts_with("Theorem depends on non-foundational Lean axioms: ")
        && axioms.iter().filter_map(Value::as_str).any(|axiom| {
            !matches!(
                axiom.trim_matches(whitespace),
                "propext" | "choice" | "Classical.choice" | "Quot.sound"
            )
        });
    reported_draft || explicit_axioms || unsupported_axioms
}

fn source_diagnostic(result: &Value) -> bool {
    let output = ["error", "stdoutPreview", "stderrPreview"]
        .iter()
        .map(|key| result[*key].as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    rows(&parse_lean_diagnostic_output(output)["messages"])
        .iter()
        .any(|message| {
            message["severity"] == "error"
                && message["file"]
                    .as_str()
                    .is_some_and(|file| file.ends_with(".lean"))
                && message.get("line").is_some()
                && message.get("column").is_some()
        })
}

pub fn deterministic_failure(batch: &Value) -> bool {
    let results = rows(&batch["results"]);
    batch["status"] == "failed"
        && results.iter().any(|result| result["status"] == "failed")
        && results.iter().all(|result| {
            result["targetCommit"] == batch["targetCommit"]
                && result["cleanupError"].as_str().is_none_or(str::is_empty)
                && (result["status"] == VERIFIED
                    || (failed_at(result, batch)
                        && (source_rejected(result)
                            || (ordinary_lean_exit(result) && source_diagnostic(result)))))
        })
}

const BATCH: &str = "deepscientist.mathematics.verification-batch/v1";
const VERIFIED: &str = "kernel_verified";

pub fn identity(result: &Value, commit: &str, item: &Value) -> bool {
    result["targetCommit"] == commit
        && result["claim"] == "statement"
        && result["proofPath"].is_string()
        && result["statementHash"].is_string()
        && [
            "proofPath",
            "theoremName",
            "statementHash",
            "leanStatementHash",
        ]
        .iter()
        .all(|key| result[*key] == item[*key])
        && result["sourceDeclarationHash"] == item["expectedSourceDeclarationHash"]
}

pub fn matches(batch: &Value, commit: &str, items: &[Value], results: &[Value]) -> bool {
    batch["status"] == VERIFIED
        && batch["targetCommit"] == commit
        && items.len() == results.len()
        && items
            .iter()
            .zip(results)
            .all(|(item, result)| result["status"] == VERIFIED && identity(result, commit, item))
}

pub fn recorded_local(state: &Value, result: &Value) -> bool {
    let evaluator = &result["evaluator"];
    let verified = &evaluator["verification"];
    let check = &state["check"];
    let p = &state["problem"];
    if state["phase"] != "finished"
        || result["status"] != "evaluated_passed"
        || result["completion_signal_valid"] != true
        || result["solver_ready_receipt_valid"] != true
        || check["passed"] != true
        || result["solution_commit"] != check["commit"]
        || evaluator["status"] != "passed"
        || evaluator["method"] != "host-lean-kernel-all-targets"
        || evaluator["official"] != false
        || verified["passed"] != true
        || verified["commit"] != check["commit"]
        || verified["sourceDigest"] != check["sourceDigest"]
    {
        return false;
    }
    matches_problem(p, verified)
}

pub fn matches_problem(p: &Value, check: &Value) -> bool {
    let Some(targets) = p["targets"].as_array().filter(|t| !t.is_empty()) else {
        return false;
    };
    let batch = &check["verification"];
    let Some(results) = batch["results"].as_array() else {
        return false;
    };
    let items: Vec<_> = targets
        .iter()
        .map(|t| {
            json!({
                "proofPath": t["proofPath"],
                "theoremName": t["theoremName"],
                "expectedSourceDeclarationHash": t["declarationHash"],
                "statementHash": p["contract"]["statementHash"],
                "leanStatementHash": p["contract"]["leanStatementHash"],
            })
        })
        .collect();
    matches(
        batch,
        check["commit"].as_str().unwrap_or_default(),
        &items,
        results,
    )
}

pub fn receipt_id(row: &Value) -> String {
    let mut fields = serde_json::Map::new();
    for key in [
        "checkId",
        "targetCommit",
        "statementHash",
        "leanStatementHash",
        "claim",
        "proofHash",
        "proofPath",
        "theoremName",
        "theoremDeclarationHash",
    ] {
        let value = match key {
            "leanStatementHash" | "theoremName" | "theoremDeclarationHash"
                if row[key].as_str().is_none_or(str::is_empty) =>
            {
                Value::Null
            }
            _ => row[key].clone(),
        };
        fields.insert(key.to_owned(), value);
    }
    let digest = format!(
        "{:x}",
        sha2::Sha256::digest(Value::Object(fields).to_string())
    );
    format!("lean-{}", &digest[..24])
}
static INTERRUPTED: LazyLock<Regex> = LazyLock::new(|| {
    // JavaScript word boundaries use ASCII word characters for these words.
    Regex::new(
        r"(?i)(?-u:\b)(?:timed?\s*out|timeout|deadline|abort(?:ed)?|interrupt(?:ed)?)(?-u:\b)",
    )
    .unwrap()
});

pub fn attribute(
    batch: &Value,
    commit: &str,
    items: &[Value],
    results: &[Value],
) -> Option<Vec<Value>> {
    let any = |status: &str| results.iter().any(|r| r["status"] == status);
    if items.len() > 1 {
        let status = if results.iter().all(|r| r["status"] == VERIFIED) {
            VERIFIED
        } else if any("failed") {
            "failed"
        } else if any("blocked") {
            "blocked"
        } else {
            "unavailable"
        };
        if batch["schema"] != BATCH
            || batch["targetCommit"] != commit
            || batch["status"] != status
            || batch["sessionId"]
                .as_str()
                .is_none_or(|s| s.trim_matches(whitespace).is_empty())
            || items.len() != results.len()
        {
            return None;
        }
        let mut targets = HashSet::new();
        let mut receipts = HashSet::new();
        let mut checks = HashSet::new();
        for (index, (item, result)) in items.iter().zip(results).enumerate() {
            let check_id = result["checkId"].as_str()?;
            let id = item["id"]
                .as_str()
                .map(|s| s.trim_matches(whitespace))
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("check-{}", index + 1));
            let receipt_id = result["receiptId"].as_str()?;
            if !identity(result, commit, item)
                || result["sessionId"] != batch["sessionId"]
                || check_id != id
                || receipt_id.trim_matches(whitespace).is_empty()
                || !receipts.insert(receipt_id)
                || !checks.insert(check_id)
                || !targets.insert((item["proofPath"].as_str()?, item["theoremName"].as_str()))
            {
                return None;
            }
        }
    }
    let unavailable = batch["status"] == "unavailable" || any("unavailable");
    let blocked = batch["status"] == "blocked"
        || any("blocked")
        || results.iter().any(|r| {
            r["cleanupFailed"] == true
                || r["cleanupError"]
                    .as_str()
                    .is_some_and(|value| !value.is_empty())
                || r["error"].as_str().is_some_and(|e| INTERRUPTED.is_match(e))
        });
    Some(
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let result = results.get(index);
                let status = if unavailable {
                    "unavailable"
                } else if blocked {
                    "blocked"
                } else if items.len() > 1 {
                    result
                        .and_then(|r| r["status"].as_str())
                        .unwrap_or("unavailable")
                } else {
                    batch["status"].as_str().unwrap_or("unavailable")
                };
                let bound = batch["targetCommit"] == commit
                    && result.is_some_and(|r| identity(r, commit, item));
                let passed =
                    status == VERIFIED && bound && result.is_some_and(|r| r["status"] == VERIFIED);
                json!({"status":status, "bound":bound, "passed":passed})
            })
            .collect(),
    )
}
pub fn retry_full_projection(proof: &Value) -> bool {
    let batch = &proof["verification"];
    proof["projectionMode"] == "compact"
        && proof["passed"] == false
        && deterministic_failure(batch)
        && rows(&batch["results"])
            .iter()
            .any(|result| result["status"] == "failed" && ordinary_lean_exit(result))
}
