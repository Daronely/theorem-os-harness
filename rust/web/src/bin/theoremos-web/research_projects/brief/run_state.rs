use super::{Value, accepted, href, json, rows, text};

struct Failure {
    title: &'static str,
    detail: String,
    actions: Vec<(&'static str, &'static str)>,
}

const RETRY: (&str, &str) = ("retry", "重新运行");
const MORE_TASK: (&str, &str) = ("task", "补充研究任务");
const MORE_TURNS: (&str, &str) = ("turns", "提高轮次上限");

fn progress(run: &Value) -> (usize, bool) {
    const PREPARING: &[&str] = &[
        "preparing",
        "dependency_check",
        "proof_environment",
        "library_index",
        "ready",
        "preparation_finished",
        "preparation_failed",
    ];
    const SOLVING: &[&str] = &[
        "solve_started",
        "turn_started",
        "worker_activity",
        "turn_checkpoint",
        "turn_failed",
        "turn_retry",
        "proof_check_started",
        "proof_checked",
        "candidate_selected",
        "lemma_checked",
        "assembly_started",
        "source_rejected",
        "worker_failed",
    ];
    const EVALUATING: &[&str] = &["evaluation_started", "evaluation_finished"];
    let status = text(&run["status"]);
    let active = matches!(status, "queued" | "running");
    let mut index = usize::from(status == "running");
    if status != "queued" {
        for (stage, events, position) in [
            ("preparing", PREPARING, 1),
            ("solving", SOLVING, 2),
            ("evaluating", EVALUATING, 3),
        ] {
            if !text(&run["timings"][stage]).is_empty()
                || events.contains(&text(&run["phase"]))
                || rows(&run["events"])
                    .iter()
                    .any(|event| events.contains(&text(&event["type"])))
            {
                index = position;
            }
        }
        if text(&run["result"]["status"]).starts_with("evaluated_") {
            index = 3;
        }
    }
    (index, active)
}

fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if seconds < 60 {
        format!("{seconds} 秒")
    } else if minutes < 60 {
        if seconds.is_multiple_of(60) {
            format!("{minutes} 分钟")
        } else {
            format!("{minutes} 分 {} 秒", seconds % 60)
        }
    } else if minutes.is_multiple_of(60) {
        format!("{hours} 小时")
    } else {
        format!("{hours} 小时 {} 分", minutes % 60)
    }
}

fn time_failure(run: &Value) -> Failure {
    let seconds = run["maxRunSeconds"].as_u64().unwrap_or(0);
    let (detail, action) = if seconds == 0 {
        (
            "运行在解题预算内没有完成，已检查的成果保存在报告中。可以提高解题预算后重新运行。"
                .into(),
            ("budget", "提高解题预算"),
        )
    } else if seconds < 900 {
        (
            format!(
                "{}的解题预算用完时，还没有得到通过验收的完整证明。已检查的成果保存在报告中，可以提高解题预算后重新运行。",
                duration(seconds)
            ),
            ("budget", "提高解题预算"),
        )
    } else {
        (
            format!(
                "{}的解题预算（已是上限）用完时，还没有得到通过验收的完整证明。已检查的成果保存在报告中。可以在研究任务里补充证明思路，或换一个模型后重新运行。",
                duration(seconds)
            ),
            MORE_TASK,
        )
    };
    Failure {
        title: "已达到解题时间预算",
        detail,
        actions: vec![action],
    }
}

