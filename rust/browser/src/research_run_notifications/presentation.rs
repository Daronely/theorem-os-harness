//! Result and plan descriptions shown by desktop reminders.
use super::{Kind, approval, field, string};
use crate::workbench_messages::{localize, translate};
use wasm_bindgen::JsValue;

pub(super) fn open_title(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return String::new();
    }
    let name = if name.chars().count() > 30 {
        format!("{}…", name.chars().take(29).collect::<String>())
    } else {
        name.to_owned()
    };
    format!("{name} · TheoremOS")
}

pub(super) fn message(english: bool, kind: Kind, run: &JsValue) -> (String, String) {
    let t = |key| translate(english, key, &[]);
    if matches!(kind, Kind::Waiting) {
        return (
            t("研究计划等你批准"),
            t("Lead 已经拟好研究计划，等你批准后 Agent 才开始工作。"),
        );
    }

    let status = string(run, "status");
    let result = field(run, "result");
    let verdict = string(&result, "status");
    let accepted = status == "completed" && verdict == "evaluated_passed";
    let phase = match (status.as_str(), verdict.as_str()) {
        ("cancelled", _) => "已取消",
        ("error", _) => "运行错误",
        _ if accepted => "验收通过",
        (_, "evaluated_failed" | "evaluated_rejected") => "验收未通过",
        _ => "研究已结束",
    };
    let description = if !accepted
        && status != "cancelled"
        && let Some(description) = failure(english, run, &result, &status, &verdict)
    {
        description
    } else if let Some(error) = field(run, "error")
        .as_string()
        .filter(|error| !error.is_empty())
    {
        localize(english, &error).into_owned()
    } else if accepted {
        accepted_description(english, &field(run, "formalization"))
    } else {
        t(match (status.as_str(), verdict.as_str()) {
            ("cancelled", _) => "任务已停止。",
            (_, "evaluated_failed") => "候选证明未通过独立 Lean 验收。",
            (_, "evaluated_rejected") => "候选未满足验收约束，详情见报告。",
            ("error", _) => "运行环境或模型会话发生错误。",
            _ => "本次研究尚未得到通过完整原题验收的证明。",
        })
    };
    (t(phase), description)
}

fn accepted_description(english: bool, statement: &JsValue) -> String {
    let t = |key| translate(english, key, &[]);
    if !statement.is_object() {
        return t("完整原题通过独立 Lean 验收。");
    }
    let confirmation = field(statement, "confirmation");
    if field(statement, "evidenceSha256").is_truthy()
        && field(statement, "confirmedAt").is_truthy()
        && (confirmation.is_undefined()
            || matches!(
                confirmation.as_string().as_deref(),
                Some("automatic" | "manual")
            ))
    {
        return if field(statement, "reviewMode") == "direct" {
            t("冻结的 Lean 陈述已通过独立验收；原题含义请查看形式化记录。")
        } else {
            t("冻结的 Lean 陈述已通过独立验收；原文与陈述的对应关系见形式化审核。")
        };
    }
    let meaning = match confirmation.as_string().as_deref() {
        Some("manual") => "原题含义：你已确认 Lean 陈述。",
        Some("automatic") => "原题含义：模型审核通过，未经人工确认。",
        Some("pending") => "原题含义：后台审核中；代码与已有 Lean 验收结果可继续使用。",
        Some("rejected") => "原题含义：审核要求修改陈述；已有代码与证明对应此候选。",
        Some("interrupted") => {
            "原题含义：审核已停止，尚未审核通过；已有代码与 Lean 验收结果已保留。"
        }
        Some("superseded") => "原题含义：此陈述已被新版本替代；已有代码与证明对应旧候选。",
        _ => "原题含义：未记录确认方式，请核对 Lean 陈述。",
    };
    format!("{} {}", t("候选 Lean 陈述已通过独立验收。"), t(meaning))
}

