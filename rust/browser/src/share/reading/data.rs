use serde::Deserialize;
use serde_json::Value;

#[derive(Default, Deserialize)]
pub(crate) struct Reading {
    #[serde(default)]
    pub(super) conditions: Vec<String>,
    #[serde(default)]
    pub(super) tasks: Vec<Task>,
    #[serde(default)]
    pub(super) explanations: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Task {
    pub id: String,
    pub version: String,
    pub title: String,
    pub status: String,
    pub statement: Option<String>,
    pub lean_statement: Option<String>,
    pub reasoning: Option<String>,
    pub finding: Option<String>,
    pub premises: Vec<String>,
    pub dependencies: Vec<String>,
    pub conditions: Vec<Condition>,
    pub proof: Option<Proof>,
    pub source: Option<Source>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Condition {
    pub task_id: String,
    pub version: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Proof {
    pub receipt_ids: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct Source {
    pub file: String,
    pub code: String,
    pub commit: String,
    pub sha256: String,
}

#[derive(Deserialize)]
pub(super) struct Explanation {
    pub language: String,
    pub overview: String,
    pub axioms: Vec<String>,
    pub sections: Vec<Section>,
    pub metrics: Metrics,
}

#[derive(Deserialize)]
pub(super) struct Section {
    pub name: String,
    pub title: String,
    pub kind: String,
    pub statement: String,
    pub steps: Vec<Step>,
}

impl Section {
    pub fn title(&self) -> &str {
        if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Step {
    pub text: String,
    pub uses: Vec<Use>,
    pub lines: Vec<Lines>,
    pub reviews: Vec<String>,
    pub goals: Option<Goals>,
}

#[derive(Deserialize)]
pub(super) struct Use {
    pub name: String,
}

#[derive(Deserialize)]
pub(super) struct Lines {
    pub start: usize,
    pub end: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Goals {
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub after_count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Metrics {
    pub explained_lines: usize,
    pub proof_lines: usize,
}
