use serde_json::{Value, json};

pub fn diagnostic(value: &Value) -> Option<Value> {
    let code = value["code"].as_str()?;
    let http = matches!(
        code,
        "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts"
    );
    if !http
        && !matches!(
            code,
            "contextWindowExceeded"
                | "sessionBudgetExceeded"
                | "usageLimitExceeded"
                | "rateLimitExceeded"
                | "flexUnavailable"
                | "serverOverloaded"
                | "cyberPolicy"
                | "misalignmentPolicyViolation"
                | "tooManyDenials"
                | "internalServerError"
                | "unauthorized"
                | "badRequest"
                | "threadRollbackFailed"
                | "sandboxError"
                | "activeTurnNotSteerable"
                | "other"
        )
    {
        return None;
    }
    let mut out = json!({"code":code});
    if http {
        let raw = &value["httpStatusCode"];
        let n = raw.as_f64().or_else(|| {
            raw.as_str()
                .filter(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit()))
                .and_then(|s| s.parse::<f64>().ok())
        });
        if let Some(n) = n.filter(|n| n.fract() == 0. && (100.0..=599.).contains(n)) {
            out["httpStatusCode"] = (n as u16).into()
        }
    }
    if matches!(
        value["reason"].as_str(),
        Some(
            "account_concurrency_limit" | "upstream_request_failed" | "invalid_tool_call_arguments"
        )
    ) {
        out["reason"] = value["reason"].clone()
    }
    Some(out)
}
