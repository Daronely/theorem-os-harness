//! Read frozen formalization artifacts and authenticate the evidence supplied by their authoring runtime.
mod archive_json;
pub use archive_json::read as with_archive_json;
mod compilation;
pub(crate) mod context;
pub use context::parse_entries as parse_statement_contexts;
pub mod elaboration;
mod fidelity;
mod plan;
pub mod reference;
pub mod report;
pub mod request;
mod retrieval;
mod reviewed;
pub mod role;
pub mod run;
pub mod seed;
mod semantic;
pub(crate) use fidelity::validate as validate_fidelity;
pub(crate) use semantic::candidate_text;
pub use semantic::review_input;
use serde_json::Value;
use std::path::Path;
type Result<T> = std::result::Result<T, String>;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| "formalization_evidence_invalid".into())
}

pub fn check_compilation(value: &Value) -> Result<()> {
    compilation::check(value).map(|_| ())
}
pub fn parse_text(raw: &str) -> Result<Value> {
    archive_json::read(raw, |value| parse(&value))
}
pub fn parse(value: &Value) -> Result<Value> {
    let root_schema = if value["schema"] == "theorem-os.formalization-evidence.v4" {
        "directEvidence"
    } else {
        "formalEvidence"
    };
    let evidence = crate::knowledge::schema::parse_root(root_schema, value)
        .ok_or("formalization_evidence_invalid")?;
    let exports = compilation::check(&evidence)?;
    reviewed::check(&evidence, &exports)?;
    reference::check(&evidence)?;
    Ok(evidence)
}
pub(crate) fn refinement(kind: &str, value: &Value) -> bool {
    let s = text(value);
    match kind {
        "relative-path" => {
            !s.is_empty()
                && !s.contains(['\\', '\0'])
                && !crate::terms::re!(r"^[A-Za-z]:").is_match(s)
                && s.split('/').all(|part| !matches!(part, "" | "." | ".."))
        }
        "request-accounting" => value["reportedRequests"]
            .as_f64()
            .zip(value["startedRequests"].as_f64())
            .zip(value["pendingRequests"].as_f64())
            .is_some_and(|((reported, started), pending)| {
                reported <= started && pending <= started - reported
            }),
        "absolute" => Path::new(s).is_absolute(),
        "resolved-path" => {
            s == "/"
                || (s.starts_with('/') && s[1..].split('/').all(|p| !matches!(p, "" | "." | "..")))
        }
        "package-file" => {
            s.starts_with(".lake/packages/")
                && !s.contains('\\')
                && s.split('/').all(|p| !matches!(p, "" | "." | ".."))
        }
        "full-type" => !crate::trim(s).is_empty() && !s.contains('⋯'),
        "library-file" => crate::catalog::module_file(s),
        "session" => {
            value["status"] != "submitted" || value["completionReason"] == "validated-output"
        }
        "plan" => plan::integrity(value),
        "original" | "plan-text" => {
            !crate::trim(s).is_empty()
                && (!s
                    .bytes()
                    .any(|b| matches!(b, 0..=8 | 11..=12 | 14..=31 | 127)))
                && (kind != "original" || s.len() <= 256 * 1024)
        }
        "lean-name" | "simple-name" => {
            (kind == "simple-name" || !s.starts_with("_root_."))
                && crate::terms::re!(
                    r"^[\p{L}_][\p{L}\p{M}\p{N}_'?!]*(?:\.[\p{L}_][\p{L}\p{M}\p{N}_'?!]*)*$"
                )
                .is_match(s)
        }
        "text" => !crate::trim(s).is_empty(),
        _ => semantic::refinement(kind, value),
    }
}
pub fn validate(value: &Value) -> Result<()> {
    parse(value).map(|_| ())
}

mod artifact;
pub use artifact::{
    publish_round, read as read_artifact, read_text as read_artifact_text, write as write_artifact,
};
