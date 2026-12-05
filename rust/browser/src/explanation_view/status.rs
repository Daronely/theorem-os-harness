use super::{Context, count, encode, list, string, value};
use js_sys::Date;
use serde_json::Value;
use wasm_bindgen::prelude::*;
use web_sys::Element;

#[derive(Default)]
pub(super) struct Status {
    data: Option<(String, Value, Value, String)>,
    elapsed: Option<Element>,
}

impl Status {
    pub(super) fn draw(
        &mut self,
        cx: &Context,
        host: &Element,
        view: &JsValue,
    ) -> Result<(), JsValue> {
        let overview = value(view, "overview");
        let generation = encode(&value(&overview, "generation"))?;
        let source = value(view, "explanation");
        let explanation = if source.is_undefined() {
            Value::Null
        } else {
            encode(&source)?
        };
        let error = value(view, "documentError").as_string().unwrap_or_default();
        let target = value(view, "target").as_string().unwrap_or_default();
        let key = (target, explanation, generation, error);
        if self.data.as_ref() != Some(&key) {
            let usage_open = host
                .query_selector(".explain-progress-actions details[open]")?
                .is_some();
            let old_action = cx
                .dom
                .active_element()
                .filter(|active| host.contains(Some(active)))
                .and_then(|active| active.get_attribute("data-action"));
            host.set_text_content(None);
            self.elapsed = draw_status(cx, host, &key.1, &key.2, &key.3, &overview, &key.0)?;
            if usage_open
                && let Some(details) = host.query_selector(".explain-progress-actions details")?
            {
                details.set_attribute("open", "")?;
            }
            if let Some(action @ ("cancel" | "generate")) = old_action.as_deref()
                && let Some(button) = host.query_selector(&format!("[data-action={action}]"))?
            {
                use wasm_bindgen::JsCast;
                button.unchecked_ref::<web_sys::HtmlElement>().focus()?;
            }
            self.data = Some(key);
        }
        if let (Some(elapsed), Some((_, explanation, _, _))) = (&self.elapsed, &self.data) {
            let now = value(view, "now").as_f64().unwrap_or_else(Date::now);
            let started = Date::parse(string(&explanation["createdAt"]));
            let text = duration(now - started);
            if elapsed.text_content().as_deref() != Some(&text) {
                elapsed.set_text_content(Some(&text));
            }
        }
        Ok(())
    }
}

fn duration(millis: f64) -> String {
    if !millis.is_finite() {
        return "--:--".into();
    }
    let seconds = (millis.max(0.0) / 1000.0) as u64;
    let rest = format!("{:02}:{:02}", seconds / 60 % 60, seconds % 60);
    if seconds >= 3600 {
        format!("{:02}:{rest}", seconds / 3600)
    } else {
        rest
    }
}

fn hours(cx: &Context, seconds: usize) -> String {
    match seconds {
        0 => cx.t("不限", &[]),
        3600.. => cx.t("约 {0} 小时", &[&format!("{:.1}", seconds as f64 / 3600.0)]),
        _ => cx.t(
            "约 {0} 分钟",
            &[&(seconds as f64 / 60.0).round().max(1.0).to_string()],
        ),
    }
}

fn spinner(cx: &Context, parent: &Element) -> Result<(), JsValue> {
    cx.add(parent, "span", "spinner")?
        .set_attribute("aria-hidden", "true")
}

fn unavailable(reason: &str) -> &'static str {
    match reason {
        "sample" => "示例运行只读，不能生成讲解。",
        "not_accepted" => "只有通过独立验收的运行可以生成讲解。",
        "provider" => "证明讲解目前只支持 Sub2API 模型服务。",
        "model" => "证明讲解目前只支持 deepseek-flash 模型。",
        _ => "当前服务不提供证明讲解。",
    }
}

fn failure_reason(reason: &str) -> &'static str {
    match reason {
        "informalization_rounds_exhausted" => {
            "审核多轮仍未通过，已停止。可以重新生成；同一份证明换一次写作也可能通过。"
        }
        "informalization_role_retries_exhausted" => "模型请求反复失败，自动重试已停止。",
        "explanation_token_limit" | "informalization_token_limit" => "Token 用量达到上限，已停止。",
        "informalization_time_limit" | "explanation_timeout" => "生成时间达到上限，已停止。",
        "explanation_usage_unavailable" => "模型服务没有返回 Token 用量，无法控制上限，已停止。",
        "explanation_interrupted" => "服务重启，生成被中断，请重新生成。",
        "explanation_evidence_mismatch" => "生成结果与这次运行的证明不一致，没有保存。",
        "explanation_evidence_invalid" => "生成结果没有通过完整性检查，没有保存。",
        "informalization_proof_does_not_compile" => "讲解环境中证明没有通过编译。",
        "informalization_proof_incomplete" => "证明依赖 sorry，无法讲解。",
        "informalization_proof_assumes_axiom" => "证明中声明了 axiom，无法讲解。",
        "explanation_runtime_unavailable" => "讲解运行环境不可用，请稍后重试。",
        "explanation_container_failed"
        | "explanation_worker_exited"
        | "explanation_worker_no_result" => "讲解运行环境异常退出，请稍后重试。",
        "explanation_gateway_unavailable" => "无法连接模型服务，请稍后重试。",
        "explanation_provider_unsupported" => unavailable("provider"),
        "explanation_input_too_large" => "证明太大，无法生成讲解。",
        "explanation_output_too_large" => "讲解结果太大，没有保存。",
        "explanation_queue_full" => "讲解队列已满，可稍后重新生成。",
        "explanation_quota_exhausted" => "讲解额度已用完，可在额度恢复后重新生成。",
        "explanation_key_required" => "缺少可用的 API Key，请补充后生成讲解。",
        "explanation_statement_unreviewed" => "原题含义审核尚未通过，暂未生成讲解。",
        "explanation_service_unavailable" => unavailable("runtime"),
        "explanation_account_unavailable" => "当前账户不可用，暂未生成讲解。",
        _ => "生成失败，可以重新生成。",
    }
}

