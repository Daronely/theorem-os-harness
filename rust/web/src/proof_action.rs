//! Validate the public action records produced by native and compatibility workers.
use serde_json::Value;
use sha2::{Digest, Sha256};
use theoremos_lean::configuration::canonical_json;

const COMMAND: usize = 8_192;
const TEXT: usize = 32_768;
const QUERY: usize = 400;
const NAME: usize = 200;
const LEAN_MESSAGE: usize = 2_000;
const LEAN_SOURCE: usize = 64 * 1024;
const ENCODED: usize = 1536 * 1024;
const SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn only(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.keys().all(|key| fields.contains(&key.as_str())))
}

fn optional(value: &Value, field: &str, validate: impl FnOnce(&Value) -> bool) -> bool {
    value.get(field).is_none_or(validate)
}

fn is_one_of(value: &Value, choices: &[&str]) -> bool {
    value.as_str().is_some_and(|text| choices.contains(&text))
}

fn short(value: &Value, limit: usize) -> bool {
    value
        .as_str()
        .is_some_and(|text| text.encode_utf16().count() <= limit)
}

fn nonempty(value: &Value, limit: usize) -> bool {
    value
        .as_str()
        .is_some_and(|text| !text.is_empty() && text.encode_utf16().count() <= limit)
}

fn short_fields(value: &Value, fields: &[(&str, usize)]) -> bool {
    fields
        .iter()
        .all(|(field, limit)| optional(value, field, |entry| short(entry, *limit)))
}

fn flag(value: &Value) -> bool {
    value.as_bool() == Some(true)
}

fn integer(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .filter(|number| number.fract() == 0.0 && number.abs() <= SAFE_INTEGER)
}

fn count(value: &Value) -> Option<f64> {
    integer(value).filter(|number| *number >= 0.0)
}

fn list(value: &Value, min: usize, max: usize, validate: impl FnMut(&Value) -> bool) -> bool {
    value
        .as_array()
        .is_some_and(|items| (min..=max).contains(&items.len()) && items.iter().all(validate))
}

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn digest(value: &Value) -> bool {
    value.as_str().is_some_and(|text| lower_hex(text, 64))
}

fn relative_path(value: &Value) -> bool {
    value.as_str().is_some_and(|text| {
        text.encode_utf16().count() <= 1_000
            && !text.contains(['\0', '\\'])
            && !matches!(text.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic())
            && text.split('/').all(|part| !matches!(part, "" | "." | ".."))
    })
}

fn evidence_ref(value: &Value) -> bool {
    match value.as_str().and_then(|text| text.split_once(':')) {
        Some(("research" | "delivery", hash)) => lower_hex(hash, 64),
        Some(("message", id)) => {
            let mut parts = id.split('-');
            [8, 4, 4, 4, 12]
                .into_iter()
                .all(|len| parts.next().is_some_and(|part| lower_hex(part, len)))
                && parts.next().is_none()
        }
        _ => false,
    }
}

fn diagnostic(value: &Value) -> bool {
    only(
        value,
        &["severity", "file", "line", "column", "text", "goalText"],
    ) && is_one_of(&value["severity"], &["error", "warning", "info"])
        && short(&value["text"], LEAN_MESSAGE)
        && short_fields(value, &[("file", 1_000), ("goalText", LEAN_MESSAGE)])
        && ["line", "column"]
            .into_iter()
            .all(|field| optional(value, field, |entry| integer(entry).is_some()))
}

fn artifact(value: &Value) -> bool {
    only(
        value,
        &["path", "digest", "sourceDigest", "environmentDigest"],
    ) && relative_path(&value["path"])
        && ["digest", "sourceDigest", "environmentDigest"]
            .into_iter()
            .all(|field| digest(&value[field]))
}

fn checked_source(lean: &Value, checked: &Value) -> bool {
    if !only(checked, &["file", "digest", "text", "artifact"]) || !relative_path(&checked["file"]) {
        return false;
    }
    let Some(text) = checked["text"]
        .as_str()
        .filter(|text| text.len() <= LEAN_SOURCE)
    else {
        return false;
    };
    checked["digest"] == format!("{:x}", Sha256::digest(text.as_bytes()))
        && lean["artifacts"].as_array().is_some_and(|artifacts| {
            artifacts.iter().any(|reference| {
                reference["digest"] == checked["artifact"]
                    && reference["sourceDigest"] == lean["sourceDigest"]
                    && reference["environmentDigest"] == lean["environmentDigest"]
            })
        })
}

