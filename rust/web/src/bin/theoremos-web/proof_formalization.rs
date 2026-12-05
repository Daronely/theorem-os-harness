//! Bind a proof submission to its confirmed formalization evidence.
use super::{
    ReadError,
    formalization_binding::{INVALID, checked},
    formalization_reads::{self, required},
    identity::record,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;
use theoremos_library::lean_task::environment_digest;

#[derive(Deserialize)]
pub(super) struct Selection {
    id: String,
    source: String,
    environment: String,
}

pub(super) fn freeze(root: &Path, owner: &str, selection: Selection) -> Result<Value, ReadError> {
    if !formalization_reads::id(&selection.id) {
        return Err(ReadError::Http(404, "形式化任务不存在或不属于当前会话。"));
    }
    let directory = root
        .join("owners")
        .join(owner)
        .join("formalizations")
        .join(&selection.id);
    let saved = required(&directory, owner, &selection.id)?;
    let evidence = confirmed_evidence(&directory, &saved)?;
    if evidence["request"]["environment"] != selection.environment
        || evidence["candidate"]["source"] != selection.source
    {
        return Err(ReadError::Http(
            409,
            "Lean 原题或环境已改变，请重新形式化确认，或作为普通 Lean 题目创建。",
        ));
    }
    Ok(binding(&saved, evidence))
}

pub(super) fn confirmed_evidence(directory: &Path, saved: &Value) -> Result<Value, ReadError> {
    if saved["formalization"]["status"] != "confirmed" {
        return Err(ReadError::Http(409, "请先确认原题与 Lean 声明的对应关系。"));
    }
    let raw = record(&directory.join("evidence.json"))
        .map_err(|_| INVALID)?
        .ok_or(INVALID)?;
    let evidence = checked(&raw, saved)?;
    let environment = evidence["request"]["environment"].as_str().ok_or(INVALID)?;
    if environment_digest(environment)
        .is_none_or(|digest| evidence["request"]["environmentDigest"] != digest)
    {
        return Err(ReadError::Http(
            409,
            "这份形式化来自旧版 Lean 环境，可以查看，但不能用于新的证明，请重新形式化。",
        ));
    }
    Ok(evidence)
}

pub(super) fn binding(saved: &Value, evidence: Value) -> Value {
    let item = &saved["formalization"];
    let mut provenance = json!({
        "id": item["id"],
        "evidenceSha256": saved["evidenceSha256"],
        "original": item["original"],
        "confirmation": item["confirmation"].as_str().unwrap_or("manual"),
    });
    if let Some(confirmed_at) = item.get("confirmedAt") {
        provenance["confirmedAt"] = confirmed_at.clone();
    }
    json!({"evidence": evidence, "provenance": provenance})
}