fn failure(run: &Value) -> Option<Failure> {
    let status = text(&run["status"]);
    if matches!(status, "queued" | "running" | "cancelled") || accepted(run) {
        return None;
    }
    let result = text(&run["result"]["status"]);
    let kind = run["failure"]["kind"].as_str().unwrap_or_else(|| {
        if run["phase"] == "interrupted" {
            "interrupted"
        } else if status == "error" {
            "unknown"
        } else if result == "limit_reached" {
            "time_limit"
        } else {
            ""
        }
    });
    let reason = text(&run["failure"]["reason"]);
    if kind == "time_limit" {
        if run["failure"]["reason"]
            .as_str()
            .unwrap_or(text(&run["result"]["report"]["reason"]))
            == "math_preparation_stopped"
        {
            let length = duration(if run["environment"] == "standard" {
                120
            } else {
                600
            });
            return Some(Failure {
                title: "证明环境准备超时",
                detail: format!(
                    "准备证明环境超过了 {length}的准备时限，解题没有开始。准备时限是固定的，和解题预算无关，提高解题预算不会改变它。Mathlib 环境第一次准备较慢，可以直接重新运行；反复出现时请点「反馈问题」。"
                ),
                actions: vec![RETRY],
            });
        }
        let mut guide = time_failure(run);
        if run["observation"]["inspection"]["planApproval"]["status"] == "pending" {
            guide.detail = "这次运行在计划批准前结束，已保存的计划与研究材料仍可查看。".into();
        } else if reason == "math_model_usage_unavailable" {
            guide.detail = "服务商没有返回完整的用量回执，为避免超出用量上限，后续调用已停止。已检查的成果保存在报告中。".into();
        }
        return Some(guide);
    }
    let (title, detail, actions) = match kind {
        "authentication" => (
            "API Key 未通过认证",
            "服务商拒绝了这个 API Key。请确认密钥属于所选服务商、没有过期且有模型权限，然后换一个密钥重新运行。",
            vec![("key", "更换 API Key")],
        ),
        "rate_limit" => (
            "服务商限制了请求",
            "账户额度不足，或同时发出的请求超过了服务商的并发上限。请检查余额和并发配额，或稍后再试。",
            if run["nativeTeamCapacity"].as_u64().unwrap_or_default() > 2 {
                vec![("workers", "减少团队人数"), RETRY]
            } else {
                vec![RETRY]
            },
        ),
        "network" => (
            "模型服务连接失败",
            "多次重试后仍无法连上模型服务，或请求超时。已检查的成果保存在报告中。请确认服务商状态后重新运行。",
            vec![RETRY],
        ),
        "budget" => (
            "已达到模型用量上限",
            "本次运行的模型用量已到上限，后续调用已停止。已检查的成果保存在报告中。",
            vec![("tokens", "调整用量上限")],
        ),
        "environment" => (
            "运行环境出错",
            "隔离运行环境没有正常完成，与题目和 API Key 无关。请重新运行；如果再次出现，请点「反馈问题」告诉我们，并附上运行档案。",
            vec![RETRY],
        ),
        "source" => (
            "Lean 原题无法载入",
            "原题没有通过载入检查。请确认源码能在所选证明环境中编译，且每个目标定理都保留了原始声明。",
            vec![("source", "修改原题")],
        ),
        "protocol" => (
            "Agent 返回了无效结果",
            "模型多次返回了格式无效的结果。可以换一个模型或提高推理强度后重新运行。",
            vec![RETRY],
        ),
        "interrupted" => (
            "服务重启，运行已中断",
            "服务在运行期间重启，本次运行没有恢复执行。已有的观测与证据已保留，可以重新运行。",
            vec![RETRY],
        ),
        "unknown" => (
            "运行没有完成",
            "运行在得到验收结果前停止了。报告中保留了已有记录，可以重新运行。",
            vec![RETRY],
        ),
        "" if result == "incomplete" => match text(&run["result"]["report"]["stopReason"]) {
            "math_run_stopped" => return Some(time_failure(run)),
            "math_turn_limit_reached" => (
                "研究轮次已用完",
                "Agent 用完了全部研究轮次，还没有得到完整证明。已检查的成果保存在报告中。可以提高轮次上限、增加 Agent，或在任务说明里补充思路。",
                vec![
                    if run["maxTurns"].as_u64().is_some_and(|turns| turns < 20) {
                        MORE_TURNS
                    } else {
                        MORE_TASK
                    },
                ],
            ),
            "math_research_routes_exhausted" => (
                "没有可以继续的研究路线",
                "轮次还有剩余，但计划中的研究路线都已停滞或用尽。已检查的成果保存在报告中。可以在任务说明里补充思路，或换一个模型后重新运行。",
                vec![RETRY],
            ),
            _ => (
                "没有得到完整证明",
                "Agent 用完了轮次，或没有可以继续的研究路线。已检查的成果保存在报告中。可以提高轮次上限、增加 Agent，或在任务说明里补充思路。",
                vec![MORE_TURNS],
            ),
        },
        _ => return None,
    };
    let detail = if reason == "math_model_usage_unavailable" {
        "服务商没有返回完整的用量回执，为避免超出用量上限，后续调用已停止。已检查的成果保存在报告中。"
    } else {
        detail
    };
    Some(Failure {
        title,
        detail: detail.into(),
        actions,
    })
}