fn failure(
    english: bool,
    run: &JsValue,
    result: &JsValue,
    status: &str,
    verdict: &str,
) -> Option<String> {
    let t = |key| translate(english, key, &[]);
    let failure = field(run, "failure");
    let report = field(result, "report");
    let reason = field(&failure, "reason").as_string();
    let kind = string(&failure, "kind");
    let kind = if !kind.is_empty() {
        kind.as_str()
    } else if field(run, "phase") == "interrupted" {
        "interrupted"
    } else if status == "error" {
        "unknown"
    } else if verdict == "limit_reached" {
        "time_limit"
    } else {
        ""
    };
    if kind == "time_limit" {
        if reason.as_deref() == Some("math_preparation_stopped")
            || (reason.is_none() && field(&report, "reason") == "math_preparation_stopped")
        {
            let minutes = if field(run, "environment") == "standard" {
                "2"
            } else {
                "10"
            };
            let duration = translate(english, "{0} 分钟", &[minutes]);
            return Some(translate(
                english,
                "准备证明环境超过了 {0}的准备时限，解题没有开始。准备时限是固定的，和解题预算无关，提高解题预算不会改变它。Mathlib 环境第一次准备较慢，可以直接重新运行；反复出现时请点「反馈问题」。",
                &[&duration],
            ));
        }
        if field(&approval(run), "status") == "pending" {
            return Some(t(
                "这次运行在计划批准前结束，已保存的计划与研究材料仍可查看。",
            ));
        }
    }
    if !kind.is_empty() && reason.as_deref() == Some("math_model_usage_unavailable") {
        return Some(t(
            "服务商没有返回完整的用量回执，为避免超出用量上限，后续调用已停止。已检查的成果保存在报告中。",
        ));
    }
    let key = match kind {
        "authentication" => {
            "服务商拒绝了这个 API Key。请确认密钥属于所选服务商、没有过期且有模型权限，然后换一个密钥重新运行。"
        }
        "rate_limit" => {
            "账户额度不足，或同时发出的请求超过了服务商的并发上限。请检查余额和并发配额，或稍后再试。"
        }
        "network" => {
            "多次重试后仍无法连上模型服务，或请求超时。已检查的成果保存在报告中。请确认服务商状态后重新运行。"
        }
        "budget" => "本次运行的模型用量已到上限，后续调用已停止。已检查的成果保存在报告中。",
        "time_limit" => return Some(time_limit(english, run)),
        "environment" => {
            "隔离运行环境没有正常完成，与题目和 API Key 无关。请重新运行；如果再次出现，请点「反馈问题」告诉我们，并附上运行档案。"
        }
        "source" => {
            "原题没有通过载入检查。请确认源码能在所选证明环境中编译，且每个目标定理都保留了原始声明。"
        }
        "protocol" => "模型多次返回了格式无效的结果。可以换一个模型或提高推理强度后重新运行。",
        "interrupted" => {
            "服务在运行期间重启，本次运行没有恢复执行。已有的观测与证据已保留，可以重新运行。"
        }
        "unknown" => "运行在得到验收结果前停止了。报告中保留了已有记录，可以重新运行。",
        "" if verdict == "incomplete" => match string(&report, "stopReason").as_str() {
            "math_turn_limit_reached" => {
                "Agent 用完了全部研究轮次，还没有得到完整证明。已检查的成果保存在报告中。可以提高轮次上限、增加 Agent，或在任务说明里补充思路。"
            }
            "math_research_routes_exhausted" => {
                "轮次还有剩余，但计划中的研究路线都已停滞或用尽。已检查的成果保存在报告中。可以在任务说明里补充思路，或换一个模型后重新运行。"
            }
            "math_run_stopped" => return Some(time_limit(english, run)),
            _ => {
                "Agent 用完了轮次，或没有可以继续的研究路线。已检查的成果保存在报告中。可以提高轮次上限、增加 Agent，或在任务说明里补充思路。"
            }
        },
        _ => return None,
    };
    Some(t(key))
}

fn time_limit(english: bool, run: &JsValue) -> String {
    let seconds = field(run, "maxRunSeconds")
        .as_f64()
        .unwrap_or_default()
        .max(0.0) as u64;
    if seconds == 0 {
        return translate(
            english,
            "运行在解题预算内没有完成，已检查的成果保存在报告中。可以提高解题预算后重新运行。",
            &[],
        );
    }
    let minutes = seconds / 60;
    let remainder = seconds % 60;
    let duration = if minutes == 0 {
        translate(english, "{0} 秒", &[&seconds.to_string()])
    } else if remainder == 0 {
        translate(english, "{0} 分钟", &[&minutes.to_string()])
    } else {
        translate(
            english,
            "{0} 分 {1} 秒",
            &[&minutes.to_string(), &remainder.to_string()],
        )
    };
    let template = if seconds < 900 {
        "{0}的解题预算用完时，还没有得到通过验收的完整证明。已检查的成果保存在报告中，可以提高解题预算后重新运行。"
    } else {
        "{0}的解题预算（已是上限）用完时，还没有得到通过验收的完整证明。已检查的成果保存在报告中。可以在研究任务里补充证明思路，或换一个模型后重新运行。"
    };
    translate(english, template, &[&duration])
}
