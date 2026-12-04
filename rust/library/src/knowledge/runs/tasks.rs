use super::*;
use crate::{catalog::digest, knowledge::archive::locate};
pub(super) fn candidate(
    reader: &mut Reader,
    state: &Value,
    record: &Value,
    file: &Path,
    state_digest: &str,
    builder: &mut Builder,
) -> Result<()> {
    let task = &record["task"];
    let proof = record.get("integratedCheck").unwrap_or(&record["proof"]);
    let version = task_version(task);
    let references = proof.get("references");
    let verification = &proof["verification"];
    let receipts = arr(&verification["results"]);
    if proof["taskDigest"] != version
        || truthy(&state["environmentDigest"])
            && references.is_some_and(|v| v["environmentDigest"] != state["environmentDigest"])
    {
        return Err(error("proof_stale"));
    }
    if !truthy(&proof["passed"]) {
        return Err(error("proof_failed"));
    }
    if verification["status"] != "kernel_verified"
        || !truthy(&verification["targetCommit"])
        || receipts.is_empty()
        || receipts.iter().any(|r| {
            r["status"] != "kernel_verified"
                || r["targetCommit"] != verification["targetCommit"]
                || !truthy(&r["receiptId"])
        })
    {
        return Err(error("proof_unverified"));
    }
    if !arr(&proof["conditions"]).is_empty() {
        return Err(error("proof_conditional"));
    }
    if !oid(&proof["commit"])
        || !oid(&verification["targetCommit"])
        || !proof["sourceDigest"].as_str().is_some_and(digest)
    {
        return Err(error("proof_identity_invalid"));
    }
    let problem = &state["problem"];
    let path = task["proofPath"]
        .as_str()
        .filter(|s| !s.is_empty() && allowed(s))
        .ok_or_else(|| error("forbidden_source"))?;
    if !strings(&problem["ownedFiles"])?.contains(&path) {
        return Err(error("forbidden_source"));
    }
    let lemma = task["kind"] == "lemma";
    let name = task["theoremName"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error("target_missing"))?;
    if lemma
        && task["type"]
            .as_str()
            .is_none_or(|v| crate::trim(v).is_empty())
    {
        return Err(error("target_missing"));
    }
    if receipts.len() != 1
        || receipts.iter().any(|r| {
            r["proofPath"] != path
                || r["theoremName"] != name
                || r["statementHash"] != version
                || r["leanStatementHash"] != version
                || r["claim"] != "statement"
                || truthy(&r["cleanupError"])
        })
    {
        return Err(error("receipt_mismatch"));
    }
    let target = if lemma {
        None
    } else {
        Some(
            arr(&problem["targets"])
                .iter()
                .find(|t| t["theoremName"] == name && t["proofPath"] == path)
                .ok_or_else(|| error("target_mismatch"))?,
        )
    };
    let files = reader.files(state, proof, path, None)?;
    let source = files[path].as_str().unwrap();
    let location = locate(source, name)?;
    let declaration_hash = hash(&location.declaration_type);
    if receipts[0]
        .get("sourceDeclarationHash")
        .is_some_and(|s| *s != declaration_hash)
        || target.is_some_and(|t| t["declarationHash"] != declaration_hash)
    {
        return Err(error("declaration_receipt_mismatch"));
    }
    let definition = lemma && task["declaration"] == "definition";
    if definition && location.kind != "definition"
        || lemma && !definition && location.kind != "theorem"
    {
        return Err(error("declaration_kind_mismatch"));
    }
    if references.is_some_and(|r| {
        r["sourceCommit"] != proof["commit"]
            || r["root"]["file"] != path
            || r["root"]["name"] != name
            || arr(&r["statement"])
                .iter()
                .chain(arr(&r["proof"]))
                .any(|reference| {
                    reference["file"]
                        .as_str()
                        .is_none_or(|f| !allowed(f) || !files.contains_key(f))
                })
    }) {
        return Err(error("reference_mismatch"));
    }
    let refs = &proof["references"];
    let details = json!({"name":name,"file":path,"type":if lemma {text(task,"type")?}else{&location.declaration_type},
        "typeKind":if lemma{"closed-task-type"}else{"source-header"},"kind":if definition{"definition"}else if lemma{"lemma"}else{"goal"},
        "description":task.get("informalStatement").unwrap_or(&task["objective"]),"premises":arr(&task["premises"]),
        "dependencies":{"statement":arr(&refs["statement"]),"proof":arr(&refs["proof"]),"tasks":arr(&refs["tasks"]),
        "coverage":if refs.get("tasks").is_some()&&!truthy(&refs["scope"]){"recorded"}else{"unavailable"}}});
    let origin = json!({"kind":"solver-check","source":file,"sourceDigest":state_digest,"sourceCommit":proof["commit"],
        "checkedCommit":verification["targetCommit"],"runId":state["runId"],"taskId":task["id"],"taskDigest":version,
        "environmentDigest":state["environmentDigest"],"problemReceiptDigest":problem["receiptDigest"],"problemId":problem["contract"]["problemId"],
        "receiptIds":[receipts[0]["receiptId"]]});
    let context = builder.context(files);
    builder.add(
        details,
        &context,
        &source[location.start..location.end],
        &origin,
    );
    Ok(())
}
