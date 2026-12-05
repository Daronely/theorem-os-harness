use crate::archive_markup::{escape_html, text};
use serde::{Deserialize, Serialize};
use std::{fmt::Write, sync::LazyLock};
use wasm_bindgen::prelude::*;

#[derive(Deserialize, Serialize)]
struct Localized {
    zh: String,
    en: String,
}

impl Localized {
    fn label(&self, english: bool) -> String {
        escape_html(if english { &self.en } else { &self.zh })
    }
}

#[derive(Deserialize, Serialize)]
struct Target {
    name: String,
    meaning: Localized,
}

#[derive(Deserialize, Serialize)]
struct Outline {
    text: Localized,
    declarations: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Overview {
    record_id: String,
    run_id: String,
    challenge_sha: String,
    proof_sha: String,
    title: Localized,
    setup: Localized,
    assumptions: Vec<Localized>,
    notation: Vec<Localized>,
    targets: Vec<Target>,
    relationship: Localized,
    outline: Vec<Outline>,
}

pub(crate) struct Proof<'a> {
    pub(crate) record_id: &'a str,
    pub(crate) run_id: &'a str,
    pub(crate) proof_sha: &'a str,
    pub(crate) challenge_shas: Vec<&'a str>,
    pub(crate) targets: &'a [String],
    pub(crate) declarations: Vec<&'a str>,
}

static OVERVIEWS: LazyLock<Vec<Overview>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../data/proof-source-mathematics.json"))
        .expect("Valid embedded source mathematics notes")
});

fn match_overview(proof: &Proof<'_>) -> Option<&'static Overview> {
    OVERVIEWS.iter().find(|item| {
        item.record_id == proof.record_id
            && item.run_id == proof.run_id
            && item.proof_sha == proof.proof_sha
            && proof.challenge_shas.contains(&item.challenge_sha.as_str())
            && item
                .targets
                .iter()
                .map(|target| &target.name)
                .eq(proof.targets)
    })
}

pub(crate) fn overview_json(proof: &Proof<'_>) -> Result<Option<String>, JsValue> {
    match_overview(proof)
        .map(serde_json::to_string)
        .transpose()
        .map_err(|error| JsValue::from_str(&error.to_string()))
}

pub(crate) fn render(proof: &Proof<'_>, english: bool) -> String {
    let Some(overview) = match_overview(proof) else {
        return String::new();
    };
    let (targets, helpers): (Vec<_>, Vec<_>) = proof
        .declarations
        .iter()
        .copied()
        .partition(|name| proof.targets.iter().any(|target| target == name));
    let jump = |name: &str, title: &str| {
        let suffix = format!(".{name}");
        let find = |names: &[&str]| {
            names
                .iter()
                .position(|candidate| *candidate == name || candidate.ends_with(&suffix))
        };
        let anchor = find(&targets)
            .map(|index| format!("proof-source-target-{}", index + 1))
            .or_else(|| find(&helpers).map(|index| format!("proof-source-helper-{}", index + 1)));
        let title = escape_html(title);
        match anchor {
            Some(anchor) => {
                format!(r#"<button type="button" data-global-scroll="{anchor}">{title} ↗</button>"#)
            }
            None => format!("<code>{title}</code>"),
        }
    };
    let t = |zh, en| text(english, zh, en);
    let label = |value: &Localized| value.label(english);
    let prose = |value: &Localized| format!(r#"<p class="workflow-prose">{}</p>"#, label(value));
    let mut target_markup = String::new();
    for target in &overview.targets {
        let title = target.name.rsplit('.').next().unwrap_or(&target.name);
        write!(
            target_markup,
            r#"<li data-proof-math-target="{}">{}{}</li>"#,
            escape_html(&target.name),
            prose(&target.meaning),
            jump(&target.name, title),
        )
        .unwrap();
    }
    let mut outline = String::new();
    for step in &overview.outline {
        let links: Vec<_> = step
            .declarations
            .iter()
            .map(|name| jump(name, name))
            .collect();
        write!(
            outline,
            r#"<li>{}<div class="proof-walkthrough-links">{}</div></li>"#,
            prose(&step.text),
            links.join(" "),
        )
        .unwrap();
    }
    format!(
        r#"<section class="workflow-section proof-source-mathematics" data-proof-source-mathematics="{id}">
          <h4>{title}</h4><p class="workflow-prose" data-proof-math-setup>{setup}</p>
          <details class="proof-reading-intro" data-proof-math-details><summary>{details}</summary>
            <h5>{assumptions_title}</h5>{assumptions}<h5>{notation_title}</h5>{notation}
            <h5>{targets_title}</h5>{relationship}<ol>{target_markup}</ol>
            <h5>{outline_title}</h5><ol>{outline}</ol><p class="process-code-meta">{note}</p>
          </details>
        </section>"#,
        id = escape_html(&overview.record_id),
        title = label(&overview.title),
        setup = label(&overview.setup),
        details = t(
            "完整假设、目标与证明思路",
            "Full assumptions, targets and proof outline"
        ),
        assumptions_title = t("完整假设", "Full assumptions"),
        assumptions = overview.assumptions.iter().map(prose).collect::<String>(),
        notation_title = t("观测与符号", "Objects and notation"),
        notation = overview.notation.iter().map(prose).collect::<String>(),
        targets_title = t("目标及其关系", "Targets and their relationship"),
        relationship = prose(&overview.relationship),
        outline_title = t("核心证明思路", "Core proof outline"),
        note = t(
            "以上为当前已验收源码的数学说明；逐步 Lean 证明与引用见下方。",
            "These notes explain the currently accepted source. The Lean proofs and their references follow below.",
        ),
    )
}