fn accepted_detail(run: &Value) -> String {
    let formal = &run["formalization"];
    if !formal.is_object() {
        return "完整原题通过独立 Lean 验收。".into();
    }
    let confirmation = text(&formal["confirmation"]);
    let reviewed = !text(&formal["evidenceSha256"]).is_empty()
        && !text(&formal["confirmedAt"]).is_empty()
        && matches!(confirmation, "" | "automatic" | "manual");
    if reviewed {
        return if formal["reviewMode"] == "direct" {
            "冻结的 Lean 陈述已通过独立验收；原题含义请查看形式化记录。"
        } else {
            "冻结的 Lean 陈述已通过独立验收；原文与陈述的对应关系见形式化审核。"
        }
        .into();
    }
    let meaning = match confirmation {
        "manual" => "原题含义：你已确认 Lean 陈述。",
        "pending" => "原题含义：后台审核中；代码与已有 Lean 验收结果可继续使用。",
        "rejected" => "原题含义：审核要求修改陈述；已有代码与证明对应此候选。",
        "interrupted" => "原题含义：审核已停止，尚未审核通过；已有代码与 Lean 验收结果已保留。",
        "superseded" => "原题含义：此陈述已被新版本替代；已有代码与证明对应旧候选。",
        "automatic" => "原题含义：模型审核通过，未经人工确认。",
        _ => "原题含义：未记录确认方式，请核对 Lean 陈述。",
    };
    format!("候选 Lean 陈述已通过独立验收。 {meaning}")
}

fn detail(run: &Value, index: usize, failure: Option<&Failure>) -> String {
    if let Some(failure) = failure {
        return failure.detail.clone();
    }
    if let Some(error) = run["error"].as_str().filter(|value| !value.is_empty()) {
        return error.into();
    }
    let approval = &run["observation"]["inspection"]["planApproval"];
    match text(&run["status"]) {
        "cancelled" => "任务已停止。".into(),
        "queued" => {
            let queue = &run["queue"];
            if !queue.is_object() {
                return "等待可用的运行环境。".into();
            }
            let ahead = queue["ahead"].as_u64().unwrap_or_default();
            let running = queue["running"].as_u64().unwrap_or_default();
            let slots = queue["slots"].as_u64().unwrap_or_default();
            if ahead > 0 {
                format!(
                    "前面还有 {ahead} 个任务，{running}/{slots} 个运行位正在使用。轮到后自动开始，可以关闭页面。"
                )
            } else if running < slots {
                "下一个开始运行。".into()
            } else {
                format!(
                    "排在第 1 位，{running}/{slots} 个运行位正在使用，有任务结束后自动开始。可以关闭页面。"
                )
            }
        }
        "running" if index == 1 => {
            let environment = if run["environment"] == "mathlib" {
                "Mathlib 依赖"
            } else {
                "Lean 环境"
            };
            format!("{environment}准备中，解题尚未开始；解题预算从构造证明开始计时。")
        }
        "running" if index == 3 => {
            if run["formalization"].is_object() {
                "正在独立验证固定的 Lean 陈述。".into()
            } else {
                "正在独立验证完整原题。".into()
            }
        }
        "running" if approval["status"] == "pending" => {
            if approval["leadRevising"] == true {
                "Lead 正在按你的留言修改研究计划，改完后再请你批准。".into()
            } else {
                "Lead 已经拟好研究计划，等你批准后 Agent 才开始工作。".into()
            }
        }
        "running" if approval["status"] == "awaiting-plan" => {
            "Lead 正在拟定研究计划，拟好后会请你批准。".into()
        }
        "running" => "正在构造与检查候选证明。".into(),
        _ if accepted(run) => accepted_detail(run),
        _ if run["result"]["status"] == "evaluated_failed" => {
            "候选证明未通过独立 Lean 验收。".into()
        }
        _ if run["result"]["status"] == "evaluated_rejected" => {
            "候选未满足验收约束，详情见报告。".into()
        }
        "error" => "运行环境或模型会话发生错误。".into(),
        _ => "本次研究尚未得到通过完整原题验收的证明。".into(),
    }
}

fn date(value: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|at| at.timestamp_millis())
}

