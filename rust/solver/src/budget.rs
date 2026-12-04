use serde_json::{Value, json};

const MAX_SAFE_TOKENS: f64 = 9_007_199_254_740_991.0;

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
pub fn build_token_budget(
    limit: f64,
    records: Vec<BudgetObservation>,
    enforcement: String,
) -> Value {
    let mut total = 0.0;
    let mut reported = false;
    let mut worked = false;
    let mut incomplete = false;
    let mut pending = false;
    for r in records {
        worked |= r.started > 0.0 || (r.requests && r.incomplete);
        incomplete |= r.incomplete || r.started - r.reported > r.pending;
        pending |= r.pending > 0.0;
        if let Some(tokens) = r.tokens {
            total += tokens;
            reported = true;
        }
    }
    incomplete |= total > MAX_SAFE_TOKENS;
    let known = (total <= MAX_SAFE_TOKENS && (reported || !worked)).then_some(total);
    let (status, reason) = if limit == 0.0 {
        ("unlimited", None)
    } else if incomplete {
        ("usage-unavailable", Some("math_model_usage_unavailable"))
    } else if known.is_some_and(|n| n >= limit) {
        ("exhausted", Some("math_total_token_limit"))
    } else {
        ("available", None)
    };
    let overrun = known.map(|n| {
        if limit == 0.0 {
            0.0
        } else {
            (n - limit).max(0.0)
        }
    });
    let mut budget = json!({
        "maxTotalTokens": limit,
        "enforcement": enforcement,
        "status": status,
        "reportedTotalTokens": known,
        "usageComplete": !incomplete && !pending,
        "overrunTokens": overrun,
    });
    if let Some(reason) = reason {
        budget["reason"] = reason.into();
    }
    budget
}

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

fn remaining(limit: Option<f64>, used: f64) -> Option<f64> {
    limit.filter(|x| x.is_finite()).map(|x| (x - used).max(0.0))
}

/// Project the stored team's allocation using the same host budget shown to the Lead.
pub fn project_team_budget(input: TeamBudgetInput) -> Value {
    let token_limit = input.token_budget["maxTotalTokens"]
        .as_f64()
        .filter(|&n| n > 0.0);
    let global_used = input.token_budget["reportedTotalTokens"].as_f64();
    let enabled = token_limit.is_some() || input.max_turns.is_some();
    let reserve_tokens = if enabled { input.reserve_tokens } else { 0.0 };
    let reserve_turns = if enabled { input.reserve_turns } else { 0.0 };
    let tokens_left = remaining(token_limit, global_used.unwrap_or(0.0));
    let turns_left = remaining(input.max_turns, input.turns);
    let mut projection = json!({
        "enforcement": "provider-observed-request-admission",
        "tokenBudget": input.token_budget,
        "maxTurns": input.max_turns,
        "turns": input.turns,
        "reportedTotalTokens": global_used,
        "usageComplete": input.token_budget["usageComplete"],
        "leadReserve": { "tokens": reserve_tokens, "turns": reserve_turns },
        "remaining": { "tokens": tokens_left, "turns": turns_left },
        "childRemaining": {
            "tokens": remaining(tokens_left, reserve_tokens),
            "turns": remaining(turns_left, reserve_turns),
        },
    });
    if let Some(id) = input.task_id {
        let token_limit = input.task_token_limit.filter(|_| enabled);
        let turn_limit = input.task_turn_limit.filter(|_| enabled);
        let mut budget = json!({});
        if let Some(limit) = token_limit {
            budget["tokens"] = json!(limit);
        }
        if let Some(limit) = turn_limit {
            budget["turns"] = json!(limit);
        }
        projection["task"] = json!({
            "id": id,
            "budget": budget,
            "used": { "tokens": input.task_tokens, "turns": input.task_turns },
            "usageUnavailable": input.task_usage_unavailable || input.task_tokens.is_none(),
            "remaining": {
                "tokens": input.task_tokens.and_then(|used| remaining(token_limit, used)),
                "turns": remaining(turn_limit, input.task_turns),
            },
        });
    }
    projection
}
