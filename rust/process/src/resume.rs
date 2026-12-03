/// Choose one unit of recovery from the current durable markers. After the unit
/// finishes, the caller reads the markers again: freezing can create a proof
/// checkpoint and consume a declaration request in the same operation.
fn next(freeze: bool, declaration: bool, proof: bool) -> &'static str {
    if freeze {
        "freeze"
    } else if declaration {
        "declarations"
    } else if proof {
        "proof"
    } else {
        "done"
    }
}

const IDENTITY_CHANGED: &str = "math_declaration_checkpoint_identity_changed";

fn may_reuse(review_allowed: bool, frozen_pending: bool, passed: bool, phase: &str) -> bool {
    review_allowed
        && !frozen_pending
        && passed
        && matches!(phase, "running" | "checking" | "evaluating" | "finished")
}

fn declarations(
    commit: &str,
    pending_commit: Option<&str>,
    pending_digest: Option<&str>,
    completed: bool,
    requested: bool,
    request_digest: Option<&str>,
) -> Result<&'static str, &'static str> {
    if let Some(recorded) = pending_commit {
        if recorded != commit
            || (!requested && !completed)
            || (requested && (request_digest.is_none() || request_digest != pending_digest))
        {
            return Err(IDENTITY_CHANGED);
        }
        if completed {
            return Ok("cleanup");
        }
    }
    Ok(if requested { "check" } else { "none" })
}

#[cfg(not(test))]
mod addon {
    use napi::{Error, Result};
    use napi_derive::napi;

    #[napi]
    pub fn next_proof_recovery(freeze: bool, declaration: bool, proof: bool) -> &'static str {
        super::next(freeze, declaration, proof)
    }

    #[napi]
    pub fn saved_proof_recovery(
        review_allowed: bool,
        frozen_pending: bool,
        passed: bool,
        phase: String,
    ) -> bool {
        super::may_reuse(review_allowed, frozen_pending, passed, &phase)
    }

    #[napi]
    pub fn declaration_recovery(
        commit: String,
        pending_commit: Option<String>,
        pending_digest: Option<String>,
        completed: bool,
        requested: bool,
        request_digest: Option<String>,
    ) -> Result<&'static str> {
        super::declarations(
            &commit,
            pending_commit.as_deref(),
            pending_digest.as_deref(),
            completed,
            requested,
            request_digest.as_deref(),
        )
        .map_err(Error::from_reason)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_work_follows_dependency_order() {
        assert_eq!(next(true, true, true), "freeze");
        assert_eq!(next(false, true, true), "declarations");
        assert_eq!(next(false, false, true), "proof");
        assert_eq!(next(false, false, false), "done");
    }

    #[test]
    fn saved_proof_requires_a_resumable_phase_and_review_release() {
        assert!(may_reuse(true, false, true, "evaluating"));
        assert!(!may_reuse(false, false, true, "finished"));
        assert!(!may_reuse(true, false, true, "prepared"));
        assert!(!may_reuse(true, true, true, "running"));
        assert!(!may_reuse(true, false, false, "checking"));
    }

    #[test]
    fn completed_publication_only_finishes_cleanup_after_identity_check() {
        let plan = |commit, completed, file: Option<&str>| {
            declarations(
                "head",
                Some(commit),
                Some("digest"),
                completed,
                file.is_some(),
                file,
            )
        };
        assert_eq!(plan("head", false, Some("digest")), Ok("check"));
        assert_eq!(plan("head", true, Some("digest")), Ok("cleanup"));
        assert_eq!(plan("head", true, None), Ok("cleanup"));
        assert_eq!(plan("head", true, Some("new")), Err(IDENTITY_CHANGED));
        assert_eq!(plan("old", true, None), Err(IDENTITY_CHANGED));
        assert_eq!(plan("head", false, None), Err(IDENTITY_CHANGED));
    }
}