fn lean_check(value: &Value) -> bool {
    only(
        value,
        &[
            "passed",
            "timedOut",
            "messages",
            "omittedMessages",
            "firstBlocking",
            "classification",
            "sourceDigest",
            "environmentDigest",
            "artifacts",
            "checkedSource",
            "candidate",
        ],
    ) && value["passed"].is_boolean()
        && optional(value, "timedOut", flag)
        && optional(value, "omittedMessages", |entry| integer(entry).is_some())
        && optional(value, "classification", |entry| {
            is_one_of(
                entry,
                &[
                    "success",
                    "lean",
                    "timeout",
                    "cancelled",
                    "source",
                    "infrastructure",
                    "tooling",
                    "usage",
                ],
            )
        })
        && optional(value, "firstBlocking", diagnostic)
        && optional(value, "sourceDigest", digest)
        && optional(value, "environmentDigest", digest)
        && list(&value["messages"], 0, 64, diagnostic)
        && optional(value, "artifacts", |entries| list(entries, 0, 16, artifact))
        && optional(value, "checkedSource", |checked| {
            checked_source(value, checked)
        })
        && optional(value, "candidate", |candidate| {
            value["checkedSource"].is_object()
                && only(candidate, &["ref", "solverRunId", "nativeRole"])
                && optional(candidate, "nativeRole", |role| {
                    is_one_of(role, &["lead", "member"])
                })
                && evidence_ref(&candidate["ref"])
                && nonempty(&candidate["solverRunId"], 128)
        })
}

fn lean_search(value: &Value) -> bool {
    list(value, 1, 8, |entry| {
        only(entry, &["query", "total", "names"])
            && short(&entry["query"], QUERY)
            && count(&entry["total"]).is_some()
            && list(&entry["names"], 0, 8, |name| short(name, NAME))
    })
}

fn declaration(value: &Value) -> bool {
    only(value, &["name", "installation"])
        && nonempty(&value["name"], NAME)
        && is_one_of(
            &value["installation"],
            &["installed-frozen", "not-installed"],
        )
}

fn library_action(value: &Value) -> bool {
    let identity = &value["library"];
    if !only(identity, &["id", "revision", "catalogDigest"])
        || !nonempty(&identity["id"], NAME)
        || !nonempty(&identity["revision"], NAME)
        || !digest(&identity["catalogDigest"])
    {
        return false;
    }
    let omitted = |field| optional(value, field, |entry| count(entry).is_some());
    match value["operation"].as_str() {
        Some("search") => {
            only(
                value,
                &[
                    "library",
                    "operation",
                    "query",
                    "goal",
                    "hits",
                    "namedReferences",
                    "omittedHits",
                    "omittedReferences",
                ],
            ) && short(&value["query"], QUERY)
                && optional(value, "goal", |entry| short(entry, QUERY))
                && list(&value["hits"], 0, 8, declaration)
                && list(&value["namedReferences"], 0, 8, declaration)
                && omitted("omittedHits")
                && omitted("omittedReferences")
        }
        Some("get") => {
            let source = &value["source"];
            let Some(offset) = count(&source["offset"]) else {
                return false;
            };
            only(value, &["library", "operation", "declaration", "source"])
                && declaration(&value["declaration"])
                && only(source, &["offset", "nextOffset", "complete"])
                && match source["complete"].as_bool() {
                    Some(true) => source.get("nextOffset").is_some_and(Value::is_null),
                    Some(false) => count(&source["nextOffset"]).is_some_and(|next| next > offset),
                    None => false,
                }
        }
        Some("request") => {
            only(
                value,
                &[
                    "library",
                    "operation",
                    "status",
                    "declarations",
                    "omittedDeclarations",
                ],
            ) && is_one_of(&value["status"], &["queued", "already-installed"])
                && list(&value["declarations"], 1, 8, declaration)
                && omitted("omittedDeclarations")
        }
        _ => false,
    }
}

fn intent(value: &Value) -> bool {
    only(value, &["type", "path", "query"])
        && is_one_of(&value["type"], &["read", "list", "search"])
        && short_fields(value, &[("path", 1_000), ("query", QUERY)])
}

fn change(value: &Value) -> bool {
    only(value, &["path", "change", "movedTo", "diff", "clipped"])
        && short(&value["path"], 1_000)
        && is_one_of(&value["change"], &["add", "delete", "update"])
        && short_fields(value, &[("movedTo", 1_000), ("diff", TEXT)])
        && optional(value, "clipped", flag)
}

