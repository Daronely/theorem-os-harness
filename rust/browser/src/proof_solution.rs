mod route;
mod source;
mod walkthrough;

use crate::{
    archive_markup::{escape_html, text},
    archive_roadmap::task_label,
    generated_proof_explanation, proof_source_mathematics,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::HashMap;
use wasm_bindgen::prelude::*;
use web_sys::UrlSearchParams;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    #[serde(default)]
    summary: String,
    en: Option<English>,
    campaign: Option<Campaign>,
    sources: Vec<SourceIdentity>,
}

#[derive(Deserialize)]
struct English {
    summary: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Campaign {
    run_id: String,
    proof_sha256: String,
    targets: Vec<String>,
}

#[derive(Deserialize)]
struct SourceIdentity {
    name: String,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Process<'a> {
    runs: Vec<Run>,
    #[serde(borrow)]
    sources: Option<HashMap<String, CheckedSource<'a>>>,
    walkthrough: Option<Walkthrough>,
    source_route: Option<source::SourceRoute>,
}

#[derive(Deserialize)]
struct CheckedSource<'a> {
    sha256: &'a str,
    code: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    run_id: String,
    #[serde(default)]
    tasks: Vec<Value>,
    result_status: Option<String>,
    checks: Option<Vec<Check>>,
    deliveries: Option<Vec<Delivery>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    id: String,
    scope: String,
    status: String,
    task_id: Option<String>,
    source_digest: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Delivery {
    id: String,
    kind: String,
    task_id: Option<String>,
}

struct AcceptedProof<'a> {
    campaign: &'a Campaign,
    run: &'a Run,
    source: &'a CheckedSource<'a>,
    original: &'a Check,
}

fn accepted_proof<'a>(record: &'a Record, process: &'a Process<'a>) -> Option<AcceptedProof<'a>> {
    let campaign = record.campaign.as_ref()?;
    let run = process.runs.iter().find(|run| {
        run.run_id == campaign.run_id && run.result_status.as_deref() == Some("evaluated_passed")
    })?;
    let source = process.sources.as_ref()?.get(&campaign.proof_sha256)?;
    let original = run.checks.as_ref()?.iter().find(|check| {
        check.scope == "original"
            && check.status == "kernel_verified"
            && check.source_digest.as_deref() == Some(&campaign.proof_sha256)
    })?;
    if source.sha256 != campaign.proof_sha256
        || !record
            .sources
            .iter()
            .any(|file| file.name == "Submission.lean" && file.sha256 == campaign.proof_sha256)
    {
        return None;
    }
    Some(AcceptedProof {
        campaign,
        run,
        source,
        original,
    })
}

#[derive(Deserialize)]
struct Localized {
    zh: String,
    en: String,
}

impl Localized {
    fn get(&self, english: bool) -> &str {
        if english { &self.en } else { &self.zh }
    }

