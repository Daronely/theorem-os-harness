use crate::{
    research_problem_routes::{array, string},
    workbench_messages::localize,
};
use serde_json::{Value, json};
use std::{borrow::Cow, collections::HashSet, fmt::Write};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

const ROOT: &str = "journey-root";

fn label(english: bool, zh: &'static str, en: &'static str) -> &'static str {
    if english { en } else { zh }
}

pub(crate) fn status_label(value: &str, english: bool) -> Cow<'_, str> {
    let (zh, en) = match value {
        "queued" => ("排队中", "Queued"),
        "running" => ("研究中", "Researching"),
        "completed" => ("已结束", "Finished"),
        "failed" => ("未能完成", "Failed to finish"),
        "error" => ("运行出错", "Run error"),
        "cancelled" => ("已取消", "Cancelled"),
        "limit_reached" => ("用完本次预算", "Attempt budget used"),
        "incomplete" => ("仍有待证步骤", "Proof steps remain"),
        "evaluated_passed" => ("独立验收通过", "Independently accepted"),
        "evaluated_failed" | "evaluated_rejected" => {
            ("独立验收未通过", "Independent acceptance failed")
        }
        "not-started" => ("尚未提交证明", "No proof submitted"),
        "pending" => ("等待检查", "Awaiting a check"),
        "verified" | "passed" | "checked" => ("检查通过", "Check passed"),
        "conditional" => ("还有未解除的前提", "Conditions remain"),
        "authentication" => ("模型认证未通过", "Model authentication failed"),
        "integrated" => ("已整合", "Integrated"),
        "recorded" => ("已记录", "Recorded"),
        "applied" => ("已执行", "Applied"),
        "delivered" => ("已送达", "Delivered"),
        "accepted" => ("已采纳", "Accepted"),
        "declined" => ("未采纳", "Declined"),
        "not-recorded" => ("尚无决定记录", "No decision recorded"),
        "rate_limit" => ("模型服务限流", "Model rate limit reached"),
        "network" => ("模型连接中断", "Model connection interrupted"),
        "budget" => ("模型额度不足", "Model credit unavailable"),
        "time_limit" => ("用完本次时间预算", "Time budget used"),
        "environment" => ("证明环境未就绪", "Proof environment unavailable"),
        "source" => ("原题源码未通过检查", "Original source failed its check"),
        "protocol" => ("模型响应未能解析", "Model response could not be read"),
        "interrupted" => ("运行已中断", "Run interrupted"),
        "unknown" => ("未记录具体原因", "No specific reason recorded"),
        _ => return localize(english, value),
    };
    Cow::Borrowed(label(english, zh, en))
}

// Keep IDs compatible with the page's encodeURIComponent-based selection and source keys.
fn encode_component(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            output.push(char::from(byte));
        } else {
            write!(output, "%{byte:02X}").unwrap();
        }
    }
    output
}

pub(crate) fn attempt_id(run: &str) -> String {
    format!("journey-attempt:{}", encode_component(run))
}

pub(crate) fn task_id(run: &str, task: &str) -> String {
    format!(
        "journey-task:{}:{}",
        encode_component(run),
        encode_component(task)
    )
}

pub(crate) fn source_id(source: &Value) -> String {
    format!(
        "journey-source:{}:{}:{}:{}:{}:{}",
        encode_component(string(&source["runId"])),
        encode_component(string(&source["taskId"])),
        encode_component(string(&source["taskVersion"])),
        string(&source["commit"]),
        string(&source["sourceDigest"]),
        string(&source["environmentDigest"]),
    )
}

fn source_fields(source: &Value) -> Value {
    json!({"name": source["file"], "sha256": source["sourceDigest"], "commit": source["commit"]})
}

fn section(title: &str, text: &str) -> Value {
    json!({"title": title, "text": text})
}

