use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_library::informalization;
#[napi]
pub fn prepare_informalization(directory: String, input: Value) -> Result<Value> {
    informalization::prepare(directory.as_ref(), &input).map_err(Error::from_reason)
}
#[napi]
pub fn read_informalization(directory: String) -> Result<Value> {
    informalization::read(directory.as_ref()).map_err(Error::from_reason)
}
#[napi(object)]
pub struct ExplanationUnit {
    pub name: String,
    pub bytes: u32,
}
#[napi]
pub fn informalization_batches(
    units: Vec<ExplanationUnit>,
    max_units: u32,
    max_bytes: u32,
) -> Value {
    let units = units
        .into_iter()
        .map(|u| (u.name, u.bytes as usize))
        .collect::<Vec<_>>();
    informalization::roles::batches(&units, max_units as usize, max_bytes as usize)
}
#[napi]
pub fn informalization_audit_approved(audit: Value) -> bool {
    informalization::roles::approved(&audit)
}

#[napi]
pub fn informalization_audit_rejections(input: Value, output: Value) -> Vec<String> {
    informalization::roles::audit_rejections(&input, &output)
}

#[napi]
pub fn render_informalization(input: Value) -> Result<String> {
    informalization::markdown::render(&input).map_err(Error::from_reason)
}

#[napi]
pub fn verify_informalization_evidence(value: Value) -> Result<Value> {
    let (evidence, markdown) =
        informalization::evidence::verify(&value).map_err(Error::from_reason)?;
    Ok(serde_json::json!({ "evidence": evidence, "markdown": markdown }))
}

#[napi]
pub fn informalization_document(
    evidence: Value,
    proof: String,
    formalization: Option<Value>,
) -> Result<Value> {
    let file = evidence["sources"]
        .as_array()
        .and_then(|files| files.last())
        .and_then(|root| root["file"].as_str())
        .ok_or_else(|| Error::from_reason("informalization_request_invalid"))?;
    informalization::report::document(
        &evidence,
        &serde_json::json!({"text":proof,"file":file}),
        formalization.as_ref(),
    )
    .map_err(Error::from_reason)
}