pub(super) fn valid(action: &Value) -> bool {
    const FIELDS: &[&str] = &[
        "workerId",
        "itemId",
        "phase",
        "kind",
        "status",
        "command",
        "intents",
        "output",
        "outputClipped",
        "withheld",
        "exitCode",
        "durationMs",
        "lean",
        "found",
        "library",
        "changes",
        "omittedChanges",
        "text",
        "textClipped",
        "textSource",
        "query",
        "url",
        "tool",
        "arguments",
    ];
    let worker = &action["workerId"];
    if !only(action, FIELDS)
        || !worker.as_str().is_some_and(|worker| {
            (1..=64).contains(&worker.len())
                && worker
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        })
        || !nonempty(&action["itemId"], 200)
        || !is_one_of(&action["phase"], &["started", "completed"])
        || !is_one_of(
            &action["kind"],
            &[
                "command",
                "edit",
                "reasoning",
                "message",
                "plan",
                "search",
                "tool",
                "compaction",
            ],
        )
        || !is_one_of(
            &action["status"],
            &["running", "done", "failed", "declined"],
        )
    {
        return false;
    }
    optional(action, "textSource", |source| {
        matches!(
            (source.as_str(), action["kind"].as_str()),
            (Some("summary"), Some("reasoning")) | (Some("commentary"), Some("message"))
        )
    }) && short_fields(action, &[
        ("command", COMMAND), ("output", TEXT), ("text", TEXT), ("query", QUERY),
        ("url", QUERY), ("tool", 200), ("arguments", COMMAND),
    ]) && ["outputClipped", "withheld", "textClipped"]
        .into_iter()
        .all(|field| optional(action, field, flag))
        && ["exitCode", "durationMs", "omittedChanges"]
            .into_iter()
            .all(|field| optional(action, field, |entry| integer(entry).is_some()))
        && optional(action, "lean", lean_check)
        && optional(action, "found", lean_search)
        && optional(action, "library", |value| {
            action["kind"] == "command"
                && action["phase"] == "completed"
                && ["lean", "found", "output", "outputClipped", "withheld"]
                    .into_iter()
                    .all(|field| action.get(field).is_none())
                && library_action(value)
        })
        && optional(action, "intents", |entries| list(entries, 0, 8, intent))
        && optional(action, "changes", |entries| list(entries, 0, 20, change))
        // The canonical encoder shares JSON.stringify's number format and escaping.
        && canonical_json(action).encode_utf16().count() <= ENCODED
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn action() -> Value {
        json!({"workerId":"lead", "itemId":"action-1", "phase":"completed", "kind":"command", "status":"done"})
    }

    #[test]
    fn respects_javascript_lengths_and_optional_fields() {
        let mut value = action();
        value["itemId"] = json!("𐐀".repeat(100));
        value["durationMs"] = json!(-9_007_199_254_740_991.0);
        assert!(valid(&value));
        value["itemId"] = json!("𐐀".repeat(101));
        assert!(!valid(&value));
        value["itemId"] = json!("action-1");
        value["durationMs"] = json!(9_007_199_254_740_992_u64);
        assert!(!valid(&value));
        value["durationMs"] = json!(1);
        value["outputClipped"] = Value::Null;
        assert!(!valid(&value));
        value.as_object_mut().unwrap().shift_remove("outputClipped");
        value["changes"] = json!(vec![
            json!({"path":"file.lean", "change":"update", "diff":"\0".repeat(TEXT)});
            20
        ]);
        assert!(!valid(&value));
    }

    #[test]
    fn lean_checked_source_binds_its_text_and_artifact() {
        let mut value = action();
        let source = "theorem demo : True := trivial";
        let artifact = "a".repeat(64);
        let file_digest = format!("{:x}", Sha256::digest(source.as_bytes()));
        value["lean"] = json!({
            "passed":true, "messages":[], "sourceDigest":"b".repeat(64), "environmentDigest":"c".repeat(64),
            "artifacts":[{
                "path":".lake/diagnostics.json", "digest":artifact,
                "sourceDigest":"b".repeat(64), "environmentDigest":"c".repeat(64)
            }],
            "checkedSource":{"file":"Submission.lean", "text":source, "digest":file_digest, "artifact":artifact},
            "candidate":{"ref":"message:12345678-1234-1234-1234-123456789012", "solverRunId":"fixture"}
        });
        assert!(valid(&value));
        value["lean"]["checkedSource"]["text"] = json!("different text");
        assert!(!valid(&value));
        value["lean"]["checkedSource"]["text"] = json!(source);
        value["lean"]["artifacts"][0]["path"] = json!(".lake/../diagnostics.json");
        assert!(!valid(&value));
    }

    #[test]
    fn library_get_requires_bounded_metadata_and_explicit_end_offset() {
        let mut value = action();
        value["library"] = json!({
            "operation":"get", "library":{"id":"test", "revision":"pinned", "catalogDigest":"a".repeat(64)},
            "declaration":{"name":"Nat.add_comm", "installation":"installed-frozen"},
            "source":{"offset":0, "nextOffset":null, "complete":true}
        });
        assert!(valid(&value));
        value["output"] = json!("source must stay private");
        assert!(!valid(&value));
        value.as_object_mut().unwrap().shift_remove("output");
        value["library"]["source"]
            .as_object_mut()
            .unwrap()
            .shift_remove("nextOffset");
        assert!(!valid(&value));
    }
}
