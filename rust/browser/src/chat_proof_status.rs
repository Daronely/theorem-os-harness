mod view;
use crate::browser_translate::translated;
use js_sys::{Function, Object, Reflect};
use wasm_bindgen::prelude::*;

fn field(value: &JsValue, key: &str) -> JsValue {
    if value.is_object() {
        Reflect::get(value, &key.into()).unwrap_or(JsValue::UNDEFINED)
    } else {
        JsValue::UNDEFINED
    }
}

fn string(value: &JsValue, key: &str) -> String {
    field(value, key).as_string().unwrap_or_default()
}

fn present(value: &JsValue, key: &str) -> bool {
    field(value, key).is_truthy()
}

fn phase_label(phase: &str) -> &str {
    match phase {
        "" | "queued" => "等待开始",
        "preparing" => "准备证明环境",
        "planning" => "理解题目与定义",
        "generating" => "生成 Lean 陈述",
        "compiling" => "检查 Lean 陈述",
        "translating" => "核对自然语言与 Lean",
        "reviewing" => "审核原题一致性",
        "finishing" => "整理形式化结果",
        _ => "形式化",
    }
}

fn meaning_label(confirmation: &str, direct: bool) -> &str {
    match confirmation {
        "manual" => "原题含义：你已确认 Lean 陈述。",
        "pending" => "原题含义：后台审核中；代码与已有 Lean 验收结果可继续使用。",
        "rejected" => "原题含义：审核要求修改陈述；已有代码与证明对应此候选。",
        "interrupted" => "原题含义：审核已停止，尚未审核通过；已有代码与 Lean 验收结果已保留。",
        "superseded" => "原题含义：此陈述已被新版本替代；已有代码与证明对应旧候选。",
        _ if direct => "Lean 陈述编译通过；原题含义请查看形式化记录。",
        "automatic" => "原题含义：模型审核通过，未经人工确认。",
        _ => "原题含义：未记录确认方式，请核对 Lean 陈述。",
    }
}