fn actions(run: &Value, failure: Option<&Failure>) -> Vec<Value> {
    let observation = &run["observation"]["inspection"];
    let tasks = rows(&observation["tasks"]);
    let evaluated =
        rows(&run["result"]["report"]["evaluator"]["verification"]["verification"]["results"]);
    let frontiers = rows(&observation["mathematics"]["snapshot"]["goals"]);
    let mut seen = std::collections::HashSet::new();
    let has_checked_goal = rows(&observation["problem"]["targets"])
        .iter()
        .chain(evaluated)
        .filter_map(|item| item["theoremName"].as_str())
        .chain(
            tasks
                .iter()
                .filter(|task| task["kind"] == "goal")
                .filter_map(|task| task["theorem"].as_str()),
        )
        .filter(|name| !name.is_empty() && seen.insert(*name))
        .take(64)
        .any(|name| {
            !evaluated.iter().any(|row| row["theoremName"] == name)
                && tasks
                    .iter()
                    .find(|task| task["kind"] == "goal" && task["theorem"] == name)
                    .is_some_and(|task| {
                        frontiers
                            .iter()
                            .rfind(|goal| goal["taskId"] == task["id"])
                            .is_some_and(|goal| goal["closed"] == true)
                    })
        });
    let checked = has_checked_goal
        || tasks.iter().any(|task| {
            task["proof"]["status"] == "checked"
                && task["control"] != "stopped"
                && matches!(text(&task["kind"]), "goal" | "lemma")
        });
    let failed = tasks
        .iter()
        .any(|task| task["proof"]["status"] == "failed" && task["control"] != "stopped");
    let mut actions = Vec::new();
    if checked {
        actions.push(("continue-checked", "从已检查的代码继续"));
    }
    if failed {
        actions.push(("ask-failed", "问为什么没通过"));
    }
    if let Some(failure) = failure {
        actions.extend_from_slice(&failure.actions);
    } else {
        actions.push(("retry", "复用配置重新研究"));
    }
    let run_id = text(&run["id"]);
    actions
        .into_iter()
        .take(3)
        .map(|(id, label)| {
            json!({
                "id":id,"label":label,"href":href("./",[("run",run_id),("recovery",id)]),
            })
        })
        .collect()
}

pub(super) fn read(run: &Value, controls: &str, owned: bool) -> Value {
    let (index, active) = progress(run);
    let approval = &run["observation"]["inspection"]["planApproval"];
    let waiting = run["status"] == "running" && approval["status"] == "pending";
    let revising = waiting && approval["leadRevising"] == true;
    let failure = failure(run);
    let phase = text(&run["phase"]);
    let title = if let Some(failure) = &failure {
        failure.title
    } else {
        match text(&run["status"]) {
            "queued" => "等待运行",
            "cancelled" => "已取消",
            "error" => "运行错误",
            "completed" if accepted(run) => "验收通过",
            "completed"
                if matches!(
                    text(&run["result"]["status"]),
                    "evaluated_failed" | "evaluated_rejected"
                ) =>
            {
                "验收未通过"
            }
            _ if !active => "研究已结束",
            _ if phase == "proof_check_started" => "检查候选证明",
            _ if index == 2 && waiting => {
                if revising {
                    "Lead 正在改计划"
                } else {
                    "等你批准计划"
                }
            }
            _ => ["排队", "准备环境", "构造证明", "独立验收"][index],
        }
    };
    let now = chrono::Utc::now().timestamp_millis();
    let end = if active {
        Some(now)
    } else {
        date(
            run.get("finishedAt")
                .filter(|value| !value.is_null())
                .unwrap_or(&run["updatedAt"]),
        )
    };
    let elapsed = end
        .zip(date(&run["createdAt"]))
        .map(|(end, start)| (end - start).max(0));
    let mut value = json!({
        "status":run["status"],"phase":phase,"title":title,"detail":detail(run,index,failure.as_ref()),
        "updatedAt":run["updatedAt"],"elapsedMs":elapsed,"active":active,"waitingForApproval":waiting,"revisingPlan":revising,
        "hasTaskRoute":!rows(&run["observation"]["inspection"]["tasks"]).is_empty(),
        "owned":owned,"controlsHref":controls,
        "actions":if owned && !active && !accepted(run) { actions(run,failure.as_ref()) } else { Vec::new() },
    });
    let gated = approval["required"] == true && approval["status"] != "approved";
    if run["status"] == "running"
        && index == 2
        && !gated
        && let Some(last) = [
            date(&run["timings"]["solving"]),
            date(&run["progressAt"]),
            approval["approvedAt"].as_i64(),
        ]
        .into_iter()
        .flatten()
        .max()
        && now.saturating_sub(last) / 60_000 >= 10
    {
        value["stalledMinutes"] = json!(now.saturating_sub(last) / 60_000);
    }
    value
}