    fn html(&self, english: bool) -> String {
        escape_html(self.get(english))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Walkthrough {
    record_id: String,
    run_id: String,
    proof_sha256: String,
    title: Localized,
    strategy: Localized,
    goal: Localized,
    notation: Option<Localized>,
    stages: Vec<Stage>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stage {
    title: Localized,
    summary: Localized,
    step_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Step {
    id: String,
    title: Localized,
    given: Localized,
    claim: Localized,
    because: Localized,
    depends_on: Vec<String>,
    derivation: Vec<Derivation>,
    figure: Option<String>,
    figure_html: Option<Localized>,
    next: Localized,
    evidence: Evidence,
}

#[derive(Deserialize)]
struct Derivation {
    statement: Localized,
    reason: Localized,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Evidence {
    theorems: Vec<String>,
    source: Excerpt,
    #[serde(default)]
    task_ids: Vec<String>,
    #[serde(default)]
    delivery_ids: Vec<String>,
    #[serde(default)]
    check_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Excerpt {
    name: String,
    line: usize,
    end_line: usize,
}

fn anchor(id: &str) -> String {
    format!("proof-derivation-{}", escape_html(id))
}

fn number(index: usize) -> String {
    format!("{:02}", index + 1)
}

fn focused_href(research_href: &str, anchor: &str) -> Result<String, JsValue> {
    // The caller escapes the returned HTML attribute, after URL parameter encoding.
    crate::proof_reading_location::focused_problem_href(research_href, anchor)
}

fn json<T: DeserializeOwned>(input: &str) -> Result<T, JsValue> {
    serde_json::from_str(input).map_err(|error| JsValue::from_str(&error.to_string()))
}

fn decode<'a, T: Deserialize<'a>>(data: &'a Value) -> Result<T, JsValue> {
    T::deserialize(data).map_err(|error| error.to_string().into())
}

fn mathematics_identity<'a>(
    record: &'a Record,
    process: &'a Process<'a>,
    proof: &AcceptedProof<'a>,
) -> proof_source_mathematics::Proof<'a> {
    proof_source_mathematics::Proof {
        record_id: &record.id,
        run_id: &proof.run.run_id,
        proof_sha: proof.source.sha256,
        challenge_shas: record
            .sources
            .iter()
            .filter(|source| source.name == "Challenge.lean")
            .map(|source| source.sha256.as_str())
            .collect(),
        targets: &proof.campaign.targets,
        declarations: process
            .source_route
            .as_ref()
            .map(|route| route.names(proof.source.sha256))
            .unwrap_or_default(),
    }
}

fn research_href(record: &Record, workbench: &str) -> Result<String, JsValue> {
    if workbench.is_empty() {
        return Ok(String::new());
    }
    let Some(original) = record
        .sources
        .iter()
        .find(|source| source.name == "Challenge.lean")
    else {
        return Ok(String::new());
    };
    let params = UrlSearchParams::new()?;
    params.set("archiveProblem", &record.id);
    params.set("archiveSource", &original.sha256);
    Ok(format!("{workbench}?{}", String::from(params.to_string())))
}

#[wasm_bindgen]
pub fn source_mathematics(record: &str, process: &str) -> Result<Option<String>, JsValue> {
    let record: Record = json(record)?;
    let value = json(process)?;
    let process: Process<'_> = decode(&value)?;
    let Some(proof) = accepted_proof(&record, &process) else {
        return Ok(None);
    };
    proof_source_mathematics::overview_json(&mathematics_identity(&record, &process, &proof))
}

#[wasm_bindgen]
pub fn render_proof_solution(
    record_json: &str,
    process_json: &str,
    english: bool,
    workbench: &str,
) -> Result<String, JsValue> {
    render(
        &json(record_json)?,
        &json(process_json)?,
        english,
        workbench,
    )
}

pub(crate) fn render(
    record_data: &Value,
    process_data: &Value,
    english: bool,
    workbench: &str,
) -> Result<String, JsValue> {
    let record: Record = decode(record_data)?;
    let process: Process<'_> = decode(process_data)?;
    let links = format!(
        r#"<div class="process-detail-actions"><button type="button" class="button" data-tab="source">{}</button><button type="button" class="button" data-tab="evidence">{}</button><button type="button" class="button" data-tab="process">{}</button></div>"#,
        text(english, "完整 Lean 证明", "Complete Lean proof"),
        text(english, "验收记录", "Acceptance records"),
        text(english, "历史轮次与路线图", "Recorded runs and route maps"),
    );
    let Some(proof) = accepted_proof(&record, &process) else {
        let message = text(
            english,
            "此题暂未提供可绑定到接受证明的阅读内容。",
            "Reading content bound to the accepted proof is not available for this problem.",
        );
        return Ok(format!(r#"<p role="status">{message}</p>{links}"#));
    };
    let research_href = research_href(&record, workbench)?;
    let start_research = if research_href.is_empty() {
        String::new()
    } else {
        format!(
            r#"<a class="button proof-research-start" data-proof-start-research href="{}">{}</a>"#,
            escape_html(&research_href),
            text(english, "以此题开始研究", "Research this problem"),
        )
    };
    let curated = process.walkthrough.as_ref().filter(|walkthrough| {
        walkthrough.record_id == record.id
            && walkthrough.run_id == proof.run.run_id
            && walkthrough.proof_sha256 == proof.campaign.proof_sha256
            && !walkthrough.steps.is_empty()
    });
    let generated_html =
        generated_proof_explanation::render_selected(record_data, process_data, english)?;
    let (mode, body) = if !generated_html.is_empty() {
        ("derivation", generated_html)
    } else if let Some(walkthrough) = curated {
        let task_labels = proof
            .run
            .tasks
            .iter()
            .filter_map(|task| Some((task["id"].as_str()?.to_owned(), task_label(task, english))))
            .collect();
        (
            "derivation",
            walkthrough::render(walkthrough, &proof, &task_labels, english, &research_href)?,
        )
    } else {
        let mathematics_html = proof_source_mathematics::render(
            &mathematics_identity(&record, &process, &proof),
            english,
        );
        (
            "source",
            source::render(&process, &proof, english, &research_href, &mathematics_html)?,
        )
    };
    let summary = if english {
        record
            .en
            .as_ref()
            .map_or(&record.summary, |text| &text.summary)
    } else {
        &record.summary
    };
    Ok(format!(
        r#"<article class="archive-process" data-proof-solution="{record_id}" data-proof-solution-run="{run_id}" data-proof-solution-sha="{digest}" data-proof-solution-mode="{mode}">
    <section class="workflow-section proof-solution-summary"><div class="proof-solution-summary-heading"><h4>{summary_label}</h4>{start_research}</div><p class="workflow-prose" data-proof-solution-summary>{summary}</p></section>
    {body}
    <section class="workflow-section" id="global-review"><h4>{review_label}</h4><p class="workflow-prose">{review}</p>{links}</section>
  </article>"#,
        record_id = escape_html(&record.id),
        run_id = escape_html(&proof.run.run_id),
        digest = escape_html(proof.source.sha256),
        summary_label = text(english, "问题与结论", "Problem and result"),
        summary = escape_html(summary),
        review_label = text(english, "证明与验收", "Proof and acceptance"),
        review = text(
            english,
            "以上内容对应当前归档的本地验收通过证明。",
            "This reading corresponds to the locally accepted proof in this archive."
        ),
    ))
}

#[wasm_bindgen]
pub fn render_proof_route(
    walkthrough_json: &str,
    english: bool,
    expanded: bool,
) -> Result<String, JsValue> {
    let walkthrough: Walkthrough = json(walkthrough_json)?;
    Ok(route::render(&walkthrough, english, expanded))
}
