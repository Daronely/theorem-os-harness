//! Bind each Lean result to the ordered requests from the isolated verification.

use theoremos_solver::receipts::{attribute, matches};

#[cfg(not(test))]
mod addon {
    use super::*;
    use napi_derive::napi;
    use serde_json::Value;

    #[napi]
    pub fn deterministic_lean_failure(batch: Value) -> bool {
        theoremos_solver::receipts::deterministic_failure(&batch)
    }

    #[napi]
    pub fn lean_resource_limit_failure(batch: Value) -> bool {
        theoremos_solver::receipts::resource_limited(&batch)
    }

    #[napi]
    pub fn should_retry_full_task_projection(proofs: Vec<Value>) -> bool {
        proofs
            .iter()
            .any(theoremos_solver::receipts::retry_full_projection)
    }

    #[napi]
    pub fn proof_receipts_match(
        batch: Value,
        commit: String,
        items: Vec<Value>,
        results: Vec<Value>,
    ) -> bool {
        matches(&batch, &commit, &items, &results)
    }
    #[napi]
    pub fn attribute_proof_receipts(
        batch: Value,
        commit: String,
        items: Vec<Value>,
        results: Vec<Value>,
    ) -> Option<Vec<Value>> {
        attribute(&batch, &commit, &items, &results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const VERIFIED: &str = "kernel_verified";
    #[test]
    fn a_matching_statement_on_another_commit_is_not_evidence() {
        let batch = json!({"targetCommit":"head","status":VERIFIED});
        let items = [json!({"proofPath":"A.lean","statementHash":"S"})];
        let results = [
            json!({"proofPath":"A.lean","statementHash":"S","targetCommit":"other","claim":"statement","status":VERIFIED}),
        ];
        assert!(!matches(&batch, "head", &items, &results));
        assert_eq!(
            attribute(&batch, "head", &items, &results).unwrap()[0],
            json!({"status":VERIFIED,"passed":false,"bound":false})
        );
    }
}
