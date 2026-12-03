use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dispatch {
    Rebuild,
    Stopped,
    Candidate,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Settlement {
    Planning,
    Unsupported,
    Rejected,
    Helpers,
    Draft,
    Proof,
}

#[derive(Deserialize)]
#[serde(tag = "after", rename_all = "lowercase")]
pub enum Observation {
    Poll {
        aborted: bool,
        review: bool,
    },
    Approve {
        released: bool,
    },
    Recover {
        winner: bool,
    },
    Admit {
        tokens: bool,
        turns: bool,
        time: bool,
    },
    Dispatch {
        outcome: Dispatch,
    },
    Settle {
        outcome: Settlement,
    },
    Verify,
}

// The host executes one requested effect and reports its outcome. In particular,
// an exhausted dispatch budget must still allow a saved proof to finish recovery.
pub fn next(observation: Observation) -> &'static str {
    use Observation::*;
    match observation {
        Poll { aborted: true, .. } => "done",
        Poll { review: true, .. } => "approve",
        Poll { .. } | Approve { released: true } => "recover",
        Approve { released: false } | Recover { winner: true } => "done",
        Recover { winner: false } => "admit",
        Admit {
            tokens: true,
            turns: true,
            time: true,
        } => "dispatch",
        Admit { .. } => "done",
        Dispatch {
            outcome: self::Dispatch::Candidate,
        } => "settle",
        Dispatch {
            outcome: self::Dispatch::Stopped,
        } => "done",
        Settle {
            outcome: Settlement::Proof,
        } => "verify",
        Settle {
            outcome: Settlement::Unsupported,
        } => "done",
        Dispatch {
            outcome: self::Dispatch::Rebuild,
        }
        | Settle {
            outcome:
                Settlement::Planning | Settlement::Helpers | Settlement::Rejected | Settlement::Draft,
        }
        | Verify => "poll",
    }
}

/// A completed model turn has no acceptance authority. The final result
/// combines the independent evaluator's verdict with cancellation and budget.
#[derive(Deserialize)]
pub struct SettlementReport {
    aborted: bool,
    evaluation: String,
    limited: bool,
}
pub fn conclusion(report: SettlementReport) -> serde_json::Value {
    let (status, code) = match (report.aborted, report.evaluation.as_str(), report.limited) {
        (true, _, _) => ("limit_reached", 4),
        (_, "passed", _) => ("evaluated_passed", 0),
        (_, "failed", _) => ("evaluated_failed", 2),
        (_, "error", _) => ("runtime_error", 1),
        (_, _, true) => ("limit_reached", 4),
        _ => ("incomplete", 4),
    };
    serde_json::json!({"status":status,"code":code})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_gets_to_finish_before_admission() {
        assert_eq!(
            next(Observation::Poll {
                aborted: false,
                review: true
            }),
            "approve"
        );
        assert_eq!(next(Observation::Approve { released: false }), "done");
        assert_eq!(next(Observation::Approve { released: true }), "recover");
        assert_eq!(next(Observation::Recover { winner: true }), "done");
        assert_eq!(next(Observation::Recover { winner: false }), "admit");
        for (tokens, turns, time) in [
            (false, true, true),
            (true, false, true),
            (true, true, false),
        ] {
            assert_eq!(
                next(Observation::Admit {
                    tokens,
                    turns,
                    time
                }),
                "done"
            );
        }
    }
}
