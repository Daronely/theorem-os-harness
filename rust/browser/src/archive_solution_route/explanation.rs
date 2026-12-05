use super::{Language, Process, Record, Run, action, edge, excerpt};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Walkthrough {
    record_id: String,
    run_id: String,
    proof_sha256: String,
    stages: Vec<Stage>,
    steps: Vec<Step>,
    goal: Localized,
    notation: Option<Localized>,
    strategy: Localized,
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
    claim: Localized,
    given: Localized,
    next: Localized,
    because: Localized,
    depends_on: Vec<String>,
    derivation: Vec<Derivation>,
    evidence: Evidence,
}

#[derive(Deserialize)]
struct Derivation {
    statement: Localized,
    reason: Localized,
}

#[derive(Deserialize)]
struct Evidence {
    source: StepSource,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepSource {
    name: String,
    line: usize,
    end_line: usize,
}

#[derive(Deserialize)]
struct Localized {
    zh: String,
    en: String,
}

impl Localized {
    fn text(&self, lang: Language) -> &str {
        lang.text(&self.zh, &self.en)
    }
}

pub(super) fn build(
    record: &Record,
    process: &Process,
    run: &Run,
    lang: Language,
) -> Option<Value> {
    let walkthrough = process.walkthrough.as_ref()?;
    let campaign = record.campaign.as_ref()?;
    if walkthrough.record_id != record.id
        || walkthrough.run_id != run.run_id
        || walkthrough.run_id != campaign.run_id
        || walkthrough.proof_sha256 != campaign.proof_sha256
    {
        return None;
    }
    let source = process.sources.get(&walkthrough.proof_sha256)?;
    let lines: Vec<_> = source.code.split('\n').collect();
    let check = run
        .checks
        .as_deref()
        .unwrap_or_default()
        .iter()
        .find(|check| {
            check.scope == "original"
                && check.status == "kernel_verified"
                && check.source_digest.as_deref() == Some(walkthrough.proof_sha256.as_str())
        });
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for step in &walkthrough.steps {
        let source = &step.evidence.source;
        let mut sections = vec![
            lang.section("已知", "Given", step.given.text(lang)),
            lang.section("推出", "Establishes", step.claim.text(lang)),
        ];
        for (index, line) in step.derivation.iter().enumerate() {
            let title = format!("{} {}", lang.text("推导", "Derivation"), index + 1);
            sections.push(json!({ "title": title, "text": line.statement.text(lang), "reason": line.reason.text(lang) }));
        }
        sections.extend([
            lang.section("接到下一步", "Connection to the next step", step.next.text(lang)),
            json!({ "title": lang.text("连起来看", "How these lines fit together"), "text": step.because.text(lang), "detail": true }),
            lang.code_section("对应源码", "Corresponding source", &excerpt(&lines, source.line, source.end_line)),
        ]);
        let mut node = json!({ "id": step.id, "kind": "derivation", "title": step.title.text(lang), "status": "recorded",
            "summary": step.claim.text(lang), "sections": sections, "source": {
                "name": source.name, "sha256": walkthrough.proof_sha256, "line": source.line, "endLine": source.end_line,
            } });
        if let Some(check) = check {
            node["action"] = action(
                lang.text("打开已检查源码", "Open the checked source"),
                json!({
                    "run": run.run_id, "node": "original", "step": format!("check:{}", check.id), "code": "source",
                    "sourceName": source.name, "sourceDigest": walkthrough.proof_sha256,
                    "sourceLine": source.line, "sourceEndLine": source.end_line,
                }),
            );
        }
        nodes.push(node);
        edges.extend(
            step.depends_on
                .iter()
                .map(|previous| edge(previous, &step.id, "dependency")),
        );
    }
    let mut overview = vec![lang.section("要证明什么", "Goal", walkthrough.goal.text(lang))];
    if let Some(notation) = &walkthrough.notation {
        overview.push(lang.section("符号", "Notation", notation.text(lang)));
    }
    overview.push(lang.section("证明思路", "Proof outline", walkthrough.strategy.text(lang)));
    let stages: Vec<_> = walkthrough.stages.iter().map(|stage| json!({
        "title": stage.title.text(lang), "summary": stage.summary.text(lang), "nodeIds": stage.step_ids,
    })).collect();
    let mut route = json!({ "schema": "theoremos.solution-route.v1", "id": format!("{}:explanation:{}", record.id, run.run_id),
        "title": lang.text("逐步证明讲解", "Step-by-step proof explanation"), "locale": lang.code(), "basis": "explanation",
        "nodes": nodes, "edges": edges, "overview": overview, "stages": stages });
    if let Some(first) = walkthrough.steps.first() {
        route["initial"] = first.id.as_str().into();
    }
    Some(route)
}
