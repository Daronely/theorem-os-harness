//! Historical research failure classification, without importing provider sessions.
use regex::Regex;
macro_rules! re {
    ($s:literal) => {{
        static RE: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new($s).unwrap());
        &*RE
    }};
}
pub fn category(e: &str) -> &'static str {
    if re!(r"(?i)math_(?:lean_toolchain|lake_packages|verifier_unavailable|runtime_|path_|trusted_source)|proof environment|dependency cache|sandbox|FUSE|mksquashfs|squashfuse").is_match(e){return "environment";}
    if e == "math_codex_provider_unreachable" {
        return "network";
    }
    if re!(r"math_(?:original_|task_source|construction_|local_module_)").is_match(e) {
        return "source";
    }
    if re!(r"^math_codex_rpc_failed(?::|$)|^math_(?:(?:research_|review_)?delivery_invalid(?:_json)?|response_invalid|math-result_missing_or_too_large|math-result_requires_one_block)$").is_match(e){return "protocol";}
    let exact = match e {
        "math_total_token_limit"
        | "math_model_usage_unavailable"
        | "math_initial_planning_limit" => Some("budget"),
        "math_model_authentication_failed" => Some("authentication"),
        "math_model_concurrency_limit" => Some("rate_limit"),
        "math_model_tool_failed" => Some("environment"),
        "math_model_request_failed"
        | "math_model_request_timeout"
        | "math_codex_transport_closed" => Some("network"),
        _ => None,
    };
    if let Some(category) = exact {
        return category;
    }
    if !e.starts_with("math_") || e.starts_with("math_model_") || e.starts_with("math_codex_") {
        if re!(r"^math_model_api_key_(?:missing|environment_invalid)(?::|$)|(?i:(?-u:\b)(?:invalid|failed|missing|expired)\s+authentication(?-u:\b)|(?-u:\b)authentication\s+(?:failed|failure|error|required)(?-u:\b)|(?-u:\b)unauthenticated(?-u:\b)|(?-u:\b)unauthorized(?-u:\b)|(?-u:\b)(?:invalid|incorrect|missing|expired|revoked)\s+(?:api[ _-]?key|access[ _-]?token|refresh[ _-]?token)(?-u:\b)|(?-u:\b)(?:HTTP(?:\s+status)?|status(?:\s+code)?)\s*[:=]?\s*(?:401|403)(?-u:\b)|(?-u:\b)(?:401\s+unauthorized|403\s+forbidden)(?-u:\b))").is_match(e){return "authentication";}
        if re!(r"(?i)Concurrency limit exceeded|rate.?limit|(?-u:\b)429(?-u:\b)").is_match(e) {
            return "rate_limit";
        }
        if !re!(r"(?i)contextWindowExceeded|context (?:window|length).{0,40}(?:exceed|limit)|maximum context length").is_match(e){
 if re!(r"^math_codex_transport_closed(?::|$)|(?i:math_codex_rpc_timeout|timed?\s*out|timeout|stream disconnected|error sending request|connection (?:reset|closed)|ECONNRESET|ECONNREFUSED|EAI_AGAIN|fetch failed|service unavailable|temporarily unavailable|(?-u:\b)(?:500|502|503|504)(?-u:\b))").is_match(e){return "network";}
 if re!(r"(?i)(?:error parsing|failed to (?:parse|deserialize)) (?:function|tool) (?:call|arguments)|(?:function|tool) (?:call|execution|response)(?-u:\b)[^\n]{0,120}(?-u:\b)(?:interrupted|cancelled|canceled|invalid JSON)(?-u:\b)").is_match(e){return "environment";}
 }
    }
    if re!(r"(?i)unsolved goals|type mismatch|tactic.*failed|math_(?:proof_|task_proof_|lemma_)")
        .is_match(e)
    {
        "proof"
    } else {
        "unknown"
    }
}