fn draw_status(
    cx: &Context,
    host: &Element,
    explanation: &Value,
    generation: &Value,
    error: &str,
    overview: &JsValue,
    target: &str,
) -> Result<Option<Element>, JsValue> {
    let status = string(&explanation["status"]);
    if status == "approved" {
        if error.is_empty() {
            let text = cx.add(host, "p", "explain-state")?;
            text.set_attribute("role", "status")?;
            spinner(cx, &text)?;
            cx.label(&text, &cx.t("正在读取讲解…", &[]))?;
        } else {
            let text = cx.add(host, "div", "inline-error")?;
            text.set_attribute("role", "alert")?;
            text.set_text_content(Some(error));
        }
        return Ok(None);
    }
    if matches!(status, "queued" | "running") {
        return progress(cx, host, explanation, status == "queued").map(Some);
    }
    let card = cx.add(host, "div", "explain-card")?;
    if !explanation.is_null() {
        stopped(cx, &card, explanation, status)?;
    }
    if let Some(reason) = generation["reason"].as_str() {
        let empty = cx.add(&card, "div", "empty-state compact")?;
        cx.icon(&empty, "book-open")?;
        cx.add(&empty, "p", "")?
            .set_text_content(Some(&cx.t(unavailable(reason), &[])));
        return Ok(None);
    }
    if explanation.is_null() {
        cx.add(&card, "h2", "")?
            .set_text_content(Some(&cx.t("还没有这份讲解", &[])));
        cx.add(&card, "p", "")?.set_text_content(Some(&cx.t(
            "模型从 Lean 证明出发写出自然语言证明：每个声明一节，每一步注明它对应的 Lean 行与用到的引理，再由独立的审核模型逐步对照 Lean 检查。", &[],
        )));
    }
    let targets = encode(&value(overview, "targets"))?;
    let declarations = list(&targets)
        .iter()
        .find(|item| item["name"] == target)
        .map_or(1, |item| count(&item["declarations"]))
        .max(1);
    let reference = &generation["reference"];
    let scale = declarations as f64 / count(&reference["declarations"]).max(1) as f64;
    let estimate = |metric: &str, limit: &str| {
        let number = (count(&reference[metric]) as f64 * scale).round() as usize;
        let limit = count(&generation[limit]);
        if limit == 0 {
            number
        } else {
            number.min(limit)
        }
    };
    cx.add(&card, "p", "explain-estimate")?
        .set_text_content(Some(&cx.t(
            "预计{0}，约 {1} Token。",
            &[
                &hours(cx, estimate("seconds", "maxRunSeconds")),
                &cx.tokens(estimate("tokens", "maxTotalTokens")),
            ],
        )));
    let button = cx.action(&card, "button button-primary", "generate")?;
    let (name, label) = if explanation.is_null() {
        ("play", "{0}生成讲解")
    } else {
        ("rotate-ccw", "{0}重新生成")
    };
    cx.icon(&button, name)?;
    cx.label(&button, &cx.t(label, &[""]))?;
    Ok(None)
}

fn stopped(cx: &Context, card: &Element, explanation: &Value, status: &str) -> Result<(), JsValue> {
    let cancelled = status == "cancelled";
    let reason = string(&explanation["reason"]);
    let banner = cx.add(
        card,
        "div",
        if cancelled {
            "result-banner warning"
        } else {
            "result-banner failed"
        },
    )?;
    cx.icon(&banner, if cancelled { "square" } else { "circle-alert" })?;
    let body = cx.add(&banner, "div", "")?;
    let heading = if reason == "explanation_statement_unreviewed" {
        "暂未生成讲解"
    } else {
        match status {
            "cancelled" => "已停止生成",
            "exhausted" => "讲解没有完成",
            _ => "生成失败",
        }
    };
    cx.add(&body, "h2", "")?
        .set_text_content(Some(&cx.t(heading, &[])));
    let message = if cancelled && reason.is_empty() {
        "已用的 Token 不会退回。"
    } else {
        failure_reason(reason)
    };
    cx.add(&body, "p", "")?
        .set_text_content(Some(&cx.t(message, &[])));
    let failures = count(&explanation["progress"]["modelRequestFailures"]);
    if failures > 0 {
        cx.add(&body, "p", "")?
            .set_text_content(Some(&cx.t("模型请求失败 {0} 次", &[&failures.to_string()])));
    }
    Ok(())
}

