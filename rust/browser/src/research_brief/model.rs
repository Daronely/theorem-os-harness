use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Brief {
    pub generated_at: String,
    pub title: String,
    pub statement: String,
    pub lean_statement: String,
    pub source_digest: String,
    pub environment: String,
    pub environment_digest: Option<String>,
    pub formalization: Option<Formalization>,
    pub attempts: Vec<Attempt>,
    pub selected_run_id: String,
    pub run_href: String,
    pub accepted: bool,
    pub status: String,
    pub tasks: Vec<Task>,
    pub routes: Vec<Route>,
    pub decisions: Vec<Decision>,
    pub acceptance: Acceptance,
    pub outcomes: Vec<Outcome>,
    pub usage: Usage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Formalization {
    pub confirmation: Option<String>,
    pub review_mode: Option<String>,
    pub evidence_digest: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Attempt {
    pub title: String,
    pub status: String,
    pub accepted: bool,
    pub created_at: String,
    pub href: String,
    pub failure: Option<String>,
    pub source_digest: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    pub id: String,
    pub version: String,
    pub title: String,
    pub kind: String,
    pub objective: String,
    pub statement: Option<String>,
    pub derivation: Option<String>,
    pub depends_on: Vec<String>,
    pub premises: Vec<String>,
    pub status: String,
    pub proof_status: String,
    pub finding: Option<String>,
    pub feedback: Option<String>,
    pub commit: Option<String>,
    pub checks: Vec<Check>,
    pub href: String,
}

#[derive(Deserialize)]
pub(super) struct Check {
    pub id: String,
    pub passed: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Route {
    pub id: String,
    pub prerequisites: Vec<String>,
    pub closing_task_id: String,
    pub target_task_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Decision {
    pub kind: Option<String>,
    pub text: String,
    pub delivery: String,
    pub decision: String,
    pub reason: Option<String>,
    pub evidence_refs: Vec<String>,
    pub execution: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct Acceptance {
    pub status: String,
    pub checks: Vec<AcceptanceCheck>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AcceptanceCheck {
    pub id: String,
    pub task_id: String,
    pub version: String,
    pub passed: bool,
}

#[derive(Deserialize)]
pub(super) struct Outcome {
    pub title: String,
    pub href: String,
    pub detail: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Usage {
    pub known_tokens: f64,
    pub missing_entries: u32,
    pub entries: Vec<Entry>,
}

#[derive(Deserialize)]
pub(super) struct Entry {
    pub stage: String,
    pub model: String,
    pub tokens: Option<f64>,
    pub estimate: Option<Estimate>,
}

#[derive(Deserialize)]
pub(super) struct Estimate {
    pub currency: String,
    pub amount: f64,
}
