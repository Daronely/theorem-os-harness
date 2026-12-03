fn provider_outage(reason: &str) -> bool {
    matches!(
        reason,
        "math_model_concurrency_limit"
            | "math_model_request_failed"
            | "math_model_request_timeout"
            | "math_codex_transport_closed"
    )
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn research_recoverable(reason: String) -> bool {
    provider_outage(&reason)
        || matches!(
            reason.as_str(),
            "math_model_tool_failed" | "math_model_context_window_exceeded"
        )
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn research_retry_delay(
    reason: String,
    attempts: f64,
    turns: f64,
    max_turns: f64,
    remaining_ms: f64,
    aborted: bool,
) -> Option<f64> {
    if !research_recoverable(reason)
        || attempts >= 3.0
        || turns >= max_turns
        || aborted
        || remaining_ms <= 0.0
    {
        return None;
    }
    Some(10_000.0 * attempts.exp2())
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn research_cooldown_delay(
    reason: String,
    frame_too_large: bool,
    cycles: f64,
    max_turns: f64,
    remaining_ms: f64,
    aborted: bool,
) -> Option<f64> {
    if !provider_outage(&reason)
        || max_turns != f64::INFINITY
        || remaining_ms != f64::INFINITY
        || aborted
        || (frame_too_large && cycles > 0.0)
    {
        return None;
    }
    Some((60_000.0 * cycles.min(3.0).exp2()).min(300_000.0))
}

#[cfg_attr(not(test), napi_derive::napi)]
pub fn research_cooldown_wait(
    next_retry_at: f64,
    now: f64,
    allowed: bool,
    turns: f64,
    max_turns: f64,
    remaining_ms: f64,
) -> Option<f64> {
    if !allowed || remaining_ms <= 0.0 || turns >= max_turns {
        return None;
    }
    Some((next_retry_at - now).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    const UNLIMITED: f64 = f64::INFINITY;
    const OUTAGE: &str = "math_model_request_failed";

    #[test]
    fn retry_and_cooldown_use_separate_failure_sets_and_limits() {
        assert_eq!(
            research_retry_delay("math_model_tool_failed".into(), 2.0, 4.0, 5.0, 1.0, false),
            Some(40000.0)
        );
        assert_eq!(
            research_retry_delay(OUTAGE.into(), 3.0, 4.0, UNLIMITED, UNLIMITED, false),
            None
        );
        assert_eq!(
            research_retry_delay(OUTAGE.into(), 1.0, 5.0, 5.0, 1.0, false),
            None
        );
        assert_eq!(
            research_retry_delay(OUTAGE.into(), 0.0, 0.0, UNLIMITED, UNLIMITED, true),
            None
        );
        assert_eq!(
            research_cooldown_delay(
                "math_model_tool_failed".into(),
                false,
                0.0,
                UNLIMITED,
                UNLIMITED,
                false
            ),
            None
        );
        assert_eq!(
            research_cooldown_delay(OUTAGE.into(), false, 4.0, UNLIMITED, UNLIMITED, false),
            Some(300000.0)
        );
        assert_eq!(
            research_cooldown_delay(
                "math_codex_transport_closed".into(),
                true,
                1.0,
                UNLIMITED,
                UNLIMITED,
                false
            ),
            None
        );
    }

    #[test]
    fn restart_uses_saved_deadline_and_current_permission() {
        assert_eq!(
            research_cooldown_wait(50000.0, 40000.0, true, 0.0, UNLIMITED, UNLIMITED),
            Some(10000.0)
        );
        assert_eq!(
            research_cooldown_wait(50000.0, 60000.0, true, 0.0, UNLIMITED, UNLIMITED),
            Some(0.0)
        );
        assert_eq!(
            research_cooldown_wait(50000.0, 60000.0, false, 0.0, UNLIMITED, UNLIMITED),
            None
        );
    }
}
