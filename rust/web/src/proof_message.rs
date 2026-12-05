//! Validate the proof worker's plain messages against the workbench wire format.
use chrono::NaiveDate;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const SOURCE_LIMIT: usize = 128 * 1024;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

static EVENT_REASON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A(?:(?:math|lean_task)_[a-z0-9_-]{1,72}|[a-z]{2,24}(?:-[a-z]{2,24}){0,5})\z")
        .unwrap()
});
static FAILURE_REASON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(?:math|lean_task)_[a-z0-9_]{1,80}\z").unwrap());
static UTC_DATETIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A([0-9]{4}-[0-9]{2}-[0-9]{2})T(?:[01][0-9]|2[0-3]):[0-5][0-9](?::[0-5][0-9](?:\.[0-9]+)?)?Z\z").unwrap()
});

fn only(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.keys().all(|key| keys.contains(&key.as_str())))
}

fn utf16(value: &Value, min: usize, max: usize) -> bool {
    value
        .as_str()
        .is_some_and(|text| (min..=max).contains(&text.encode_utf16().count()))
}

fn safe_integer(value: &Value, min: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|n| (min..=MAX_SAFE_INTEGER).contains(&n) && n.fract() == 0.0)
}

fn identifier(value: &Value) -> bool {
    value.as_str().is_some_and(|id| {
        (1..=64).contains(&id.len())
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    })
}

fn lowercase_hex(value: &Value, lengths: &[usize]) -> bool {
    value.as_str().is_some_and(|text| {
        lengths.contains(&text.len())
            && text
                .bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    })
}

fn event_status(value: &Value) -> bool {
    value.as_str().is_some_and(|status| {
        status.len() <= 64
            && status
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_lowercase)
            && status
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
    })
}

fn event_details(value: &Value) -> bool {
    value.as_object().is_some_and(|details| {
        details
            .iter()
            .all(|(field, value)| valid_event_field(field, value))
    })
}

pub(crate) fn valid_event_field(field: &str, value: &Value) -> bool {
    match field {
        "workerId" | "taskId" => identifier(value),
        "moduleId" => {
            identifier(value)
                && !matches!(
                    value.as_str(),
                    Some("__proto__" | "prototype" | "constructor")
                )
        }
        "commit" => lowercase_hex(value, &[40, 64]),
        "taskDigest" => lowercase_hex(value, &[64]),
        "turn" | "usedBytes" | "maxBytes" => safe_integer(value, 0.0),
        "passed" | "conditional" | "reused" => value.is_boolean(),
        "operation" => matches!(
            value.as_str(),
            Some("direct" | "decompose" | "bridge" | "prove-lemma" | "integrate-lemma")
        ),
        "role" => matches!(
            value.as_str(),
            Some("lead" | "researcher" | "prover" | "engineer" | "reviewer")
        ),
        "status" => event_status(value),
        "slot" => matches!(value.as_str(), Some("M1" | "M3" | "M4" | "M5")),
        "mode" => matches!(value.as_str(), Some("append" | "replace")),
        "reason" => value
            .as_str()
            .is_some_and(|code| EVENT_REASON.is_match(code)),
        _ => false,
    }
}

pub(crate) fn failure(value: &Value) -> bool {
    only(value, &["kind", "reason"])
        && matches!(
            value["kind"].as_str(),
            Some(
                "authentication"
                    | "rate_limit"
                    | "network"
                    | "budget"
                    | "time_limit"
                    | "environment"
                    | "source"
                    | "protocol"
                    | "interrupted"
                    | "unknown"
            )
        )
        && value.get("reason").is_none_or(|reason| {
            reason
                .as_str()
                .is_some_and(|code| FAILURE_REASON.is_match(code))
        })
}

fn artifact(value: &Value) -> bool {
    only(value, &["source", "workerId", "capturedAt", "status"])
        // The byte limit also bounds the number of UTF-16 code units for valid UTF-8.
        && value["source"].as_str().is_some_and(|source| (1..=SOURCE_LIMIT).contains(&source.len()))
        && identifier(&value["workerId"])
        && value["capturedAt"].as_str().is_some_and(|text| {
            UTC_DATETIME.captures(text).is_some_and(|matches| {
                NaiveDate::parse_from_str(&matches[1], "%Y-%m-%d").is_ok()
            })
        })
        && value["status"] == "candidate"
}

pub fn valid(message: &Value) -> bool {
    match message["type"].as_str() {
        Some("progress") => {
            only(message, &["type", "event", "message", "details"])
                && utf16(&message["event"], 1, 100)
                && utf16(&message["message"], 0, 2_000)
                && message.get("details").is_none_or(event_details)
        }
        Some("error") => {
            only(message, &["type", "message", "failure"])
                && utf16(&message["message"], 1, 2_000)
                && message.get("failure").is_none_or(failure)
        }
        Some("artifact") => only(message, &["type", "artifact"]) && artifact(&message["artifact"]),
        Some("result") => {
            let result = &message["result"];
            only(message, &["type", "result"])
                && only(result, &["status", "proof", "report"])
                && utf16(&result["status"], 1, 100)
                && utf16(&result["proof"], 0, SOURCE_LIMIT)
                && result["report"].is_object()
        }
        Some("library_restart") => {
            only(
                message,
                &["type", "previousSolverRunId", "solverRunId", "round"],
            ) && utf16(&message["previousSolverRunId"], 1, 128)
                && utf16(&message["solverRunId"], 1, 128)
                && safe_integer(&message["round"], 1.0)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn details_follow_the_workbench_field_rules() {
        let mut message = json!({"type":"progress","event":"task_checked","message":"","details":{
            "moduleId":"fixture","role":"reviewer","reason":"lean_task_x-y","turn":1.0,"passed":false,
        }});
        assert!(valid(&message));
        message["details"]["turn"] = json!(MAX_SAFE_INTEGER + 1.0);
        assert!(!valid(&message));
        message["details"]["turn"] = json!(0);
        message["details"]["moduleId"] = json!("__proto__");
        assert!(!valid(&message));
        message["details"] = json!({"unexpected":true});
        assert!(!valid(&message));
    }

    #[test]
    fn artifact_bytes_and_result_utf16_units_are_distinct() {
        let source = "中".repeat(SOURCE_LIMIT / 2);
        assert!(valid(
            &json!({"type":"result","result":{"status":"done","proof":source,"report":{}}})
        ));
        let mut message = json!({"type":"artifact","artifact":{
            "status":"candidate","workerId":"prover-1","source":source,"capturedAt":"2024-02-29T23:59Z",
        }});
        assert!(!valid(&message));
        message["artifact"]["source"] = json!("α");
        assert!(valid(&message));
        message["artifact"]["capturedAt"] = json!("2023-02-29T23:59Z");
        assert!(!valid(&message));
    }
}
