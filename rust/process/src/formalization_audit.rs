//! Contract and writer handoff for one independent semantic review of an already compiled statement.
mod isolation;

use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use theoremos_lean::configuration::{canonical, canonical_json};
use theoremos_lean::image::hash;
use theoremos_retrieval::single_text;

const ASPECTS: [&str; 6] = [
    "domains",
    "assumptions",
    "conclusions",
    "definitions",
    "quantifierScope",
    "instanceCoherence",
];
fn fields(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn text(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.encode_utf16().count() <= 32_000
            && !s
                .trim_matches(theoremos_lean::declarations::whitespace)
                .is_empty()
    })
}
fn error(code: &str) -> Error {
    Error::from_reason(code.to_owned())
}

fn freeze_text(path: &Path, text: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o400)
        .open(path)
        .map_err(|e| error(&e.to_string()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|e| error(&e.to_string()))?;
    Ok(())
}

fn freeze_json(path: &Path, value: &Value) -> Result<String> {
    let mut serialized = canonical_json(value);
    let digest = hash(&serialized);
    serialized.push('\n');
    freeze_text(path, &serialized)?;
    Ok(digest)
}

struct FrozenInput {
    input: String,
    instructions: String,
    schema: String,
}
impl FrozenInput {
    fn files(&self) -> [(&str, &str); 3] {
        [
            ("INPUT.json", &self.input),
            ("ROLE.md", &self.instructions),
            ("OUTPUT.schema.json", &self.schema),
        ]
    }
}

#[napi]
pub struct FormalizationAudit {
    original: String,
    source: String,
    types: Vec<String>,
    authors: Vec<String>,
    frozen: Option<FrozenInput>,
}
#[napi]
impl FormalizationAudit {
    #[napi(constructor)]
    pub fn new(original: String, source: String, types: Vec<String>, authors: Vec<String>) -> Self {
        Self {
            original,
            source,
            types,
            authors,
            frozen: None,
        }
    }

    #[napi]
    pub fn bind_thread(&self, id: String) -> Result<()> {
        if self.authors.contains(&id) {
            return Err(error("formalization_audit_generation_thread_reused"));
        }
        Ok(())
    }

    #[napi]
    pub fn review(&self, review: Value) -> Result<Value> {
        let invalid = || error("formalization_audit_review_invalid");
        if !fields(&review, &["verdict", "summary", "checks", "issues"])
            || !text(&review["summary"])
            || !matches!(
                review["verdict"].as_str(),
                Some("approved" | "changes_requested" | "unknown")
            )
            || !fields(&review["checks"], &ASPECTS)
            || !ASPECTS.iter().all(|k| review["checks"][k].is_boolean())
        {
            return Err(invalid());
        }
        let issues = review["issues"]
            .as_array()
            .filter(|items| items.len() <= 256)
            .ok_or_else(invalid)?;
        if issues.iter().any(|issue| {
            !fields(
                issue,
                &["aspect", "originalFragment", "leanFragment", "explanation"],
            ) || !issue["aspect"]
                .as_str()
                .is_some_and(|v| ASPECTS.contains(&v))
                || !["originalFragment", "leanFragment", "explanation"]
                    .iter()
                    .all(|k| text(&issue[k]))
        }) {
            return Err(invalid());
        }
        if review["verdict"] == "approved"
            && (!issues.is_empty() || ASPECTS.iter().any(|k| review["checks"][k] != true))
        {
            return Err(error("formalization_audit_approval_invalid"));
        }
        if review["verdict"] == "changes_requested" && issues.is_empty() {
            return Err(error("formalization_audit_changes_without_issue"));
        }
        for issue in issues {
            if !self
                .original
                .contains(issue["originalFragment"].as_str().unwrap())
            {
                return Err(error("formalization_audit_original_fragment_not_found"));
            }
            let fragment = issue["leanFragment"].as_str().unwrap();
            if !self.source.contains(fragment) && !self.types.iter().any(|ty| ty.contains(fragment))
            {
                return Err(error("formalization_audit_lean_fragment_not_found"));
            }
        }
        Ok(review)
    }

    #[napi]
    pub fn freeze(
        &mut self,
        workspace: String,
        input: String,
        instructions: String,
        schema: String,
    ) -> Result<()> {
        let frozen = FrozenInput {
            input,
            instructions,
            schema,
        };
        for (name, text) in frozen.files() {
            let file = Path::new(&workspace).join(name);
            canonical(&file).map_err(Error::from_reason)?;
            freeze_text(&file, text)?;
        }
        self.frozen = Some(frozen);
        Ok(())
    }