/// Read the current proof and statement separately. Only the independent check can mark a proof accepted.
#[wasm_bindgen]
pub fn chat_proof_status(
    run: &JsValue,
    item: &JsValue,
    options: &JsValue,
    translate: &Function,
    run_label: &Function,
    run_description: &Function,
) -> Result<JsValue, JsValue> {
    let t = |key| translated(translate, key, &[]);
    let status = string(run, "status");
    let statement_status = string(item, "status");
    let result = string(&field(run, "result"), "status");
    let proof_active = matches!(status.as_str(), "queued" | "running");
    let review_active = matches!(statement_status.as_str(), "queued" | "running");
    let active = proof_active || review_active;
    let accepted = status == "completed" && result == "evaluated_passed";
    let research_error = string(item, "researchError");
    let statement_failed =
        matches!(statement_status.as_str(), "error" | "exhausted") || !research_error.is_empty();
    let failure = field(run, "failure");
    let run_failed = status == "error"
        || matches!(result.as_str(), "evaluated_failed" | "evaluated_rejected")
        || (status == "completed"
            && !accepted
            && failure.is_truthy()
            && !matches!(string(&failure, "kind").as_str(), "budget" | "time_limit"));
    let has_run = run.is_truthy();
    let failed = if has_run {
        run_failed
    } else {
        statement_failed
    };
    let statement = field(run, "formalization");
    let has_statement = statement.is_truthy();
    let statement_confirmation = field(&statement, "confirmation");
    let accepted_confirmation = statement_confirmation.as_string().unwrap_or_default();
    let reviewed = has_run
        && (!has_statement
            || (present(&statement, "evidenceSha256")
                && present(&statement, "confirmedAt")
                && (statement_confirmation.is_undefined()
                    || matches!(accepted_confirmation.as_str(), "manual" | "automatic"))));
    let compiled = present(item, "compiled");
    let has_report = present(item, "report");
    let confirmation = statement_confirmation
        .as_string()
        .or_else(|| field(item, "confirmation").as_string())
        .unwrap_or_else(|| {
            if compiled && review_active {
                "pending".into()
            } else {
                String::new()
            }
        });
    let review_mode = field(item, "reviewMode")
        .as_string()
        .unwrap_or_else(|| string(&statement, "reviewMode"));
    let direct = review_mode == "direct"
        || string(&field(item, "report"), "semanticReview") == "not-performed";
    let missing = present(options, "missingTask");
    let show_decision = present(options, "statementDecision");
    let detailed_acceptance = present(options, "simple") && accepted && !missing;
    let progress = field(options, "formalProgress");
    let phase = string(&field(item, "progress"), "phase");
    let background_label = "Lean 陈述已编译，可以查看和下载；原题含义正在后台审核。";
    let title = if has_run {
        if accepted {
            t(if !has_statement {
                "完整原题通过"
            } else if reviewed {
                "Lean 陈述证明通过"
            } else {
                "候选 Lean 陈述证明通过"
            })
        } else if proof_active {
            translated(run_label, "active", &[])
        } else if review_active {
            t(phase_label(&phase))
        } else if status == "cancelled" {
            t("已取消")
        } else if failed {
            t("运行失败")
        } else {
            translated(run_label, "stopped", &[])
        }
    } else {
        t(if failed && !research_error.is_empty() {
            "证明研究未能启动"
        } else if failed {
            "形式化未完成"
        } else if statement_status == "cancelled" {
            "已取消"
        } else if active && present(&progress, "revising") {
            "根据 Lean 报错修改陈述"
        } else if active {
            phase_label(&phase)
        } else if matches!(statement_status.as_str(), "review" | "confirmed") && direct {
            "Lean 代码已就绪"
        } else if statement_status == "review" {
            "陈述待核对"
        } else if statement_status == "confirmed" {
            "陈述已确认"
        } else if missing {
            "关联任务记录已删除"
        } else {
            "正在读取任务"
        })
    };
    let description = if missing {
        t("原题和对话仍保留，可以修改题目后重新发送。")
    } else if accepted {
        t(if !has_statement {
            "目标声明没有改动，没有 sorry 或额外公理，Lean 内核在隔离环境中确认通过。"
        } else if reviewed {
            "冻结的 Lean 陈述已通过独立验收。"
        } else {
            "候选 Lean 陈述已通过独立验收。"
        })
    } else if has_run {
        run_description
            .call0(&JsValue::UNDEFINED)?
            .as_string()
            .unwrap_or_default()
    } else if failed {
        t("本次生成未完成。")
    } else if statement_status == "cancelled" {
        t("任务已停止，已保存的消息仍可查看。")
    } else if active && compiled {
        t(background_label)
    } else {
        field(&progress, "description")
            .as_string()
            .unwrap_or_else(|| t("陈述检查不代表证明通过，最终结果以 Lean 独立验收为准。"))
    };
    let failure_code = if !statement_failed {
        String::new()
    } else if research_error.is_empty() {
        string(item, "reason")
    } else {
        research_error
    };
    let show_description =
        (has_run || failure_code.is_empty()) && (!show_decision || failed) && !detailed_acceptance;
    let queue = field(item, "queue");
    let queue = if !has_run && statement_status == "queued" && queue.is_truthy() {
        let values = ["position", "ahead", "running"].map(|name| {
            field(&queue, name)
                .as_f64()
                .map(|v| v.to_string())
                .unwrap_or_default()
        });
        translated(
            translate,
            "排队第 {0} 位 · 前方 {1} 项等待 · {2} 项执行中",
            &values.each_ref().map(String::as_str),
        )
    } else {
        String::new()
    };
    let background = if compiled && review_active {
        t(if accepted {
            "候选 Lean 陈述已证明，原题含义仍在后台审核。"
        } else if proof_active {
            "证明与原题含义审核同时进行，已有代码可以立即使用。"
        } else {
            background_label
        })
    } else {
        String::new()
    };
    let verdict = if !show_decision && (has_report || compiled || has_statement) {
        let label = if accepted && has_statement {
            let direct_statement = string(&statement, "reviewMode") == "direct";
            if direct_statement && matches!(accepted_confirmation.as_str(), "" | "automatic") {
                "原题含义：请查看形式化记录。"
            } else {
                meaning_label(&accepted_confirmation, direct_statement)
            }
        } else if direct && matches!(confirmation.as_str(), "" | "automatic") {
            "Lean 编译通过"
        } else {
            meaning_label(&confirmation, review_mode == "direct")
        };
        format!(
            "{} {}",
            t(label),
            t("Lean 验收证明的是这份陈述，不能替代对自然语言原意的核对。")
        )
    } else {
        String::new()
    };
    let icon = if accepted {
        "circle-check"
    } else if failed {
        "circle-alert"
    } else if active {
        "clock-3"
    } else if !has_run && has_report {
        "file-code-2"
    } else {
        "square"
    };
    let original_in_failure = !failure_code.is_empty() && (has_report || compiled);
    let status = Object::new();
    for (key, value) in [
        ("active", active.into()),
        ("proofActive", proof_active.into()),
        ("accepted", accepted.into()),
        ("reviewed", reviewed.into()),
        ("failed", failed.into()),
        ("title", title.into()),
        ("icon", icon.into()),
        ("description", description.into()),
        ("showDescription", show_description.into()),
        ("detailedAcceptance", detailed_acceptance.into()),
        ("confirmation", confirmation.into()),
        ("failureCode", failure_code.into()),
        ("originalInFailure", original_in_failure.into()),
        ("queue", queue.into()),
        ("background", background.into()),
        ("verdict", verdict.into()),
    ] {
        Reflect::set(&status, &key.into(), &value)?;
    }
    Ok(status.into())
}
