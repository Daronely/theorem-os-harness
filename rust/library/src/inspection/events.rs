//! Interpret complete lines of an already captured journal prefix.
use serde_json::{Value, value::RawValue};
use std::collections::HashMap;
use std::fmt::Write;

/// Keep the original event fields for consumers, including historical numbers and
/// escaped strings that a JavaScript host can represent differently from Rust.
pub fn indexed(journal: &mut Value, bytes: &[u8], run_id: &str) -> String {
    if journal["status"] != "read" {
        return "[]".to_owned();
    }
    let mut events = String::from("[");
    let mut ignored = 0;
    let mut matched = false;
    let mut foreign = false;
    let mut start = 0;
    let mut line = 0;
    while let Some(end) = bytes[start..].iter().position(|&byte| byte == b'\n') {
        let raw = &bytes[start..start + end];
        start += end + 1;
        line += 1;
        let data = std::str::from_utf8(raw)
            .ok()
            .map(|s| s.strip_prefix('\u{feff}').unwrap_or(s));
        let Some((text, fields)) = data.and_then(|text| {
            let fields: HashMap<String, &RawValue> = serde_json::from_str(text).ok()?;
            fields
                .get("event")?
                .get()
                .starts_with('"')
                .then_some((text, fields))
        }) else {
            ignored += 1;
            continue;
        };
        if let Some(id) = fields
            .get("runId")
            .map(|v| v.get())
            .filter(|v| v.starts_with('"'))
        {
            if serde_json::from_str::<String>(id).is_ok_and(|id| id == run_id) {
                matched = true;
            } else {
                foreign = true;
            }
        }
        if events.len() > 1 {
            events.push(',');
        }
        write!(events, r#"{{"line":{line},"data":{text}}}"#).unwrap();
    }
    events.push(']');
    let tail = bytes.len() - start;
    let limited = journal["truncated"] == true;
    let binding = if foreign {
        "mismatched"
    } else if matched {
        "matched"
    } else {
        "unknown"
    };
    journal["ignoredLines"] = ignored.into();
    journal["incompleteTailBytes"] = tail.into();
    journal["runBinding"] = binding.into();
    journal["coverage"] = if limited || tail != 0 || ignored != 0 {
        "partial"
    } else {
        "unknown"
    }
    .into();
    let mut diagnostics = Vec::new();
    if binding != "matched" {
        diagnostics.push(format!("math_inspect_log_run_{binding}"));
    }
    if limited {
        diagnostics.push("math_inspect_log_prefix_limit".into());
    }
    if tail != 0 {
        diagnostics.push("math_inspect_log_incomplete_tail".into());
    }
    journal["diagnostics"] = diagnostics.into();
    events
}

/// Contribution reporting uses only event identities and times. Read those
/// independently of unrelated, potentially non-scalar historical fields.
pub fn report_events(text: &str) -> Result<Value, String> {
    #[derive(serde::Deserialize)]
    struct Event<'a> {
        line: u64,
        #[serde(borrow)]
        data: HashMap<String, &'a RawValue>,
    }
    let events: Vec<Event> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut projected = Vec::new();
    for event in events {
        let mut data = serde_json::Map::new();
        for k in [
            "event",
            "runId",
            "problemReceiptDigest",
            "environmentDigest",
            "taskId",
            "taskDigest",
            "assignmentKey",
            "workerId",
            "seedCommit",
            "planVersion",
            "turnId",
            "threadId",
            "readyId",
            "receiptId",
            "snapshotCommit",
            "sourceDigest",
            "commit",
            "passed",
            "receiptIds",
            "deliveryId",
            "at",
            "frozenAt",
        ] {
            if let Some(raw) = event.data.get(k) {
                // Out-of-range numeric timestamps cannot be observed times.
                let value = match serde_json::from_str(raw.get()) {
                    Ok(v) => v,
                    Err(_) if matches!(k, "at" | "frozenAt") => Value::Null,
                    Err(e) => return Err(e.to_string()),
                };
                data.insert(k.to_owned(), value);
            }
        }
        projected.push(serde_json::json!({"line":event.line,"data":data}));
    }
    Ok(projected.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn complete_event_lines_keep_raw_fields_and_separate_prefix_coverage_from_identity() {
        let mut journal = json!({"status":"read", "truncated":false});
        let mut data = b"host message\n".to_vec();
        data.extend_from_slice(
            br#"{"event":"ready","runId":"old","runId":"current","n":1e400,"text":"\ud800"}"#,
        );
        data.extend_from_slice(b"\n\xff\n{");
        let events = indexed(&mut journal, &data, "current");
        assert!(events.contains(r#""line":2"#));
        assert!(events.contains(r#""n":1e400,"text":"\ud800""#));
        assert_eq!(journal["runBinding"], "matched");
        assert_eq!(journal["ignoredLines"], 2);
        assert_eq!(journal["incompleteTailBytes"], 1);
        assert_eq!(journal["coverage"], "partial");
    }
}