    /// Build the reviewer turn from only its frozen inputs, using the same handoff channel that completion will read.
    #[napi]
    pub fn turn(&self, file_handoff: bool, view: Option<String>) -> Result<String> {
        let FrozenInput { input, schema, .. } = self
            .frozen
            .as_ref()
            .ok_or_else(|| error("formalization_audit_input_missing"))?;
        const FILE: &str = "/workspace/AUDIT-REVIEW.json";
        let submission = if file_handoff {
            format!("Write only the final review JSON to {FILE} matching OUTPUT.schema.json.")
        } else {
            "Return only the final review JSON matching the native output schema.".to_owned()
        };
        let mut message = if let Some(view) = view {
            let mut lower = submission.clone();
            lower[0..1].make_ascii_lowercase();
            format!(
                "Perform the independent audit using the complete original, source and actual types in the reading view below and the developer protocol. Resolve shared references as observations; query only specific unresolved expanded meanings in INPUT.json. Once all six checks are settled, {lower}\nBEGIN AUDIT READING VIEW\n{view}\nEND AUDIT READING VIEW\nBEGIN OUTPUT.schema.json\n{schema}\nEND OUTPUT.schema.json"
            )
        } else if input.len() + schema.len() <= 128 * 1024 {
            format!(
                "Perform the independent audit using the complete frozen input and schema below. Follow the developer protocol; do not reread these files. {submission}\nBEGIN INPUT.json\n{input}\nEND INPUT.json\nBEGIN OUTPUT.schema.json\n{schema}\nEND OUTPUT.schema.json"
            )
        } else {
            format!(
                "Perform the independent audit using INPUT.json and OUTPUT.schema.json. The complete protocol is in the developer instructions; ROLE.md is its frozen copy. {submission}"
            )
        };
        if file_handoff {
            message.push_str(&format!("\nSubmit through {FILE}. Do not write OUTPUT.json. The final stdout response is not the audit handoff."));
        }
        Ok(message)
    }

    #[napi]
    pub fn completion(
        &self,
        status: String,
        turn_id: Option<String>,
        diagnostic: Option<String>,
    ) -> Result<()> {
        if !matches!(status.as_str(), "completed" | "submitted")
            || turn_id.as_deref().unwrap_or("").is_empty()
        {
            let detail = diagnostic
                .filter(|v| !v.is_empty())
                .map(|v| format!(":{v}"))
                .unwrap_or_default();
            return Err(error(&format!(
                "formalization_audit_session_incomplete:{status}{detail}"
            )));
        }
        Ok(())
    }
    #[napi]
    pub fn publish(&self, directory: String, result: Value) -> Result<String> {
        let file = Path::new(&directory).join("result.json");
        canonical(&file).map_err(Error::from_reason)?;
        freeze_json(&file, &result)
    }

    /// The caller has closed the isolated writer. Recheck its frozen inputs before reading either submission channel.
    #[napi]
    pub fn accept(
        &self,
        workspace: String,
        file_handoff: bool,
        turn_id: String,
        response: Option<Value>,
    ) -> Result<Value> {
        let workspace = Path::new(&workspace);
        let frozen = self
            .frozen
            .as_ref()
            .ok_or_else(|| error("formalization_audit_input_missing"))?;
        for (name, expected) in frozen.files() {
            let file = workspace.join(name);
            canonical(&file).map_err(Error::from_reason)?;
            let current = single_text(&file, u64::MAX).map_err(Error::from_reason)?;
            if expected != current {
                return Err(error("formalization_audit_contract_changed"));
            }
        }
        let raw = if file_handoff {
            let file = workspace.join("AUDIT-REVIEW.json");
            canonical(&file).map_err(Error::from_reason)?;
            single_text(&file, 4_000_000).map_err(Error::from_reason)?
        } else {
            response
                .filter(|r| r["turnId"] == turn_id)
                .and_then(|r| r["text"].as_str().map(str::to_owned))
                .ok_or_else(|| error("formalization_audit_final_response_missing"))?
        };
        let review = self.review(
            serde_json::from_str(&raw).map_err(|_| error("formalization_audit_review_invalid"))?,
        )?;
        freeze_json(&workspace.join("OUTPUT.json"), &review)?;
        Ok(review)
    }

    /// Check the exact completed run before reusing its reviewer response without opening a model session.
    #[napi]
    pub fn recover(&self, directory: String, expected: Value) -> Result<Value> {
        let load = |name: &str, limit: u64| -> Result<Value> {
            let file = Path::new(&directory).join(name);
            canonical(&file).map_err(Error::from_reason)?;
            let text = single_text(&file, limit).map_err(Error::from_reason)?;
            serde_json::from_str(&text).map_err(|_| error("formalization_audit_checkpoint_changed"))
        };
        let result = load("result.json", 4_000_000)?;
        let state = load("state.json", 8_000_000)?;
        if state["status"] != "completed"
            || ["configurationDigest", "buildDigest"]
                .iter()
                .any(|k| state[k] != expected[k])
            || ["model", "effort"].iter().any(|k| result[k] != expected[k])
        {
            return Err(error("formalization_audit_checkpoint_changed"));
        }
        if state["resultSha256"] != hash(canonical_json(&result)) {
            return Err(error("formalization_audit_checkpoint_changed"));
        }
        Ok(result)
    }
}
