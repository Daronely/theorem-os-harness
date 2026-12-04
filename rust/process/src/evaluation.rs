const ORDER: &str = "math_evaluation_out_of_order";
const WORKSPACE: &str = "math_main_workspace_changed";
const MISMATCH: &str = "math_integrated_proof_mismatch";

#[cfg_attr(not(test), napi_derive::napi(object, use_nullable = true))]
pub struct EvaluatorExecution {
    pub started: bool,
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub stderr: String,
    pub timed_out: bool,
    pub aborted: bool,
}

impl EvaluatorExecution {
    fn failure(&self) -> Option<&'static str> {
        theoremos_solver::evaluation::execution_failure(
            self.started,
            self.exit_code,
            self.signal.is_some(),
            &self.stderr,
            self.timed_out,
            self.aborted,
        )
    }
}

#[cfg_attr(not(test), napi_derive::napi(object))]
#[derive(Debug, PartialEq)]
pub struct EvaluationVerdict {
    pub status: String,
    pub reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Gate {
    External,
    Official,
    Local,
}

#[derive(PartialEq)]
enum Stage {
    Head,
    Clean,
    Recheck,
    Comparator,
    Done,
}

struct Policy {
    base: String,
    commit: String,
    digest: String,
    gate: Gate,
    stage: Stage,
}

impl Policy {
    fn new(base: String, commit: String, digest: String, external: bool, official: bool) -> Self {
        let gate = if external {
            Gate::External
        } else if official {
            Gate::Official
        } else {
            Gate::Local
        };
        Self {
            base,
            commit,
            digest,
            gate,
            stage: Stage::Head,
        }
    }

    fn step(&mut self, expected: Stage) -> Result<(), &'static str> {
        // A failed observation ends this evaluation. A new attempt must read the workspace again.
        if std::mem::replace(&mut self.stage, Stage::Done) == expected {
            Ok(())
        } else {
            Err(ORDER)
        }
    }

    fn head(&mut self, head: &str) -> Result<(), &'static str> {
        self.step(Stage::Head)?;
        if head != self.base && head != self.commit {
            return Err(WORKSPACE);
        }
        self.stage = Stage::Clean;
        Ok(())
    }

    fn clean(&mut self, dirty: bool) -> Result<(), &'static str> {
        self.step(Stage::Clean)?;
        if dirty {
            return Err(WORKSPACE);
        }
        self.stage = Stage::Recheck;
        Ok(())
    }

    fn integrated(
        &mut self,
        passed: bool,
        commit: &str,
        digest: &str,
    ) -> Result<&'static str, &'static str> {
        self.step(Stage::Recheck)?;
        if !passed || commit != self.commit || digest != self.digest {
            return Err(MISMATCH);
        }
        if self.gate != Gate::Local {
            self.stage = Stage::Comparator;
        }
        Ok(match self.gate {
            Gate::Local => "host-lean-kernel-all-targets",
            Gate::External => "external-command",
            Gate::Official => "official-comparator",
        })
    }

    fn finish(
        &mut self,
        result: &EvaluatorExecution,
        comparison: Option<&str>,
        cleanup_failed: bool,
    ) -> Result<EvaluationVerdict, &'static str> {
        self.step(Stage::Comparator)?;
        if comparison.is_some() != (self.gate == Gate::Official) {
            return Err(ORDER);
        }
        let reason = result.failure();
        let status = if reason.is_some() || cleanup_failed {
            "error"
        } else {
            match comparison {
                Some("official_verified") => "passed",
                Some("failed") => "failed",
                Some(_) => "error",
                None if result.exit_code == Some(0) => "passed",
                None => "failed",
            }
        };
        Ok(EvaluationVerdict {
            status: status.into(),
            reason: reason.map(str::to_owned),
        })
    }
}

#[cfg(not(test))]
mod addon {
    use super::{EvaluationVerdict, EvaluatorExecution, Policy};
    use napi::{Error, Result};
    use napi_derive::napi;

    #[napi]
    pub struct SolverEvaluation {
        inner: Policy,
    }
    #[napi]
    impl SolverEvaluation {
        #[napi(constructor)]
        pub fn new(
            base: String,
            commit: String,
            digest: String,
            external: bool,
            official: bool,
        ) -> Self {
            Self {
                inner: Policy::new(base, commit, digest, external, official),
            }
        }
        #[napi]
        pub fn head(&mut self, head: String) -> Result<()> {
            self.inner.head(&head).map_err(Error::from_reason)
        }
        #[napi]
        pub fn clean(&mut self, dirty: bool) -> Result<()> {
            self.inner.clean(dirty).map_err(Error::from_reason)
        }
        #[napi]
        pub fn integrated(
            &mut self,
            passed: bool,
            commit: String,
            digest: String,
        ) -> Result<String> {
            self.inner
                .integrated(passed, &commit, &digest)
                .map(str::to_owned)
                .map_err(Error::from_reason)
        }
        #[napi]
        pub fn finish(
            &mut self,
            result: EvaluatorExecution,
            comparison: Option<String>,
            cleanup_failed: bool,
        ) -> Result<EvaluationVerdict> {
            self.inner
                .finish(&result, comparison.as_deref(), cleanup_failed)
                .map_err(Error::from_reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(external: bool, official: bool) -> Policy {
        Policy::new(
            "base".into(),
            "candidate".into(),
            "source".into(),
            external,
            official,
        )
    }

    fn success() -> EvaluatorExecution {
        EvaluatorExecution {
            started: true,
            exit_code: Some(0),
            signal: None,
            stderr: String::new(),
            timed_out: false,
            aborted: false,
        }
    }

    #[test]
    fn skipped_recheck_and_failed_observations_cannot_be_used_for_acceptance() {
        let mut out_of_order = policy(true, false);
        assert_eq!(out_of_order.finish(&success(), None, false), Err(ORDER));
        let mut wrong_digest = policy(true, false);
        wrong_digest.head("candidate").unwrap();
        wrong_digest.clean(false).unwrap();
        assert_eq!(
            wrong_digest.integrated(true, "candidate", "other"),
            Err(MISMATCH)
        );
        assert_eq!(
            wrong_digest.integrated(true, "candidate", "source"),
            Err(ORDER)
        );
        assert_eq!(wrong_digest.finish(&success(), None, false), Err(ORDER));
    }

    #[test]
    fn only_the_selected_gate_can_finish_and_cannot_replace_its_verdict() {
        for (external, official, method, comparison) in [
            (false, false, "host-lean-kernel-all-targets", None),
            (true, true, "external-command", Some("official_verified")),
            (false, true, "official-comparator", None),
        ] {
            let mut evaluation = policy(external, official);
            evaluation.head("base").unwrap();
            evaluation.clean(false).unwrap();
            assert_eq!(
                evaluation.integrated(true, "candidate", "source"),
                Ok(method)
            );
            assert_eq!(evaluation.finish(&success(), comparison, false), Err(ORDER));
        }
        let mut external = policy(true, false);
        external.head("candidate").unwrap();
        external.clean(false).unwrap();
        external.integrated(true, "candidate", "source").unwrap();
        let denied = EvaluatorExecution {
            exit_code: Some(1),
            ..success()
        };
        assert_eq!(
            external.finish(&denied, None, false).unwrap().status,
            "failed"
        );
        assert_eq!(external.finish(&success(), None, false), Err(ORDER));
    }
}
