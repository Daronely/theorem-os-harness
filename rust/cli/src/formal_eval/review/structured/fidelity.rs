//! Reopen or perform the guarded Lean comparison required by a saved task-preserving review.
use super::*;
use std::{os::unix::fs::PermissionsExt, time::Duration};
use theoremos_lean::{formalization_source::erase, worker::Cancellation};
use theoremos_library::formalization::reference;

fn interrupted(value: &Value) -> bool {
    value["check"] == "unavailable"
        && matches!(
            value["reason"].as_str(),
            Some(
                "formalization_reference_aborted"
                    | "This operation was aborted"
                    | "The operation was aborted"
                    | "Proof environment lease cancelled."
                    | "Proof environment preparation cancelled."
            )
        )
}
impl Run<'_> {
    pub(super) fn fidelity(
        &self,
        role: &str,
        payload: &Value,
        review: &Value,
        checks: &mut Value,
    ) -> Result<bool> {
        if payload.get("fidelityPolicy").is_none() || review["verdict"] != "approved" {
            return Ok(true);
        }
        self.check_stop()?;
        let snapshot = &payload["observation"]["snapshot"];
        let fidelity = &review["fidelity"];
        let request = json!({"candidateSource":erase(s(&snapshot["source"]))?,"referenceSource":fidelity["sourceContract"]["source"],
            "environment":snapshot["environment"],"pairs":fidelity["sourceContract"]["pairs"],
            "purpose":if fidelity["policy"]=="task-preserving-v2"{"task-fidelity-v2"}else{"task-fidelity-v1"}});
        let id = s(&payload["caseId"]);
        let dir = self.dir.join("fidelity").join(id).join(role);
        let file = dir.join("comparison.json");
        io::canonical(&file)?;
        if file.try_exists().map_err(|e| e.to_string())? {
            if file
                .symlink_metadata()
                .map_err(|e| e.to_string())?
                .permissions()
                .mode()
                & 0o222
                != 0
            {
                return Err("formalization_fidelity_evidence_not_frozen".into());
            }
            let raw = review_state::read_frozen(&file, 16_000_000)?;
            let result = decode(&raw)?;
            reference::validate(&request, &result, None)?;
            if !interrupted(&result) {
                checks[role] = json!(hash(&raw));
                return Ok(result["status"] == "established");
            }
            if self.recovering.contains(id) {
                return Err("formalization_fidelity_evidence_missing".into());
            }
            fs::rename(
                &file,
                dir.join(format!("comparison-interrupted-{}.json", uuid()?)),
            )
            .map_err(|e| e.to_string())?;
        }
        if self.recovering.contains(id) {
            return Err("formalization_fidelity_evidence_missing".into());
        }
        mkdir(&dir)?;
        let attempt = dir.join(format!("attempt-{}", uuid()?));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let result = runtime.block_on(async {
            let (tx, rx) = tokio::sync::watch::channel(false);
            let signal = tokio::spawn(async move {
                while !STOPPED.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let _ = tx.send(true);
            });
            // Offline review uses the same private runtime environment defaults as the preset host.
            let result = reference::compare(
                &attempt,
                &request,
                Default::default(),
                Cancellation::new(rx),
            )
            .await;
            signal.abort();
            result
        })?;
        self.check_stop()?;
        if interrupted(&result) {
            return Err("formalization_fidelity_comparison_interrupted".into());
        }
        let raw = canonical_json(&result);
        formal_eval::frozen(&file, &raw)?;
        checks[role] = json!(hash(&raw));
        Ok(result["status"] == "established")
    }
}
