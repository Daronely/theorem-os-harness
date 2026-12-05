use crate::workbench_messages::translate;
use std::{collections::HashMap, sync::LazyLock};

static REASONS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../apps/web/formalizationStopReasons.json"
    ))
    .expect("formalization stop reasons")
});

pub(super) fn message(english: bool, code: &str) -> String {
    let key = code.split(':').next().unwrap_or(code);
    let summary = REASONS.get(key).unwrap_or(&REASONS["default"]);
    let next = match code {
        "formalization_token_limit" | "math_total_token_limit" | "formalization_time_limit" => {
            "先核对本次用量和预算；如需再试，可重新发送原题。不会自动重试，也不会自动增加预算。"
        }
        "formalization_research_queue_failed" | "formalization_research_interrupted" => {
            "保留这份陈述，点击「继续证明」重新进入证明队列。"
        }
        "formalization_runtime_unavailable"
        | "formalization_interrupted"
        | "formalization_role_isolation_failed"
        | "formalization_isolation_failed" => {
            "待服务恢复后可重新发送原题；持续失败时请提供错误代码联系管理员。不会自动重试。"
        }
        "formalization_source_too_large" | "formalization_rounds_exhausted" => {
            "检查题目范围与表述后重新发送；不会自动重试。"
        }
        _ => "可重新发送原题。若多次失败，请提供错误代码。",
    };
    [
        translate(english, summary, &[]),
        translate(english, next, &[]),
    ]
    .join(if english { " " } else { "" })
}
