//! Project the mathematical reading material into the public share schema.
use crate::{
    ReadError,
    identity::{digest, record},
    proof_explanations,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::informalization::report;

fn arr(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn select(value: &Value, fields: &[&str]) -> Value {
    fields
        .iter()
        .filter_map(|key| {
            value
                .get(*key)
                .map(|field| (key.to_string(), field.clone()))
        })
        .collect::<serde_json::Map<String, Value>>()
        .into()
}
fn text(value: &Value) -> Option<&str> {
    let value = value.as_str().filter(|value| !value.trim().is_empty())?;
    let mut length = 0;
    let end = value.char_indices().find_map(|(offset, ch)| {
        length += ch.len_utf16();
        (length > 4000).then_some(offset)
    });
    Some(&value[..end.unwrap_or(value.len())])
}
fn count(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    ((0.0..=9_007_199_254_740_991.0).contains(&n) && n.fract() == 0.0).then_some(n as u64)
}
fn status<'a>(raw: Option<&'a str>, kind: &str) -> (&'a str, &'static str) {
    match (kind, raw) {
        ("evaluation", Some("passed")) => ("验收阶段通过", "passed"),
        ("evaluation", Some("failed")) => ("验收阶段未通过", "failed"),
        ("evaluation", Some("error")) => ("验收阶段错误", "failed"),
        ("evaluation", Some("skipped")) => ("已跳过", "muted"),
        ("target", Some("kernel_verified")) => ("Lean 内核通过", "passed"),
        ("target", Some("failed")) => ("检查未通过", "failed"),
        ("target", Some("blocked")) => ("检查受阻", "warning"),
        ("target", Some("unavailable")) => ("检查不可用", "warning"),
        (_, Some(other)) => (other, "muted"),
        (_, None) => ("未提供状态", "muted"),
    }
}

fn targets(value: &Value) -> Vec<Value> {
    arr(value)
        .iter()
        .filter(|row| row.is_object())
        .filter_map(|row| {
            let name = text(&row["theoremName"]);
            let raw = text(&row["status"]);
            let sorry = count(&row["sorryCount"]);
            let admit = count(&row["admitCount"]);
            // Preserve rows which originally had only diagnostics without releasing those diagnostics.
            let with_diagnostics = ["error", "stdoutPreview", "stderrPreview"]
                .into_iter()
                .any(|key| text(&row[key]).is_some());
            if name.is_none()
                && raw.is_none()
                && sorry.is_none()
                && admit.is_none()
                && !with_diagnostics
            {
                return None;
            }
            let (status, tone) = status(raw, "target");
            let mut target =
                json!({"name":name.unwrap_or("未命名目标"),"status":status,"tone":tone});
            if let Some(sorry) = sorry {
                target["sorryCount"] = sorry.into();
            }
            if let Some(admit) = admit {
                target["admitCount"] = admit.into();
            }
            Some(target)
        })
        .take(64)
        .collect()
}

fn checks(report: &Value) -> Vec<Value> {
    let mut checks = Vec::new();
    let candidate = &report["candidateCheck"];
    let candidate_targets = targets(&candidate["results"]);
    let candidate_status = text(&candidate["status"]);
    let passed = candidate["passed"]
        .as_bool()
        .or_else(|| report["solver_ready_receipt_valid"].as_bool());
    if passed.is_some() || candidate_status.is_some() || !candidate_targets.is_empty() {
        let (status_text, tone) = match passed {
            Some(true) => ("候选检查通过", "passed"),
            Some(false) => ("候选检查未通过", "failed"),
            None => status(candidate_status, "target"),
        };
        checks.push(json!({"label":"候选检查","status":status_text,"tone":tone,"targets":candidate_targets}));
    }
    let evaluation = &report["evaluator"];
    let final_targets = targets(&evaluation["verification"]["verification"]["results"]);
    let state = text(&evaluation["status"]);
    let method = text(&evaluation["method"]);
    let timeout = evaluation["timedOut"] == true;
    if state.is_some()
        || method.is_some()
        || text(&evaluation["reason"]).is_some()
        || timeout
        || !final_targets.is_empty()
    {
        let (status, tone) = if timeout {
            ("验收超时", "failed")
        } else {
            status(state, "evaluation")
        };
        let mut check =
            json!({"label":"独立验收","status":status,"tone":tone,"targets":final_targets});
        if let Some(method) = method {
            check["method"] = match method {
                "host-lean-kernel-all-targets" => "Lean 内核 · 全部目标",
                "external-command" => "外部命令",
                "official-comparator" => "官方比较器",
                other => other,
            }
            .into();
        }
        checks.push(check);
    }
    checks
}

fn metrics(report: &Value) -> Vec<Value> {
    let mut metrics = Vec::new();
    let push = |items: &mut Vec<Value>, label: &str, value: String| {
        items.push(json!({"label":label,"value":value}))
    };
    let nonnegative = |value: &Value| value.as_f64().filter(|&n| n.is_finite() && n >= 0.0);
    let seconds = |ms: f64| format!("{} 秒", canonical_json(&json!(ms / 1000.0)));
    if let Some(turns) = count(&report["turns"]) {
        push(&mut metrics, "研究轮次", turns.to_string());
    }
    if let Some(solve) =
        nonnegative(&report["solveExecutionMs"]).or_else(|| nonnegative(&report["solveWallMs"]))
    {
        push(&mut metrics, "求解耗时", seconds(solve));
    }
    if let Some(waiting) = nonnegative(&report["solveWaitingMs"]).filter(|&n| n > 0.0) {
        push(&mut metrics, "等待确认", seconds(waiting));
    }
    if let Some(tokens) = count(&report["usage"]["totalTokens"]) {
        push(&mut metrics, "总 Token", tokens.to_string());
    }
    metrics
}

fn reading_task(task: &Value, observation: &Value) -> Value {
    let title = ["objective", "theorem", "id"]
        .into_iter()
        .find_map(|key| task[key].as_str().filter(|value| !value.is_empty()));
    let summary = &task["proof"];
    let mut out = json!({
        "id":task["id"], "version":task["version"], "title":title,
        "kind":task["kind"], "status":summary["status"],
        "premises":arr(&task["premises"]), "dependencies":arr(&task["plannedDependencies"]),
        "conditions":arr(&summary["conditions"]).iter()
            .map(|c| json!({"taskId":c["taskId"],"version":c["taskDigest"]})).collect::<Vec<_>>(),
    });
    for (target, key) in [
        ("statement", "informalStatement"),
        ("leanStatement", "type"),
        ("reasoning", "informalProof"),
        ("finding", "finding"),
    ] {
        if let Some(value) = task[key].as_str().filter(|value| !value.is_empty()) {
            out[target] = value.into();
        }
    }
    let commit = summary["commit"].as_str().filter(|value| !value.is_empty());
    let sha = summary["sourceDigest"]
        .as_str()
        .filter(|value| !value.is_empty());
    if let (Some(commit), Some(sha)) = (commit, sha) {
        let matching = |value: &Value| {
            value["taskId"] == task["id"]
                && value["taskVersion"] == task["version"]
                && value["commit"] == commit
                && value["sourceDigest"] == sha
        };
        let ids = arr(&summary["receiptIds"])
            .iter()
            .filter(|id| {
                arr(&observation["checks"])
                    .iter()
                    .any(|check| &check["id"] == *id && matching(check))
            })
            .collect::<Vec<_>>();
        out["proof"] = json!({"commit":commit,"sourceDigest":sha,"receiptIds":ids});
        if let Some(source) = arr(&observation["sources"]).iter().find(|source| {
            matching(source)
                && source["file"].as_str().is_some_and(|file| {
                    !file.starts_with('/') && !file.split(['/', '\\']).any(|piece| piece == "..")
                })
                && source["source"]
                    .as_str()
                    .is_some_and(|content| digest(content) == sha)
        }) {
            out["source"] = json!({
                "file":source["file"],"code":source["source"],"commit":commit,"sha256":sha,
                "environmentDigest":source["environmentDigest"]
            });
        }
    }
    out
}

fn explanation(document: &Value, proof_sha: &str) -> Value {
    let mut public = select(document, &["target", "language", "overview", "axioms"]);
    public["proofSha256"] = proof_sha.into();
    public["metrics"] = select(
        &document["metrics"],
        &[
            "declarations",
            "steps",
            "citations",
            "excerptCoverage",
            "proofLines",
            "explainedLines",
            "ambiguousExcerpts",
        ],
    );
    public["sections"] = arr(&document["sections"])
        .iter()
        .map(|section| {
            let mut out = select(
                section,
                &[
                    "name",
                    "kind",
                    "target",
                    "title",
                    "statement",
                    "lines",
                    "signature",
                    "unexplained",
                    "statementReviews",
                ],
            );
            out["steps"] = arr(&section["steps"])
                .iter()
                .map(|step| {
                    let mut out = select(step, &["text", "lines", "uses", "reviews"]);
                    if let Some(goals) = step.get("goals") {
                        out["goals"] = select(
                            goals,
                            &["before", "beforeCount", "after", "afterCount", "lines"],
                        );
                    }
                    out
                })
                .collect::<Vec<_>>()
                .into();
            out
        })
        .collect::<Vec<_>>()
        .into();
    public
}

fn explanations(run: &Value, dir: &Path, proof: &str) -> Result<Vec<Value>, ReadError> {
    let root = dir.join("explanations");
    let proof_sha = digest(proof);
    let mut out = Vec::new();
    for saved in proof_explanations::list(&root, HashMap::new())? {
        if saved["status"] != "approved" {
            continue;
        }
        let (Some(target), Some(language)) = (saved["target"].as_str(), saved["language"].as_str())
        else {
            continue;
        };
        let key = digest(&format!("{language}\n{target}"));
        let Ok(Some(evidence)) = record(&root.join(key).join("evidence.json")) else {
            continue;
        };
        let Ok((verified, _)) = proof_explanations::verify(&evidence, proof, target, language, run)
        else {
            continue;
        };
        if let Ok(document) = report::document(
            &verified,
            &json!({"file":"Submission.lean","text":proof}),
            None,
        ) {
            out.push(explanation(&document, &proof_sha));
        }
    }
    Ok(out)
}

pub(super) fn snapshot(
    run: &Value,
    explanations_dir: Option<&Path>,
    review: Option<&Value>,
    created: &str,
) -> Result<Value, ReadError> {
    let proof = proof_explanations::proof(run)?;
    let report = &run["result"]["report"];
    let formalization = &run["formalization"];
    let review =
        review.filter(|review| review["evidenceSha256"] == formalization["evidenceSha256"]);
    let observation = &run["observation"];
    let inspection = &observation["inspection"];
    let tasks: Vec<_> = arr(&inspection["tasks"])
        .iter()
        .map(|task| reading_task(task, observation))
        .collect();
    let ids: HashSet<_> = tasks.iter().filter_map(|t| t["id"].as_str()).collect();
    let has = |value: &Value| value.as_str().is_some_and(|id| ids.contains(id));
    let routes = arr(&observation["plan"]["proofRoutes"])
        .iter()
        .filter(|r| {
            has(&r["targetTaskId"])
                && has(&r["closingTaskId"])
                && arr(&r["prerequisiteTaskIds"]).iter().all(has)
        })
        .map(|route| {
            select(
                route,
                &["id", "targetTaskId", "prerequisiteTaskIds", "closingTaskId"],
            )
        })
        .collect::<Vec<_>>();
    let mut seen = HashSet::new();
    let conditions: Vec<_> = arr(&inspection["problem"]["assumptions"])
        .iter()
        .chain(
            review
                .into_iter()
                .flat_map(|r| arr(&r["backtranslation"]["assumptions"])),
        )
        .filter_map(Value::as_str)
        .filter(|value| seen.insert(*value))
        .collect();
    let mut snapshot = select(
        run,
        &[
            "title",
            "task",
            "source",
            "environment",
            "model",
            "effort",
            "workers",
            "createdAt",
        ],
    );
    if let Some(finished) = run["finishedAt"].as_str().filter(|value| !value.is_empty()) {
        snapshot["finishedAt"] = finished.into();
    }
    snapshot["schema"] = "theorem-os.web-share.v1".into();
    snapshot["proof"] = proof.into();
    snapshot["sharedAt"] = created.into();
    let explanations = explanations_dir
        .map(|dir| explanations(run, dir, proof))
        .transpose()?
        .unwrap_or_default();
    snapshot["reading"] = json!({
        "conditions":conditions,"tasks":tasks,"routes":routes,"explanations":explanations,
    });
    if formalization.is_object() {
        let mut public = select(
            formalization,
            &["original", "confirmation", "reviewMode", "evidenceSha256"],
        );
        if let Some(review) = review.filter(|r| r["backtranslation"].is_object()) {
            public["review"] = select(review, &["backtranslation", "correspondences"]);
        }
        snapshot["formalization"] = public;
    }
    snapshot["checks"] = checks(report).into();
    snapshot["metrics"] = metrics(report).into();
    snapshot["identity"] = [
        (
            "验收源码摘要",
            &report["evaluator"]["verification"]["sourceDigest"],
        ),
        ("Lean 工具链", &report["environment"]["toolchain"]),
        ("依赖摘要", &report["environment"]["dependencyDigest"]),
        ("Mathlib 版本", &report["environment"]["mathlibRevision"]),
    ]
    .into_iter()
    .filter_map(|(label, value)| text(value).map(|value| json!({"label":label,"value":value})))
    .collect::<Vec<_>>()
    .into();
    Ok(snapshot)
}