fn connect(from: &str, to: &str, kind: &str) -> Value {
    json!({"from": from, "to": to, "kind": kind})
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn premises(task: &Value) -> String {
    array(&task["premises"])
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n")
}

fn attempt_node(attempt: &Value, id: &str, lineage: &[Value], english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let status = string(&attempt["status"]);
    let accepted = attempt["accepted"] == true;
    let failure = nonempty(&attempt["failure"]);
    let tone = if accepted {
        "passed"
    } else if failure.is_some() || status == "failed" {
        "failed"
    } else if matches!(status, "running" | "queued") {
        "running"
    } else {
        "recorded"
    };
    let mut sections = vec![
        section(
            t("这次尝试的原题", "Problem for this attempt"),
            string(&attempt["statement"]),
        ),
        section(
            t("独立验收", "Independent acceptance"),
            if accepted {
                t("Lean 陈述证明通过", "Lean statement accepted")
            } else {
                t("尚未通过独立验收", "Not independently accepted")
            },
        ),
    ];
    if let Some(failure) = failure {
        sections.push(section(
            t("尝试结束原因", "Attempt failure"),
            &status_label(failure, english),
        ));
    }
    for edge in lineage
        .iter()
        .filter(|edge| edge["toRunId"] == attempt["id"])
    {
        let context = match edge["status"].as_str() {
            Some("recorded") => t(
                "来源任务与源码版本已定位",
                "Source task and source version located",
            ),
            Some("ambiguous") => t(
                "这个引用对应多个保存版本，无法确定",
                "The reference matches multiple saved versions",
            ),
            _ => t(
                "来源记录未保存或已不可访问",
                "The source was not saved or is no longer accessible",
            ),
        };
        sections.push(section(
            t("保存的续跑来源", "Saved continuation source"),
            &format!(
                "{} · {}\n{context}",
                string(&edge["taskId"]),
                string(&edge["commit"])
            ),
        ));
    }
    json!({
        "id": id,
        "kind": "attempt",
        "title": attempt["title"],
        "status": tone,
        "at": attempt["createdAt"],
        "summary": format!("{} {} · {}", array(&attempt["tasks"]).len(), t("个步骤", "steps"), status_label(status, english)),
        "sections": sections,
        "action": {"label": t("展开这次尝试", "Expand this attempt"), "target": id}
    })
}

fn task_node(item: &Value, id: &str, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let task = &item["task"];
    let checks = array(&task["checks"]);
    let status = if checks.iter().any(|check| check["passed"] == true) {
        "passed"
    } else if task["proofStatus"] == "conditional" {
        "conditional"
    } else if task["proofStatus"] == "failed" || !checks.is_empty() {
        "failed"
    } else if matches!(task["status"].as_str(), Some("working" | "running")) {
        "running"
    } else {
        "recorded"
    };
    let premises = premises(task);
    let mut sections = vec![
        section(t("目标", "Objective"), string(&task["objective"])),
        section(
            t("前提", "Premises"),
            if premises.is_empty() {
                t("未另行记录", "No separate premises recorded")
            } else {
                &premises
            },
        ),
        section(
            t("怎样推出", "Derivation"),
            task["derivation"].as_str().unwrap_or(t(
                "这个版本未保存逐步推导",
                "No step-by-step derivation was saved for this version",
            )),
        ),
    ];
    for (field, title) in [
        ("finding", t("得到的结论", "Finding")),
        ("feedback", t("反馈与阻碍", "Feedback and blockers")),
    ] {
        if let Some(value) = nonempty(&task[field]) {
            sections.push(section(title, value));
        }
    }
    sections.push(
        json!({"title": t("任务版本", "Task version"), "text": task["version"], "code": true}),
    );
    let mut node = json!({
        "id": id,
        "kind": "task",
        "title": task["title"],
        "status": status,
        "summary": task["statement"].as_str().unwrap_or_else(|| string(&task["objective"])),
        "sections": sections
    });
    let source = &item["source"];
    if !source.is_null() {
        node["source"] = source_fields(source);
        node["action"] = json!({
            "label": t("查看这一版本源码", "Read this source version"),
            "target": source_id(source)
        });
    }
    node
}

fn lineage_node(edge: &Value, source: &Value, id: &str, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let task = &edge["task"];
    json!({
        "id": id,
        "kind": "proof",
        "status": "recorded",
        "title": task["title"].as_str().unwrap_or_else(|| string(&edge["taskId"])),
        "summary": t("续跑引用的固定源码版本", "Frozen source version referenced by continuation"),
        "sections": [
            {"title": t("任务版本", "Task version"), "text": source["taskVersion"], "code": true},
            {"title": "Commit", "text": source["commit"], "code": true},
            section(t("前提", "Premises"), &premises(task)),
            section(t("当时的推导", "Derivation in this version"), string(&task["derivation"])),
        ],
        "source": source_fields(source),
        "action": {"label": t("查看所继承的源码版本", "Read inherited source version"), "target": id}
    })
}

pub(crate) fn journey_model(journey: &Value, expanded: &HashSet<&str>, english: bool) -> Value {
    let t = |zh, en| label(english, zh, en);
    let attempts = array(&journey["attempts"]);
    let lineage = array(&journey["lineage"]);
    let mut nodes = vec![json!({
        "id": ROOT,
        "kind": "problem",
        "title": journey["title"],
        "status": "recorded",
        "summary": t("整道题的尝试、分支与续跑来源", "Attempts, branches and recorded continuation sources")
    })];
    let mut edges = Vec::new();

    for attempt in attempts {
        let run = string(&attempt["id"]);
        let id = attempt_id(run);
        nodes.push(attempt_node(attempt, &id, lineage, english));
        edges.push(connect(ROOT, &id, "reference"));
        if !expanded.contains(run) {
            continue;
        }
        let tasks = array(&attempt["tasks"]);
        let task_ids: HashSet<_> = tasks
            .iter()
            .map(|item| string(&item["task"]["id"]))
            .collect();
        for item in tasks {
            let task = &item["task"];
            let task_node_id = task_id(run, string(&task["id"]));
            nodes.push(task_node(item, &task_node_id, english));
            edges.push(connect(&id, &task_node_id, "reference"));
            for dependency in array(&task["dependsOn"]).iter().filter_map(Value::as_str) {
                if task_ids.contains(dependency) {
                    edges.push(connect(
                        &task_id(run, dependency),
                        &task_node_id,
                        "dependency",
                    ));
                }
            }
        }
    }

    // Missing or ambiguous sources preserve a reference to a visible parent without asserting source identity.
    let mut seen_sources = HashSet::new();
    for edge in lineage {
        let from = string(&edge["fromRunId"]);
        let from_attempt = attempts.iter().find(|attempt| attempt["id"] == from);
        let to = attempt_id(string(&edge["toRunId"]));
        let source = &edge["source"];
        if source.is_null() {
            if from_attempt.is_some() {
                edges.push(connect(&attempt_id(from), &to, "reference"));
            }
            continue;
        }

        let id = source_id(source);
        if seen_sources.insert(id.clone()) {
            nodes.push(lineage_node(edge, source, &id, english));
        }
        edges.push(connect(&attempt_id(from), &id, "reference"));
        edges.push(connect(&id, &to, "reference"));
        if expanded.contains(from)
            && let Some(item) = from_attempt
                .into_iter()
                .flat_map(|attempt| array(&attempt["tasks"]))
                .find(|item| !item["source"].is_null() && source_id(&item["source"]) == id)
        {
            edges.push(connect(
                &task_id(from, string(&item["task"]["id"])),
                &id,
                "evidence",
            ));
        }
    }

    let selected = string(&journey["selectedRunId"]);
    json!({
        "schema": "theoremos.solution-route.v1",
        "id": format!("research-journey:{}:{selected}", string(&journey["key"])),
        "title": journey["title"],
        "locale": t("zh", "en"),
        "basis": "recorded",
        "nodes": nodes,
        "edges": edges,
        "initial": attempt_id(selected),
        "partial": attempts.iter().any(|attempt| array(&attempt["tasks"]).is_empty()),
    })
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn build_research_journey_model(
    journey: &str,
    english: bool,
    expanded: Vec<String>,
) -> Result<String, JsValue> {
    let journey: Value = serde_json::from_str(journey).map_err(|error| error.to_string())?;
    Ok(journey_model(
        &journey,
        &expanded.iter().map(String::as_str).collect(),
        english,
    )
    .to_string())
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub fn research_journey_status(value: &str, english: bool) -> String {
    status_label(value, english).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_links_to_the_frozen_source_and_only_its_matching_task_version() {
        let source = json!({
            "runId": "parent/1", "taskId": "步骤:one", "taskVersion": "v1",
            "commit": "commit", "sourceDigest": "source", "environmentDigest": "env", "file": "Test.lean"
        });
        let current = json!({
            "task": {"id": "步骤:one", "title": "Proof", "version": "v1", "dependsOn": ["premise", "hidden"]},
            "source": source,
        });
        let mut journey = json!({
            "key": "problem", "title": "Original", "selectedRunId": "child",
            "attempts": [
                {"id": "parent/1", "title": "Parent", "tasks": [
                    {"task": {"id": "premise", "title": "Premise"}}, current
                ]},
                {"id": "child", "title": "Child", "tasks": []},
                {"id": "unlinked", "title": "Independent", "tasks": []},
            ],
            "lineage": [
                {"fromRunId": "parent/1", "toRunId": "child", "taskId": "步骤:one", "status": "recorded",
                 "commit": "commit", "source": source},
                {"fromRunId": "hidden", "toRunId": "child", "taskId": "other", "status": "ambiguous",
                 "commit": "other"},
            ]
        });

        let id = "journey-source:parent%2F1:%E6%AD%A5%E9%AA%A4%3Aone:v1:commit:source:env";
        let task = "journey-task:parent%2F1:%E6%AD%A5%E9%AA%A4%3Aone";
        let expanded = HashSet::from(["parent/1"]);
        let model = journey_model(&journey, &expanded, true);
        let edges = array(&model["edges"]);
        assert!(edges.contains(&connect(id, "journey-attempt:child", "reference")));
        assert!(edges.contains(&connect(task, id, "evidence")));
        assert!(edges.contains(&connect(
            "journey-task:parent%2F1:premise",
            task,
            "dependency"
        )));
        assert!(
            edges
                .iter()
                .all(|edge| edge["from"] != "journey-attempt:hidden")
        );
        assert_eq!(model["initial"], "journey-attempt:child");
        assert_eq!(model["partial"], true);

        journey["attempts"][0]["tasks"][1]["source"]["taskVersion"] = json!("v2");
        journey["attempts"][0]["tasks"][1]["task"]["version"] = json!("v2");
        let changed = journey_model(&journey, &expanded, false);
        assert!(!array(&changed["edges"]).contains(&connect(task, id, "evidence")));
        assert!(array(&changed["nodes"]).iter().any(|node| node["id"] == id));
        assert_eq!(changed["locale"], "zh");
    }
}
