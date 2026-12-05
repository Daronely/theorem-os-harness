use crate::archive_markup::{
    Snapshot, escape_html, external, icon_button, task_chart, text, timestamp,
};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use std::fmt::{self, Write};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    summary: String,
    en: Option<English>,
    updated_at: String,
    archive_url: String,
    campaign: Option<Campaign>,
    official: Option<Official>,
    local: Option<Local>,
    snapshot: Option<Snapshot>,
}

#[derive(Deserialize)]
struct English {
    summary: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Campaign {
    run_id: String,
    targets: Vec<String>,
    proof_commit: String,
    proof_sha256: String,
    kernel_receipt_ids: Vec<String>,
    comparator_exit_code: i32,
    review_status: Option<String>,
    attribution: String,
    attribution_en: Option<String>,
    evidence_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Official {
    submission_url: String,
    result_url: String,
    result_body: String,
    source_url: String,
    source_commit: String,
    #[serde(deserialize_with = "read_checksums")]
    checksums: Vec<(String, String)>,
}

fn read_checksums<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(String, String)>, D::Error> {
    // Preserve the published order of the archived files.
    struct Checksums;
    impl<'de> Visitor<'de> for Checksums {
        type Value = Vec<(String, String)>;

        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("file names and checksums")
        }

        fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
            let mut entries = Vec::new();
            while let Some(entry) = map.next_entry()? {
                entries.push(entry);
            }
            Ok(entries)
        }
    }
    deserializer.deserialize_map(Checksums)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Local {
    status: String,
    kernel_verified: bool,
    comparator: Option<String>,
    receipt: Option<String>,
    source_proof_commit: Option<String>,
    source_binding: SourceBinding,
    axioms: Vec<String>,
    production: Option<Production>,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum SourceBinding {
    Matches,
    Differs,
    Unrecorded,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Production {
    mode: String,
    human_direction: Option<String>,
    fresh_from_zero: Option<bool>,
}

fn render_accepted_targets(
    output: &mut String,
    record: &Record,
    campaign: &Campaign,
    english: bool,
) {
    let summary = if english {
        record.en.as_ref().map(|en| en.summary.as_str())
    } else {
        None
    };
    let count = campaign.targets.len();
    let target_note = if english {
        format!(
            "All {count} original targets below passed the Lean kernel checks and the original comparator together."
        )
    } else {
        format!("以下 {count} 个原题目标一并通过 Lean 内核检查和原题 comparator 验收。")
    };
    write!(
        output,
        r#"<section class="acceptance-mathematics" data-acceptance-mathematics data-accepted-proof="{proof_sha}">
    <h4>{title}</h4><p class="workflow-prose">{summary}</p>
    <div class="process-detail-actions"><button type="button" class="button" data-action="view-statement">{view_statement}</button><button type="button" class="button" data-tab="reading">{read_proof}</button></div>
    <p class="acceptance-target-note">{target_note}</p>
    <ol class="acceptance-targets">"#,
        proof_sha = escape_html(&campaign.proof_sha256),
        title = text(english, "原题与验收结论", "Original problem and accepted conclusions"),
        summary = escape_html(summary.unwrap_or(&record.summary)),
        view_statement = text(english, "查看完整原题", "View the complete problem"),
        read_proof = text(english, "阅读已验收证明", "Read the accepted proof"),
    )
    .unwrap();
    let passed = text(english, "原题验收通过", "Original-target acceptance passed");
    for target in &campaign.targets {
        let target = escape_html(target);
        write!(
            output,
            r#"<li data-accepted-target="{target}"><code>{target}</code><span>{passed}</span></li>"#
        )
        .unwrap();
    }
    output.push_str("</ol></section>");
}

fn render_campaign(record: &Record, campaign: &Campaign, english: bool, root: &str) -> String {
    let mut output = format!(
        r#"<div class="evidence-entry campaign-evidence"><h3>{}</h3><p>{}</p>"#,
        text(english, "本地独立验收", "Independent local acceptance"),
        text(
            english,
            "原题通过 Lean 内核检查和原题 comparator 验收。",
            "The original targets passed the Lean kernel checks and the original comparator.",
        )
    );
    render_accepted_targets(&mut output, record, campaign, english);
    let attribution = if english {
        campaign.attribution_en.as_deref()
    } else {
        None
    };
    write!(
        output,
        r#"<details class="acceptance-receipts" data-acceptance-receipts><summary>{receipts}</summary>
      <dl class="record-facts"><div><dt>Run ID</dt><dd class="mono">{run_id}</dd></div>
      <div><dt>Lean</dt><dd class="mono">kernel_verified</dd></div>
      <div><dt>Comparator</dt><dd class="mono">exit {exit_code} · evaluated_passed</dd></div>
      <div><dt>Review</dt><dd class="mono">{review}</dd></div>
      <div><dt>Proof commit</dt><dd class="mono">{proof_commit}</dd></div>
      <div><dt>SHA-256</dt><dd class="mono">{proof_sha}</dd></div>
      <div><dt>Lean receipts</dt><dd class="mono">{receipt_ids}</dd></div></dl>
      </details>{evidence_link}</div>
      <div class="evidence-entry"><h3>{production}</h3><p>{attribution}</p></div>"#,
        receipts = text(english, "完整核验凭据与版本", "Complete verification receipts and version"),
        run_id = escape_html(&campaign.run_id),
        exit_code = campaign.comparator_exit_code,
        review = escape_html(campaign.review_status.as_deref().unwrap_or(text(english, "未记录", "not recorded"))),
        proof_commit = escape_html(&campaign.proof_commit),
        proof_sha = escape_html(&campaign.proof_sha256),
        receipt_ids = campaign.kernel_receipt_ids.iter().map(|id| escape_html(id)).collect::<Vec<_>>().join("<br>"),
        evidence_link = external(&campaign.evidence_url, "verification.json", "button", root),
        production = text(english, "来源与人工参与", "Provenance and human involvement"),
        attribution = escape_html(attribution.unwrap_or(&campaign.attribution)),
    )
    .unwrap();
    output
}

fn render_snapshot(record: &Record, english: bool, root: &str) -> String {
    format!(
        r#"<div class="evidence-entry"><h3>{title}</h3><p>{updated}</p><p>{note}</p>{files}</div>
      <dl class="record-facts"><div><dt>Run ID</dt><dd class="mono">{run_id}</dd></div></dl>{tasks}"#,
        title = text(english, "研究快照", "Research snapshot"),
        updated = timestamp(&record.updated_at),
        note = text(
            english,
            "尚无官方验收通过记录。局部任务或引理检查不代表完整题目已解出。",
            "No official pass yet. Checks of individual tasks or lemmas do not mean the full statement is solved."
        ),
        files = external(
            &record.archive_url,
            text(english, "查看快照与 manifest", "Snapshot and manifest"),
            "inline-link",
            root
        ),
        run_id = escape_html(
            record
                .snapshot
                .as_ref()
                .map_or("", |snapshot| &snapshot.run_id)
        ),
        tasks = task_chart(record.snapshot.as_ref(), english),
    )
}

fn render_local(output: &mut String, local: &Local, english: bool, root: &str) {
    let unrecorded = text(english, "未记录", "not recorded");
    write!(
        output,
        r#"<div class="evidence-entry"><h3>{title}</h3><p class="mono">{status}<br>kernel_verified: {kernel_verified}<br>comparator: {comparator}</p>"#,
        title = text(english, "归档本地验证记录", "Archived local verification"),
        status = escape_html(&local.status),
        kernel_verified = local.kernel_verified,
        comparator = escape_html(local.comparator.as_deref().unwrap_or(unrecorded)),
    )
    .unwrap();
    if let Some(receipt) = local
        .receipt
        .as_deref()
        .filter(|receipt| !receipt.is_empty())
    {
        write!(
            output,
            r#"<p class="mono">receipt: {}</p>"#,
            escape_html(receipt)
        )
        .unwrap();
    }
    let axioms = local.axioms.join(", ");
    let axioms = if axioms.is_empty() {
        unrecorded
    } else {
        &axioms
    };
    write!(output, "<p>Axioms: {}</p>", escape_html(axioms)).unwrap();
    if let Some(commit) = local
        .source_proof_commit
        .as_deref()
        .filter(|commit| !commit.is_empty())
    {
        write!(
            output,
            r#"<p class="mono">proof commit: {}</p>"#,
            escape_html(commit)
        )
        .unwrap();
    }
    match local.source_binding {
        SourceBinding::Matches => write!(
            output,
            "<p>{}</p>",
            text(english, "与归档文件的源码哈希一致", "Source hashes match the archived files"),
        ),
        SourceBinding::Differs => write!(
            output,
            r#"<p class="binding-note">{}</p>"#,
            text(
                english,
                "此记录的源码哈希与当前归档不同。官方验收以官方结果链接为准。",
                "The source hashes of this record differ from the current archive. The official result link is authoritative.",
            ),
        ),
        SourceBinding::Unrecorded => write!(
            output,
            "<p>{}</p>",
            text(english, "未记录源码哈希绑定", "No source hash binding recorded"),
        ),
    }
    .unwrap();
    output.push_str(&external(
        &local.url,
        "verification.json",
        "inline-link",
        root,
    ));
    output.push_str("</div>");
}

fn render_production(output: &mut String, production: &Production, english: bool) {
    write!(
        output,
        r#"<details class="production-note"><summary>{}</summary><p><span class="note-label">Production</span>{}</p>"#,
        text(english, "来源与人工参与", "Provenance and human involvement"),
        escape_html(&production.mode),
    )
    .unwrap();
    if production.fresh_from_zero == Some(false) {
        write!(
            output,
            "<p>{}</p>",
            text(
                english,
                "此结果包含已保存候选的恢复或续跑。",
                "This result includes resuming or continuing from saved candidates."
            )
        )
        .unwrap();
    }
    if let Some(direction) = production
        .human_direction
        .as_deref()
        .filter(|direction| !direction.is_empty())
    {
        write!(
            output,
            r#"<p><span class="note-label">Human direction</span>{}</p>"#,
            escape_html(direction)
        )
        .unwrap();
    }
    output.push_str("</details>");
}

fn render_official(record: &Record, official: &Official, english: bool, root: &str) -> String {
    let mut output = format!(
        r#"<div class="evidence-entry"><h3>{title}</h3><p>{updated}</p>{official_link}
    <pre class="evidence-body">{body}</pre></div>"#,
        title = text(english, "Lean-Eval 官方验收", "Lean-Eval official result"),
        updated = timestamp(&record.updated_at),
        official_link = external(
            &official.result_url,
            text(english, "查看官方结果", "View official result"),
            "inline-link official-result-link",
            root
        ),
        body = escape_html(&official.result_body),
    );
    if let Some(local) = &record.local {
        render_local(&mut output, local, english, root);
    }
    write!(
        output,
        r#"<div class="evidence-entry"><h3>{title}</h3><p class="mono">{commit}</p>{source}{discussion}</div>"#,
        title = text(english, "原始提交来源", "Original submission"),
        commit = escape_html(&official.source_commit),
        source = external(&official.source_url, text(english, "原始提交", "Original commit"), "inline-link", root),
        discussion = external(&official.submission_url, text(english, "提交讨论", "Submission discussion"), "inline-link", root),
    )
    .unwrap();
    if let Some(production) = record
        .local
        .as_ref()
        .and_then(|local| local.production.as_ref())
    {
        render_production(&mut output, production, english);
    }
    write!(
        output,
        r#"<div class="detail-section"><div class="section-title"><h3>{}</h3><span>SHA-256</span></div><dl class="checksum-list">"#,
        text(english, "归档文件校验", "Archived file checksums"),
    )
    .unwrap();
    for (file, digest) in &official.checksums {
        let label = if english {
            format!("Copy the {file} checksum")
        } else {
            format!("复制 {file} 校验值")
        };
        let value = (!digest.is_empty()).then_some(digest.as_str());
        write!(
            output,
            "<dt>{}{}</dt><dd>{}</dd>",
            escape_html(file),
            icon_button("copy-hash", &label, "copy", value),
            escape_html(digest),
        )
        .unwrap();
    }
    output.push_str("</dl></div>");
    output
}

#[wasm_bindgen]
pub fn render_archive_evidence(
    record_json: &str,
    english: bool,
    root: &str,
) -> Result<String, JsValue> {
    let record: Record =
        serde_json::from_str(record_json).map_err(|error| JsValue::from_str(&error.to_string()))?;
    Ok(if let Some(campaign) = &record.campaign {
        render_campaign(&record, campaign, english, root)
    } else if let Some(official) = &record.official {
        render_official(&record, official, english, root)
    } else {
        render_snapshot(&record, english, root)
    })
}
