//! Send plan and result notices after the corresponding run record is saved.
use super::{App, Sessions, proof_explanations};
use serde_json::Value;

pub(super) fn send(app: &App, owner: &str, run: &Value, plan: bool) {
    if !plan
        && (!proof_explanations::reviewed(run)
            || !(run["status"] == "completed"
                || (run["status"] == "error" && run["phase"] != "interrupted")))
    {
        return;
    }
    let Some((url, from, email)) = app.sessions.lock().unwrap().proof_mail(&app.data, owner) else {
        return;
    };
    let id = run["id"].as_str().unwrap_or_default();
    let mut link = app.public.join("/").expect("public workbench URL");
    link.query_pairs_mut().append_pair("run", id);
    let title = run["title"]
        .as_str()
        .unwrap_or("TheoremOS")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let title: String = title.chars().take(80).collect();
    let (label, zh, en) = if plan {
        (
            "研究计划等你批准",
            "研究计划已经拟好。等待确认不计入证明预算。返回工作台批准后继续研究。",
            "The plan is ready. Waiting pauses the proof budget. Return to the workbench to approve and continue.",
        )
    } else {
        outcome(run)
    };
    let meaning = if !plan && !run["formalization"].is_null() {
        "\nLean 验收不能替代对自然语言原意的核对。\nLean verification does not replace checking the original statement.\n"
    } else {
        ""
    };
    let subject = format!("TheoremOS · {label}：{title}");
    let text = format!(
        "{title}\n\n{zh}\n{en}\n{meaning}\n{link}\n\n可在账号菜单关闭研究邮件。\nYou can turn off these notifications in the account menu."
    );
    if Sessions::send_proof_mail(&url, &from, &email, &subject, text).is_err() {
        app.sessions.lock().unwrap().proof_mail_failed();
        eprintln!("[proof_notification_failed] {id}");
    }
}

fn outcome(run: &Value) -> (&'static str, &'static str, &'static str) {
    match (
        run["status"].as_str(),
        run["result"]["status"].as_str(),
        run["failure"]["kind"].as_str(),
    ) {
        (Some("error"), _, _) => (
            "运行出错",
            "运行环境或模型会话发生错误。",
            "The run stopped with an error.",
        ),
        (_, Some("evaluated_passed"), _) => (
            "已通过验收",
            "证明通过独立 Lean 验收。",
            "The proof passed independent Lean verification.",
        ),
        (_, Some("evaluated_failed" | "evaluated_rejected"), _) => (
            "未通过验收",
            "候选证明未通过独立 Lean 验收。",
            "The candidate proof did not pass independent Lean verification.",
        ),
        (_, _, Some("timeout")) => (
            "解题时间用完",
            "已检查的成果保存在运行报告中。",
            "The run reached its time limit. Checked results are in the report.",
        ),
        (_, _, Some("budget")) => (
            "用量到达上限",
            "已检查的成果保存在运行报告中。",
            "The run reached its usage limit. Checked results are in the report.",
        ),
        _ => (
            "已结束",
            "本次研究没有得到通过验收的完整证明。",
            "The run ended without an accepted proof.",
        ),
    }
}
