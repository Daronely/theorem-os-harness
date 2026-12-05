use super::{Artifact, ArtifactKind, Detail, Fact, Inspector, Task};
use crate::{
    browser_translate::translated,
    workbench_task_evidence::{Check, Source},
};
use js_sys::Function;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use wasm_bindgen::JsValue;

#[derive(Default, Deserialize)]
pub(super) struct Observation {
    #[serde(default)]
    tasks: Vec<RecordedTask>,
    #[serde(default)]
    history: Vec<RecordedTask>,
    #[serde(default)]
    sources: Vec<Source>,
    #[serde(default)]
    checks: Vec<Check>,
    #[serde(default)]
    blockers: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecordedTask {
    id: String,
    version: String,
    kind: String,
    status: String,
    control: String,
    objective: String,
    owner: Option<String>,
    attempts: Option<u64>,
    #[serde(rename = "type")]
    exact_type: Option<String>,
    premises: Vec<String>,
    planned_dependencies: Vec<String>,
    proof: Proof,
    feedback: Option<String>,
    finding: Option<String>,
    #[serde(default)]
    parked_by: Vec<String>,
    #[serde(default)]
    parked_routes: Map<String, Value>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Proof {
    status: String,
    actual_references: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input_tokens: Option<Value>,
    cached_input_tokens: Option<Value>,
    output_tokens: Option<Value>,
    total_tokens: Option<Value>,
}

fn format_usage(usage: &Usage, translate: &Function, format_count: &Function) -> Option<String> {
    let count = |value: &Option<Value>| {
        value
            .as_ref()?
            .as_f64()
            .filter(|n| *n >= 0.0 && *n <= 9_007_199_254_740_991.0 && n.fract() == 0.0)
    };
    let (input, cached, output) = (
        count(&usage.input_tokens),
        count(&usage.cached_input_tokens),
        count(&usage.output_tokens),
    );
    let total = count(&usage.total_tokens).or_else(|| Some(input? + output?))?;
    let format = |value: f64| {
        format_count
            .call1(&JsValue::UNDEFINED, &value.into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_else(|| value.to_string())
    };
    let mut parts = vec![format(total)];
    if let Some(input) = input {
        let cache = cached
            .filter(|count| *count > 0.0)
            .map(|count| translated(translate, "（缓存命中 {0}）", &[&format(count)]))
            .unwrap_or_default();
        parts.push(translated(
            translate,
            "输入 {0}{1}",
            &[&format(input), &cache],
        ));
    }
    if let Some(output) = output {
        parts.push(translated(translate, "输出 {0}", &[&format(output)]));
    }
    Some(parts.join(" · "))
}

pub(crate) fn state_label(translate: &Function, state: &str) -> String {
    translated(
        translate,
        match state {
            "pending" => "待调度",
            "running" => "进行中",
            "blocked" => "受阻",
            "conditional" => "有条件结果",
            "delivered" => "已交付",
            "integrated" => "已集成",
            "completed" => "已完成",
            "none" => "尚无证明",
            "checked" => "已记录检查",
            "stale" => "旧版本证据",
            "unverified" => "未验证",
            "active" => "继续",
            "paused" => "暂停",
            "stopped" => "停止",
            "queued" => "排队中",
            "deliveredGuidance" => "已送达",
            "deferred" => "暂缓",
            "failed" => "失败",
            value => return value.to_owned(),
        },
        &[],
    )
}

impl Observation {
    pub(super) fn select(
        &self,
        task_id: &str,
        version: Option<&str>,
        translate: &Function,
        localize: &Function,
        token_text: &Function,
    ) -> Inspector {
        let current = self.tasks.iter().find(|task| task.id == task_id);
        let (task, historical) = if let Some(task) =
            current.filter(|task| version.is_none_or(|version| task.version == version))
        {
            (task, false)
        } else if let Some(version) = version {
            let Some(task) = self
                .history
                .iter()
                .find(|task| task.id == task_id && task.version == version)
            else {
                return Inspector::Missing {
                    id: task_id.to_owned(),
                    version: version.to_owned(),
                    has_current: current.is_some(),
                };
            };
            (task, true)
        } else {
            return Inspector::Empty;
        };

        let t = |key: &str| translated(translate, key, &[]);
        let state = if task.control == "active" {
            &task.status
        } else {
            &task.control
        };
        let mut facts = Vec::new();
        let mut fact = |name, value| {
            facts.push(Fact {
                name: t(name),
                value,
            })
        };
        if !historical {
            fact("负责人", task.owner.clone().unwrap_or_else(|| t("未记录")));
            fact(
                "任务状态",
                format!(
                    "{} / {}",
                    state_label(translate, &task.status),
                    state_label(translate, &task.control)
                ),
            );
            fact(
                "尝试次数",
                task.attempts
                    .map_or_else(|| t("未记录"), |count| count.to_string()),
            );
            if let Some(usage) = task
                .usage
                .as_ref()
                .and_then(|usage| format_usage(usage, translate, token_text))
            {
                fact("Token 用量", usage);
            }
        }
        let joined = |values: Vec<&str>| {
            if values.is_empty() {
                t("无")
            } else {
                values.join(", ")
            }
        };
        fact("记录的证明状态", state_label(translate, &task.proof.status));
        fact(
            "本版本需先完成",
            joined(
                task.planned_dependencies
                    .iter()
                    .map(String::as_str)
                    .collect(),
            ),
        );
        if !historical {
            fact(
                "计划消费者",
                joined(
                    self.tasks
                        .iter()
                        .filter(|consumer| consumer.planned_dependencies.contains(&task.id))
                        .map(|consumer| consumer.id.as_str())
                        .collect(),
                ),
            );
        }
        let consumers: Vec<_> = self.tasks.iter().filter_map(|consumer| {
            let references = consumer.proof.actual_references.as_ref()?;
            references["tasks"].as_array()?.iter().any(|reference| {
                reference["taskId"].as_str() == Some(&task.id)
                    && reference["taskDigest"].as_str() == Some(&task.version)
            }).then(|| json!({ "taskId": consumer.id, "taskVersion": consumer.version, "references": references }))
        }).collect();
        let mut details = Vec::new();
        let mut detail = |title, id, value| {
            details.push(Detail {
                title: t(title),
                id: format!("{id}-{}-{}", task.id, task.version),
                value,
            })
        };
        detail("前提", "premises", json!(task.premises));
        detail(
            "实际证明引用",
            "refs",
            task.proof
                .actual_references
                .clone()
                .unwrap_or_else(|| t("未记录").into()),
        );
        detail("实际消费者", "consumers", json!(consumers));
        let blockers: Vec<_> = self
            .blockers
            .iter()
            .filter(|blocker| {
                blocker["taskId"].as_str() == Some(&task.id)
                    && blocker["taskDigest"].as_str() == Some(&task.version)
            })
            .collect();
        if !blockers.is_empty() {
            detail("数学阻塞", "blockers", json!(blockers));
        }
        if let Some(feedback) = task.feedback.as_ref().filter(|text| !text.is_empty()) {
            detail("检查反馈", "feedback", json!(feedback));
        }
        if let Some(finding) = task.finding.as_ref().filter(|text| !text.is_empty()) {
            detail("研究发现", "finding", json!(finding));
        }
        if !task.parked_by.is_empty() {
            detail(
                "路线停放原因",
                "parked",
                json!({ "parkedBy": task.parked_by, "parkedRoutes": task.parked_routes }),
            );
        }

        let current_version = current.map(|task| task.version.as_str());
        let relationship = |version: &str| {
            t(if Some(version) == current_version {
                "当前"
            } else {
                "历史"
            })
        };
        let mut artifacts = Vec::new();
        let mut has_selected_source = false;
        for source in self.sources.iter().filter(|source| {
            source.identity.task_id == task.id
                && (!historical || source.identity.task_version == task.version)
        }) {
            let identity = &source.identity;
            let version = &identity.task_version;
            has_selected_source |= version == &task.version;
            let key = source.key();
            let short_commit: String = identity.commit.chars().take(8).collect();
            artifacts.push(Artifact {
                kind: ArtifactKind::Source,
                label: translated(
                    translate,
                    "{0}源码 · {1} · {2}",
                    &[&relationship(version), &source.file, &short_commit],
                ),
                attributes: HashMap::from([
                    ("data-collab-source".into(), task.id.clone()),
                    ("data-source-version".into(), version.clone()),
                    ("data-focus-key".into(), format!("source-{key}")),
                    ("data-source-snapshot".into(), key),
                ]),
            });
        }
        if !has_selected_source {
            artifacts.push(Artifact {
                kind: ArtifactKind::Source,
                label: translated(
                    translate,
                    "读取{0}版本源码",
                    &[&t(if historical { "所选历史" } else { "当前" })],
                ),
                attributes: HashMap::from([
                    ("data-collab-source".into(), task.id.clone()),
                    ("data-source-version".into(), task.version.clone()),
                    (
                        "data-focus-key".into(),
                        format!("source-{}-{}", task.id, task.version),
                    ),
                ]),
            });
        }
        let mut has_checks = false;
        for check in self.checks.iter().filter(|check| {
            check.identity.task_id == task.id
                && (!historical || check.identity.task_version == task.version)
        }) {
            let key = check.key();
            has_checks = true;
            artifacts.push(Artifact {
                kind: ArtifactKind::Check,
                label: translated(
                    translate,
                    "{0}检查 · {1}",
                    &[&relationship(&check.identity.task_version), &check.id],
                ),
                attributes: HashMap::from([
                    ("data-collab-check".into(), check.id.clone()),
                    ("data-focus-key".into(), format!("check-{key}")),
                    ("data-check-identity".into(), key),
                ]),
            });
        }
        Inspector::Task {
            task: Box::new(Task {
                id: task.id.clone(),
                version: task.version.clone(),
                kind_label: match task.kind.as_str() {
                    "research" => t("研究"),
                    "sketch" => t("草图"),
                    "lemma" => t("引理"),
                    "goal" => t("原始目标"),
                    kind => kind.to_owned(),
                },
                state: state.clone(),
                state_label: state_label(translate, state),
                proof: task.proof.status.clone(),
                objective: localize
                    .call1(&JsValue::UNDEFINED, &task.objective.as_str().into())
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_else(|| task.objective.clone()),
                historical,
                current_version: current_version.map(str::to_owned),
                facts,
                exact_type: task
                    .exact_type
                    .clone()
                    .unwrap_or_else(|| t("本任务未提供类型")),
                details,
                artifacts,
                has_checks,
            }),
        }
    }
}