fn progress(
    cx: &Context,
    host: &Element,
    explanation: &Value,
    queued: bool,
) -> Result<Element, JsValue> {
    let progress = &explanation["progress"];
    let phase = progress["phase"]
        .as_str()
        .unwrap_or(if queued { "queued" } else { "preparing" });
    let (title, detail) = match phase {
        "waiting_review" => (
            "等待原题含义审核",
            Some("原题含义审核通过后会自动安排讲解。"),
        ),
        "queued" => ("排队等待生成", None),
        "extracting" => ("正在提取证明结构", None),
        "writing" => ("正在撰写讲解", None),
        "auditing" => (
            "正在逐步审核",
            Some("审核模型正在逐步对照讲解和 Lean 证明。"),
        ),
        "revising" => ("按审核意见修改", None),
        "retrying" => (
            "模型调用失败，正在重试",
            Some("正在重新连接模型服务。可以稍后回来看结果。"),
        ),
        "finishing" => ("正在整理讲解", None),
        _ => ("正在准备 Lean 环境", None),
    };
    let card = cx.add(host, "div", "explain-card explain-progress")?;
    let heading = cx.add(&card, "div", "explain-progress-heading")?;
    heading.set_attribute("role", "status")?;
    let icon = cx.add(&heading, "span", "explain-progress-icon")?;
    icon.set_attribute("aria-hidden", "true")?;
    if phase == "retrying" {
        cx.icon(&icon, "rotate-ccw")?;
    } else if queued {
        cx.icon(&icon, "clock-3")?;
    } else {
        spinner(cx, &icon)?;
    }
    let text = cx.add(&heading, "div", "")?;
    cx.add(&text, "h2", "")?
        .set_text_content(Some(&cx.t(title, &[])));
    cx.add(&text, "p", "")?.set_text_content(Some(&cx.t(
        detail.unwrap_or("生成在服务器上进行，可以关闭页面，稍后回来查看。"),
        &[],
    )));
    let batches = count(&progress["batches"]);
    if batches > 0 {
        let approved = count(&progress["approvedBatches"]);
        let group = cx.add(&card, "div", "explain-batch-progress")?;
        let caption = cx.add(&group, "div", "")?;
        let label = cx.add(&caption, "label", "")?;
        label.set_attribute("for", "explain-batches")?;
        label.set_text_content(Some(&cx.t("已通过批次", &[])));
        cx.add(&caption, "span", "mono")?
            .set_text_content(Some(&format!("{approved} / {batches}")));
        let bar = cx.add(&group, "progress", "")?;
        bar.set_attribute("id", "explain-batches")?;
        bar.set_attribute("value", &approved.to_string())?;
        bar.set_attribute("max", &batches.to_string())?;
    }
    let facts = cx.add(&card, "dl", "facts explain-facts explain-progress-facts")?;
    let elapsed = cx.fact(&facts, "已用时间", "", true, false)?;
    if let Some(ahead) = explanation["queue"]["ahead"].as_u64() {
        cx.fact(
            &facts,
            "排队位置",
            &cx.t("前面 {0} 份", &[&ahead.to_string()]),
            false,
            false,
        )?;
    }
    if let Some(round) = progress["round"].as_u64() {
        cx.fact(
            &facts,
            "审核轮次",
            &cx.t("第 {0} 轮", &[&round.to_string()]),
            false,
            false,
        )?;
    }
    let failures = count(&progress["modelRequestFailures"]);
    if failures > 0 {
        cx.fact(
            &facts,
            "模型请求失败次数",
            &failures.to_string(),
            true,
            false,
        )?;
    }
    let actions = cx.add(&card, "div", "explain-progress-actions")?;
    let usage = cx.add(&actions, "details", "explain-disclosure")?;
    cx.add(&usage, "summary", "")?
        .set_text_content(Some(&cx.t("用量与上限", &[])));
    let usage_facts = cx.add(&usage, "dl", "facts explain-facts")?;
    let max = count(&explanation["maxTotalTokens"]);
    let max = if max == 0 {
        cx.t("不限", &[])
    } else {
        cx.tokens(max)
    };
    cx.fact(
        &usage_facts,
        "Token 用量",
        &format!("{} / {max}", cx.tokens(count(&progress["tokens"]))),
        true,
        false,
    )?;
    cx.fact(
        &usage_facts,
        "时间上限",
        &hours(cx, count(&explanation["maxRunSeconds"])),
        false,
        false,
    )?;
    let cancel = cx.action(&actions, "button button-danger", "cancel")?;
    cx.icon(&cancel, "square")?;
    cx.label(&cancel, &cx.t("{0}停止生成", &[""]))?;
    Ok(elapsed)
}
