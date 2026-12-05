use super::{Brief, display::Labels, nonempty, translate};
use js_sys::Number;
use wasm_bindgen::JsValue;
use web_sys::Url;

pub(super) fn markdown(brief: &Brief, labels: &Labels, origin: &str) -> Result<String, JsValue> {
    let t = |zh, en| translate(labels.english, zh, en);
    let base = format!("{origin}/");
    let link = |href: &str| Url::new_with_base(href, &base).map(|url| url.href());
    let code = |value: &str| {
        let mut fence = 3;
        let mut consecutive = 0;
        for byte in value.bytes() {
            if byte == b'\x60' {
                consecutive += 1;
                fence = fence.max(consecutive + 1);
            } else {
                consecutive = 0;
            }
        }
        let delimiter = "\x60".repeat(fence);
        format!("{delimiter}\n{value}\n{delimiter}")
    };
    let check_label = |passed| {
        if passed {
            t("通过", "Passed")
        } else {
            t("未通过", "Failed")
        }
    };
    let join = |values: &[String], separator: &str| {
        if values.is_empty() {
            "∅".into()
        } else {
            values.join(separator)
        }
    };
    let mut paragraphs = vec![
        format!("# {}", brief.title),
        format!("{}: {}", t("生成时间", "Generated"), brief.generated_at),
        format!("## {}", t("问题与结论", "Problem and result")),
        brief.statement.clone(),
        format!("{}: {}", t("当前验收", "Current acceptance"), brief.status),
        format!(
            "[{}]({})",
            t("打开研究", "Open research"),
            link(&brief.run_href)?
        ),
        format!(
            "{}\n\n{}",
            t("冻结的 Lean 陈述", "Frozen Lean statement"),
            code(&brief.lean_statement)
        ),
        format!(
            "{}: {}\n\n{}: {}",
            t("环境", "Environment"),
            brief.environment,
            t("原题源码摘要", "Original source digest"),
            brief.source_digest
        ),
    ];
    if let Some(digest) = nonempty(&brief.environment_digest) {
        paragraphs.push(format!("{}: {digest}", t("环境摘要", "Environment digest")));
    }
    if let Some(formalization) = &brief.formalization {
        paragraphs.push(labels.confirmation(formalization)?);
        if let Some(digest) = nonempty(&formalization.evidence_digest) {
            paragraphs.push(format!(
                "{}: {digest}",
                t("形式化证据", "Formalization evidence")
            ));
        }
    }
    paragraphs.push(format!("## {}", t("历次尝试", "Research attempts")));
    for (index, attempt) in brief.attempts.iter().enumerate() {
        let failure = nonempty(&attempt.failure)
            .map(|value| format!(" · {value}"))
            .unwrap_or_default();
        paragraphs.push(format!(
            "{}. [{}]({}) · {}\n   {}{failure}\n   {}: {}",
            index + 1,
            attempt.title,
            link(&attempt.href)?,
            attempt.status,
            attempt.created_at,
            t("源码摘要", "Source digest"),
            attempt.source_digest,
        ));
    }
    paragraphs.push(format!("## {}", t("证明路线", "Proof routes")));
    for route in &brief.routes {
        paragraphs.push(format!(
            "{}: {} → {} → {}",
            route.id,
            join(&route.prerequisites, " + "),
            route.closing_task_id,
            route.target_task_id,
        ));
    }
    for (index, task) in brief.tasks.iter().enumerate() {
        paragraphs.extend([
            format!("### {}. {}", index + 1, task.title),
            format!("{} · {} · {}", task.kind, task.status, task.proof_status),
            format!(
                "[{}]({})",
                t("打开这一步", "Open this step"),
                link(&task.href)?
            ),
            task.objective.clone(),
            task.statement.clone().unwrap_or_default(),
            format!(
                "{}: {}",
                t("依赖", "Dependencies"),
                join(&task.depends_on, ", ")
            ),
        ]);
        if !task.premises.is_empty() {
            paragraphs.push(format!(
                "{}: {}",
                t("前提", "Premises"),
                task.premises.join("; ")
            ));
        }
        for (field, label) in [
            (&task.derivation, t("推导", "Derivation")),
            (&task.finding, t("研究结论", "Finding")),
            (&task.feedback, t("反馈", "Feedback")),
        ] {
            if let Some(value) = nonempty(field) {
                paragraphs.push(format!("{label}:\n\n{value}"));
            }
        }
        paragraphs.push(format!(
            "{}: {}",
            t("任务版本", "Task version"),
            task.version
        ));
        if let Some(commit) = nonempty(&task.commit) {
            paragraphs.push(format!("{}: {commit}", t("提交", "Commit")));
        }
        for check in &task.checks {
            paragraphs.push(format!(
                "{}: {} · {}",
                t("任务检查", "Task check"),
                check.id,
                check_label(check.passed)
            ));
        }
    }
    paragraphs.push(format!(
        "## {}",
        t("人工决定与处理", "Human decisions and responses")
    ));
    for decision in &brief.decisions {
        paragraphs.push(labels.decision(decision).into());
        paragraphs.push(format!(
            "{}: {} · {}: {}",
            t("投递", "Delivery"),
            decision.delivery,
            t("决定", "Decision"),
            decision.decision
        ));
        if let Some(reason) = nonempty(&decision.reason) {
            paragraphs.push(reason.into());
        }
        if let Some(execution) = nonempty(&decision.execution) {
            paragraphs.push(format!("{}: {execution}", t("执行", "Execution")));
        }
        if !decision.evidence_refs.is_empty() {
            paragraphs.push(format!(
                "{}: {}",
                t("依据", "Evidence"),
                decision.evidence_refs.join(", ")
            ));
        }
    }
    if brief.decisions.is_empty() {
        paragraphs.push(
            t(
                "本次研究没有保存人工决定。",
                "No human decision was recorded for this run.",
            )
            .into(),
        );
    }
    paragraphs.extend([
        format!("## {}", t("验收与检查", "Acceptance and checks")),
        format!(
            "{}: {}",
            if brief.formalization.is_some() {
                t("Lean 陈述验收", "Lean statement acceptance")
            } else {
                t("完整原题验收", "Full problem acceptance")
            },
            brief.acceptance.status
        ),
        t(
            "以下是保存的任务检查，不替代完整原题的独立验收。",
            "The task checks below do not replace independent acceptance of the full problem.",
        )
        .into(),
    ]);
    for check in &brief.acceptance.checks {
        paragraphs.push(format!(
            "{} @ {}: {} · {}",
            check.task_id,
            check.version,
            check_label(check.passed),
            check.id
        ));
    }
    paragraphs.extend([
        format!("## {}", t("用量", "Usage")),
        format!(
            "{}: {}",
            t("已记录 Token", "Recorded tokens"),
            brief.usage.known_tokens
        ),
        format!(
            "{}: {}",
            t("用量缺失的记录", "Records without usage"),
            brief.usage.missing_entries
        ),
    ]);
    for entry in &brief.usage.entries {
        let tokens = entry
            .tokens
            .map(|value| value.to_string())
            .unwrap_or_else(|| t("未记录", "Not recorded").into());
        let estimate = if let Some(estimate) = &entry.estimate {
            format!(
                " · ≈ {} {}",
                estimate.currency,
                String::from(Number::from(estimate.amount).to_fixed(4)?)
            )
        } else {
            String::new()
        };
        paragraphs.push(format!(
            "{} · {}: {tokens}{estimate}",
            entry.stage, entry.model
        ));
    }
    paragraphs.push(format!("## {}", t("成果链接", "Outcomes")));
    for outcome in &brief.outcomes {
        paragraphs.push(format!(
            "[{}]({})\n\n{}",
            outcome.title,
            link(&outcome.href)?,
            code(&outcome.detail)
        ));
    }
    paragraphs.retain(|paragraph| !paragraph.is_empty());
    Ok(paragraphs.join("\n\n") + "\n")
}
