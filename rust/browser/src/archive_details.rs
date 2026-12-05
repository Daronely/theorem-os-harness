use crate::{
    archive_directory::Status,
    archive_markup::{
        Snapshot, escape_html, external, icon, icon_button, number, task_chart, text, timestamp,
    },
};
use serde::Deserialize;
use std::fmt::Write;
use wasm_bindgen::prelude::*;
use web_sys::UrlSearchParams;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    summary: String,
    model: String,
    status: Status,
    updated_at: String,
    archive_url: String,
    excerpt: String,
    sources: Vec<SourceCount>,
    campaign: Option<Campaign>,
    process_summary: Option<ProcessSummary>,
    official: Option<Official>,
    local: Option<Local>,
    snapshot: Option<Snapshot>,
}

#[derive(Deserialize)]
struct SourceCount {
    lines: u32,
}

#[derive(Deserialize)]
struct Campaign {
    targets: Vec<String>,
}

#[derive(Deserialize)]
struct ProcessSummary {
    runs: u32,
    tasks: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Official {
    statement_revision: u32,
    source_commit: String,
    source_url: String,
    result_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Local {
    status: String,
    source_binding: String,
}

fn fact(label: &str, value: &str, class: &str) -> String {
    format!(r#"<div><dt>{label}</dt><dd class="{class}">{value}</dd></div>"#)
}

#[wasm_bindgen]
pub fn render_archive_overview(json: &str, english: bool, root: &str) -> Result<String, JsValue> {
    let record: Overview =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let t = |zh, en| text(english, zh, en);
    let verified = record.status.verified();
    let mut output = format!(
        r#"<p class="detail-summary">{}</p>"#,
        escape_html(&record.summary)
    );
    if record.campaign.is_some() || record.process_summary.is_some() {
        output.push_str(r#"<div class="overview-primary-actions">"#);
        if record.campaign.is_some() {
            write!(
                output,
                r#"<button type="button" class="button button-primary" data-tab="reading">{}{}</button>"#,
                icon("book-open"),
                t("阅读证明讲解", "Read proof explanation"),
            )
            .unwrap();
        }
        if record.process_summary.is_some() {
            write!(
                output,
                r#"<button type="button" class="button" data-tab="process">{}{}</button>"#,
                icon("git-branch"),
                t("路线与轨迹", "Routes &amp; trajectory"),
            )
            .unwrap();
        }
        output.push_str("</div>");
    }
    if !verified {
        write!(
            output,
            r#"<div class="draft-note">{}<span>{}</span></div>"#,
            icon("info"),
            t(
                "尚未官方验收。快照可能包含 sorry、失败方案或未检查的修改。",
                "Not yet officially accepted. The snapshot may contain sorry, failed attempts or unchecked edits.",
            ),
        )
        .unwrap();
    }
    output.push_str(r#"<dl class="record-facts">"#);
    output.push_str(&fact(
        t("原始归属", "Attribution"),
        &escape_html(&record.model),
        "",
    ));
    let date_label = if record.status == Status::OfficialAccepted {
        t("官方验收", "Accepted")
    } else if record.campaign.is_some() {
        t("本地验收", "Local acceptance")
    } else {
        t("快照记录", "Snapshot")
    };
    output.push_str(&fact(date_label, &timestamp(&record.updated_at), "mono"));
    if let Some(campaign) = record.campaign {
        let targets: Vec<_> = campaign
            .targets
            .iter()
            .map(|target| escape_html(target))
            .collect();
        output.push_str(&fact(
            t("原题目标", "Original targets"),
            &targets.join("<br>"),
            "mono",
        ));
    }
    if let Some(ProcessSummary { runs, tasks }) = record.process_summary {
        let label = match (english, runs) {
            (true, 0) => "Proof structure and steps".to_owned(),
            (false, 0) => "证明结构与步骤".to_owned(),
            (true, _) => format!("{runs} recorded runs · {tasks} tasks"),
            (false, _) => format!("{runs} 次记录运行 · {tasks} 项任务"),
        };
        let action = format!(r#"<button class="process-open" data-tab="process">{label}</button>"#);
        output.push_str(&fact(t("解题过程", "Research process"), &action, ""));
    }
    if let Some(official) = &record.official {
        output.push_str(&fact(
            t("题目版本", "Revision"),
            &format!("Statement revision {}", official.statement_revision),
            "",
        ));
        let commit: String = official.source_commit.chars().take(12).collect();
        let url = external(&official.source_url, &commit, "inline-link mono", root);
        output.push_str(&fact(t("原始提交", "Original commit"), &url, ""));
    }
    if let Some(snapshot) = &record.snapshot {
        output.push_str(&fact(
            t("快照阶段", "Snapshot phase"),
            &escape_html(&snapshot.phase),
            "mono",
        ));
        let (turns, workers) = (snapshot.turns, snapshot.workers);
        let research = if english {
            let unit = if workers == 1 { "worker" } else { "workers" };
            format!("{turns} turns · {workers} {unit}")
        } else {
            format!("{turns} 轮 · {workers} 个 worker")
        };
        output.push_str(&fact(t("研究记录", "Research record"), &research, ""));
    }
    let lines = number(record.sources.iter().map(|source| source.lines).sum());
    let files = record.sources.len();
    let counts = if english {
        let unit = if files == 1 { "file" } else { "files" };
        format!("{files} {unit} · {lines} lines")
    } else {
        format!("{files} 个文件 · {lines} 行")
    };
    output.push_str(&fact(t("Lean 源码", "Lean source"), &counts, ""));
    if let Some(local) = record.local {
        let binding = match local.source_binding.as_str() {
            "matches" => t(
                "与归档文件的源码哈希一致",
                "Source hashes match the archived files",
            ),
            "differs" => t(
                "检查投影与归档文件的哈希不同",
                "The checked projection differs from the archived files",
            ),
            _ => t("未记录源码哈希绑定", "No source hash binding recorded"),
        };
        let state = format!(
            r#"{}<span class="subfact">{binding}</span>"#,
            escape_html(&local.status)
        );
        output.push_str(&fact(t("本地记录", "Local record"), &state, ""));
    }
    output.push_str("</dl>");
    output.push_str(&task_chart(record.snapshot.as_ref(), english));
    let excerpt_title = if verified {
        t("目标声明 / 证明节选", "Target statement / proof excerpt")
    } else {
        t("原题声明节选", "Statement excerpt")
    };
    write!(
        output,
        r#"<div class="detail-section"><div class="section-title"><h3>{excerpt_title}</h3><span>Lean</span></div><pre class="declaration-preview">{}</pre></div><div class="detail-links">"#,
        escape_html(&record.excerpt),
    )
    .unwrap();
    if let Some(official) = record.official {
        output.push_str(&external(
            &official.result_url,
            t("官方验收", "Official result"),
            "button",
            root,
        ));
    }
    output.push_str(&external(
        &record.archive_url,
        t("原始档案", "Archive files"),
        "button",
        root,
    ));
    output.push_str("</div>");
    Ok(output)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Inspector {
    id: String,
    title: String,
    subtitle: String,
    area: String,
    status: Status,
    campaign: Option<serde::de::IgnoredAny>,
    process_summary: Option<serde::de::IgnoredAny>,
}

#[wasm_bindgen]
pub fn render_archive_inspector(
    json: &str,
    title: &str,
    tab: &str,
    theorem_return: &str,
    workbench_root: &str,
    panel: &str,
    english: bool,
) -> Result<String, JsValue> {
    let t = |zh, en| text(english, zh, en);
    if json.is_empty() {
        return Ok(format!(
            r#"<div class="inspector-empty">{}<span>{}</span></div>"#,
            icon("files"),
            t("没有可显示的记录", "No records to show"),
        ));
    }
    let record: Inspector =
        serde_json::from_str(json).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let list_icon = icon("list-start");
    let back = if theorem_return.is_empty() {
        format!(
            r#"<button type="button" class="back-to-results" data-action="back-list">{list_icon}{}</button>"#,
            t("返回题目列表", "Back to results"),
        )
    } else {
        format!(
            r#"<a class="back-to-results" data-theorem-directory-return href="{}">{list_icon}{}</a>"#,
            escape_html(theorem_return),
            t("返回定理目录", "Back to theorems"),
        )
    };
    let actions = format!(
        "{}{}",
        icon_button(
            "copy-link",
            t("复制题目链接", "Copy link to this proof"),
            "link-2",
            None
        ),
        icon_button(
            "download-record",
            t("下载此题档案 JSON", "Download this record as JSON"),
            "download",
            None
        ),
    );
    let subtitle = if record.campaign.is_some() {
        if title == record.title {
            ""
        } else {
            &record.title
        }
    } else {
        &record.subtitle
    };
    let subtitle = if subtitle.is_empty() {
        String::new()
    } else {
        format!(
            r#"<p class="detail-subtitle">{}</p>"#,
            escape_html(subtitle)
        )
    };
    let (badge, status_icon) = if record.status.verified() {
        ("accepted", "circle-check")
    } else {
        ("progress", "flask-conical")
    };
    let campaign = record.campaign.is_some();
    let provider = if campaign { "OpenAI Math" } else { "Lean-Eval" };
    let mut tabs = String::new();
    for (view, label, available) in [
        ("reading", t("阅读证明", "Read proof"), campaign),
        ("overview", t("概览", "Overview"), true),
        ("source", t("Lean 源码", "Lean source"), true),
        ("evidence", t("验证证据", "Evidence"), true),
        (
            "process",
            t("路线与轨迹", "Routes and trajectory"),
            record.process_summary.is_some(),
        ),
    ] {
        if !available {
            continue;
        }
        let selected = view == tab;
        let tab_index = if selected { 0 } else { -1 };
        write!(
            tabs,
            r#"<button type="button" role="tab" id="tab-{view}" aria-controls="detail-panel" aria-selected="{selected}" tabindex="{tab_index}" data-tab="{view}">{label}</button>"#,
        )
        .unwrap();
    }
    let (study_url, study_label) = if matches!(workbench_root, "../" | "../../") {
        let params = UrlSearchParams::new()?;
        params.set("fromClassic", &record.id);
        params.set("lang", t("zh", "en"));
        (
            format!("{workbench_root}?{}", params.to_string()),
            t("准备自己的研究", "Prepare my own research"),
        )
    } else {
        (
            "index.html#start".to_owned(),
            t("申请内测", "Request access"),
        )
    };
    let tab = escape_html(tab);
    Ok(format!(
        r#"<div class="detail-topline"><span class="detail-topline-label">{files}{details}</span>{back}<div class="detail-actions">{actions}</div></div>
        <h2 class="detail-title">{title}</h2>{subtitle}<p class="detail-id">{id}</p>
        <div class="detail-statusline"><span class="status-badge {badge}">{status_icon}{status}</span><span>{provider} · {area}</span></div>
        <div class="detail-tabs" role="tablist" aria-label="{tabs_label}">{tabs}</div>
        <div class="detail-panel" id="detail-panel" role="tabpanel" tabindex="0" aria-labelledby="tab-{tab}">{panel}</div>
        <div class="archive-access"><p>{prompt}</p><div class="archive-access-actions"><a class="inline-link" data-archive-study href="{study_url}">{study_label}{arrow}</a>{back}</div></div>"#,
        files = icon("files"),
        details = t("档案详情", "Record details"),
        title = escape_html(title),
        id = escape_html(&record.id),
        status_icon = icon(status_icon),
        status = record.status.label(english),
        area = escape_html(&record.area),
        tabs_label = t("档案详情视图", "Record detail views"),
        prompt = t(
            "想用 TheoremOS 研究自己的题目？",
            "Have a problem to research with TheoremOS?"
        ),
        study_url = escape_html(&study_url),
        arrow = icon("arrow-up-right"),
    ))
}
