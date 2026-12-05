//! Prepare a private follow-up configuration from a current, checked trial.
use super::{current_trial, load};
use crate::{
    ReadError,
    identity::digest,
    research_projects::{Value, library_proposal::configuration, view::Viewer},
    run_list,
};
use theoremos_lean::configuration::canonical_json;

const INVALID: ReadError = ReadError::Http(400, "成果试用请求格式无效。");
const CHECK_REQUIRED: ReadError =
    ReadError::Http(409, "只有这份已通过独立检查的固定候选可以准备个人新尝试。");

fn check_evidence(stored: &Value, expected_digest: &str) -> Result<(), ReadError> {
    let trial = &stored["draft"];
    let check = &trial["check"];
    let receipt = &check["receipt"];
    let source_digest = digest(trial["source"].as_str().ok_or(CHECK_REQUIRED)?);
    let pack = &stored["libraryPack"];
    if trial["digest"] != expected_digest
        || trial["status"] != "passed"
        || receipt["passed"] != true
        || check["receiptId"] != digest(&canonical_json(receipt))
        || receipt["draftDigest"] != trial["digest"]
        || trial["sourceDigest"] != source_digest
        || receipt["sourceDigest"] != source_digest
        || !pack.is_object()
        || receipt["libraryPackDigest"] != digest(&canonical_json(pack))
    {
        return Err(CHECK_REQUIRED);
    }
    Ok(())
}

pub(super) fn checked(
    viewer: &Viewer,
    stored: &Value,
    run: &Value,
    expected_digest: &str,
) -> Result<Value, ReadError> {
    check_evidence(stored, expected_digest)?;
    let trial = &stored["draft"];
    let source = trial["source"].as_str().ok_or(CHECK_REQUIRED)?;
    let mut prepared = configuration::prepare(
        viewer.root,
        viewer.owner,
        run,
        &serde_json::json!({
            "trial": trial,
            "libraryPack": stored["libraryPack"],
            "dependencySources": stored["dependencySources"],
        }),
        source,
    )?;
    prepared["trialId"] = trial["id"].clone();
    prepared["originRunId"] = run["id"].clone();
    Ok(prepared)
}

pub(super) fn prepare(
    viewer: &Viewer,
    id: &str,
    expected_digest: &str,
) -> Result<Value, ReadError> {
    if expected_digest.len() != 64
        || !expected_digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(INVALID);
    }
    let stored = load(viewer, id)?;
    let trial = current_trial(viewer, &stored)?;
    const OWNER_ONLY: ReadError = ReadError::Http(403, "只有原研究的所有者可以准备个人新尝试。");
    let run_id = trial["target"]["ref"]["runId"].as_str().ok_or(OWNER_ONLY)?;
    let run = run_list::read_owned(viewer.root, viewer.owner, run_id)?.ok_or(OWNER_ONLY)?;
    checked(viewer, &stored, &run, expected_digest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn confirmed_trial_receipt_must_identify_the_exact_source_and_pack() {
        let source = "theorem goal : True := by trivial";
        let source_digest = digest(source);
        let trial_digest = digest("trial");
        let pack = json!({
            "schema":"theorem-os.library-pack.v1",
            "modules":[{"file":"Work/Helper.lean","source":"theorem helper : True := by trivial"}]
        });
        let receipt = json!({
            "passed":true,"draftDigest":trial_digest,"sourceDigest":source_digest,
            "libraryPackDigest":digest(&canonical_json(&pack)),
        });
        let mut stored = json!({
            "draft":{
                "status":"passed","source":source,"sourceDigest":source_digest,"digest":trial_digest,
                "check":{"receiptId":digest(&canonical_json(&receipt)),"receipt":receipt}
            },
            "libraryPack":pack
        });
        assert!(check_evidence(&stored, &trial_digest).is_ok());
        assert!(check_evidence(&stored, &digest("other trial")).is_err());

        stored["draft"]["source"] = "theorem goal : True := by sorry".into();
        assert!(check_evidence(&stored, &trial_digest).is_err());
        stored["draft"]["source"] = source.into();
        stored["libraryPack"]["modules"][0]["source"] = "def helper := 0".into();
        assert!(check_evidence(&stored, &trial_digest).is_err());
    }
}
