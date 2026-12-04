use serde_json::Value;

#[cfg_attr(not(test), napi_derive::napi(object))]
pub struct BudgetObservation {
    pub started: f64,
    pub reported: f64,
    pub pending: f64,
    pub incomplete: bool,
    pub requests: bool,
    pub tokens: Option<f64>,
}

/// Summarize current receipts for the host dispatch gate. An in-flight request
/// can still report usage; a settled request with missing usage cannot.
#[cfg_attr(not(test), napi_derive::napi)]
pub fn build_token_budget(
    limit: f64,
    records: Vec<BudgetObservation>,
    enforcement: String,
) -> Value {
    let observations = records
        .into_iter()
        .map(|r| theoremos_solver::budget::BudgetObservation {
            started: r.started,
            reported: r.reported,
            pending: r.pending,
            incomplete: r.incomplete,
            requests: r.requests,
            tokens: r.tokens,
        })
        .collect();
    theoremos_solver::budget::build_token_budget(limit, observations, enforcement)
}

#[cfg_attr(not(test), napi_derive::napi(object))]
pub struct TeamBudgetInput {
    pub token_budget: Value,
    pub max_turns: Option<f64>,
    pub turns: f64,
    pub reserve_tokens: f64,
    pub reserve_turns: f64,
    pub task_id: Option<String>,
    pub task_token_limit: Option<f64>,
    pub task_turn_limit: Option<f64>,
    pub task_turns: f64,
    pub task_tokens: Option<f64>,
    pub task_usage_unavailable: bool,
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn project_team_budget(input: TeamBudgetInput) -> Value {
    theoremos_solver::budget::project_team_budget(theoremos_solver::budget::TeamBudgetInput {
        token_budget: input.token_budget,
        max_turns: input.max_turns,
        turns: input.turns,
        reserve_tokens: input.reserve_tokens,
        reserve_turns: input.reserve_turns,
        task_id: input.task_id,
        task_token_limit: input.task_token_limit,
        task_turn_limit: input.task_turn_limit,
        task_turns: input.task_turns,
        task_tokens: input.task_tokens,
        task_usage_unavailable: input.task_usage_unavailable,
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    fn summary(limit: f64, tokens: Option<f64>, pending: bool) -> Value {
        build_token_budget(
            limit,
            vec![BudgetObservation {
                started: 1.0,
                reported: if tokens.is_some() { 1.0 } else { 0.0 },
                pending: if pending { 1.0 } else { 0.0 },
                incomplete: false,
                requests: true,
                tokens,
            }],
            "provider-observed-upstream-request-limit".into(),
        )
    }

    #[test]
    fn distinguishes_pending_lost_and_reported_receipts_after_restart() {
        let pending = summary(100.0, None, true);
        assert_eq!(pending["status"], "available");
        assert!(pending["reportedTotalTokens"].is_null());
        let missing = summary(100.0, None, false);
        assert_eq!(missing["status"], "usage-unavailable");
        assert_eq!(missing["usageComplete"], false);
        assert_eq!(summary(0.0, None, false)["status"], "unlimited");
        let spent = summary(100.0, Some(103.0), false);
        assert_eq!(spent["status"], "exhausted");
        assert_eq!(spent["overrunTokens"].as_f64(), Some(3.0));
    }

    #[test]
    fn keeps_unreported_task_usage_and_lead_reserve_separate() {
        let projection = project_team_budget(TeamBudgetInput {
            token_budget: summary(100.0, Some(75.0), false),
            max_turns: Some(3.0),
            turns: 1.0,
            reserve_tokens: 10.0,
            reserve_turns: 1.0,
            task_id: Some("helper".into()),
            task_token_limit: Some(20.0),
            task_turn_limit: Some(2.0),
            task_turns: 1.0,
            task_tokens: None,
            task_usage_unavailable: true,
        });
        assert_eq!(projection["childRemaining"]["tokens"].as_f64(), Some(15.0));
        assert_eq!(projection["childRemaining"]["turns"].as_f64(), Some(1.0));
        assert!(projection["task"]["remaining"]["tokens"].is_null());
        assert_eq!(projection["task"]["usageUnavailable"], true);
    }
}
