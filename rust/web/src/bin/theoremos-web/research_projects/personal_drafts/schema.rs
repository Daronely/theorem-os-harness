//! Account draft save validation. The envelope and the saved value have separate parsers.
use super::{INVALID, ReadError, Value, key, known_kind};
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};

type Fields<'a> = &'a [(&'a str, Rule<'a>)];

enum Rule<'a> {
    Any,
    Bool,
    True,
    Text(usize),
    Trimmed(usize),
    Identifier,
    Key,
    Hash,
    Commit,
    Nonnegative,
    Integer,
    PositiveInteger,
    Utf8Text(usize),
    NullableText(usize),
    OneOf(&'a [&'a str]),
    Array(usize, &'a Rule<'a>),
    Object(Fields<'a>, Fields<'a>),
    Check(fn(&Value) -> bool),
}
use Rule::*;

impl Rule<'_> {
    fn accepts(&self, value: &Value) -> bool {
        match self {
            Any => true,
            Bool => value.is_boolean(),
            True => value == true,
            Text(max) => value.as_str().is_some_and(|s| text(s, *max)),
            Trimmed(max) => value.as_str().is_some_and(|s| trimmed(s, *max)),
            Identifier => value
                .as_str()
                .is_some_and(|s| !s.is_empty() && text(s, 200)),
            Key => value.as_str().is_some_and(key),
            Hash => value.as_str().is_some_and(|s| hexadecimal(s, &[64])),
            Commit => value.as_str().is_some_and(|s| hexadecimal(s, &[40, 64])),
            Nonnegative => value.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0),
            Integer => value.as_f64().is_some_and(|n| n >= 0.0 && n.fract() == 0.0),
            PositiveInteger => value.as_f64().is_some_and(|n| n > 0.0 && n.fract() == 0.0),
            Utf8Text(max) => value
                .as_str()
                .is_some_and(|s| s.len() <= *max && text(s, *max)),
            NullableText(max) => value.is_null() || Text(*max).accepts(value),
            OneOf(choices) => value.as_str().is_some_and(|s| choices.contains(&s)),
            Array(max, rule) => value.as_array().is_some_and(|items| {
                items.len() <= *max && items.iter().all(|item| rule.accepts(item))
            }),
            Object(required, optional) => value.as_object().is_some_and(|items| {
                required
                    .iter()
                    .all(|(name, rule)| items.get(*name).is_some_and(|item| rule.accepts(item)))
                    && items.iter().all(|(name, item)| {
                        required.iter().any(|(field, _)| name == field)
                            || optional
                                .iter()
                                .any(|(field, rule)| name == field && rule.accepts(item))
                    })
            }),
            Check(check) => check(value),
        }
    }
}

fn text(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max && !s.contains('\0')
}

fn trimmed(s: &str, max: usize) -> bool {
    let s = s.trim_matches(whitespace);
    !s.is_empty() && s.encode_utf16().count() <= max
}

fn hexadecimal(s: &str, lengths: &[usize]) -> bool {
    lengths.contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn utc_datetime(value: &Value) -> bool {
    static DATETIME: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T(?:[01][0-9]|2[0-3]):[0-5][0-9](?::[0-5][0-9](?:\.[0-9]+)?)?Z$").unwrap()
    });
    value.as_str().is_some_and(|s| {
        DATETIME.is_match(s) && chrono::NaiveDate::parse_from_str(&s[..10], "%Y-%m-%d").is_ok()
    })
}

fn draft_kind(value: &Value) -> bool {
    value.as_str().is_some_and(known_kind)
}

fn team_capacity(value: &Value) -> bool {
    Integer.accepts(value) && value.as_f64().is_some_and(|n| (2.0..=8.0).contains(&n))
}

fn module_id(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() <= 64
            && super::super::id(s)
            && !matches!(s, "__proto__" | "prototype" | "constructor")
    })
}

fn module_plan(value: &Value) -> bool {
    const MODULE: Rule<'static> = Object(
        &[
            ("id", Check(module_id)),
            ("name", Text(40)),
            ("slot", OneOf(&["M1", "M3", "M4", "M5"])),
            ("mode", OneOf(&["append", "replace"])),
            ("enabled", Bool),
            ("instructions", Utf8Text(4_000)),
        ],
        &[],
    );
    const PLAN: Rule<'static> = Object(
        &[
            (
                "scheduler",
                OneOf(&["plan", "critical-path", "continuation"]),
            ),
            ("context", OneOf(&["full", "essential"])),
            ("custom", Array(8, &MODULE)),
        ],
        &[],
    );
    if !PLAN.accepts(value) {
        return false;
    }
    let mut ids = HashSet::new();
    let mut bytes = 0;
    for module in value["custom"].as_array().unwrap() {
        if !ids.insert(module["id"].as_str().unwrap()) {
            return false;
        }
        bytes += module["instructions"].as_str().unwrap().len();
    }
    bytes <= 16_000
}

const SCOPE: Rule<'static> = Object(
    &[("kind", Check(draft_kind))],
    &[
        ("projectId", Key),
        ("statementVersionId", Key),
        ("runId", Key),
        ("taskId", Identifier),
        ("taskVersion", Identifier),
        ("commit", Commit),
        ("issueId", Key),
        ("issueRevision", Integer),
        ("sourceFeedbackId", Key),
        ("threadId", Key),
        ("purpose", OneOf(&["comment", "resubmit", "decision"])),
        ("draftKey", Key),
    ],
);
const SAVE: Rule<'static> = Object(
    &[
        ("requestId", Key),
        ("expectedRevision", Integer),
        ("scope", SCOPE),
        ("value", Any),
        ("summary", Text(200)),
        ("deviceId", Key),
        ("deviceName", Trimmed(80)),
        ("clientUpdatedAt", Check(utc_datetime)),
    ],
    &[],
);
const OBSERVATION: Rule<'static> = Object(&[("sequence", Integer), ("stateDigest", Hash)], &[]);
const TASK: Rule<'static> = Object(&[("id", Identifier), ("version", Identifier)], &[]);
const TARGET: Rule<'static> = Object(
    &[
        ("runId", Key),
        ("statementVersionId", Key),
        ("observationRef", OBSERVATION),
    ],
    &[("taskRef", TASK)],
);
const SOURCE: Rule<'static> = Object(
    &[
        ("taskId", Identifier),
        ("taskVersion", Identifier),
        ("commit", Commit),
        ("sourceDigest", Hash),
        ("environmentDigest", Hash),
        ("file", Text(512)),
        ("source", Text(128_000)),
        ("scope", OneOf(&["owned-file"])),
    ],
    &[(
        "dependencySources",
        Array(
            64,
            &Object(&[("file", Text(512)), ("source", Text(128_000))], &[]),
        ),
    )],
);
const CANDIDATE: Rule<'static> = Object(
    &[
        ("source", Text(128_000)),
        ("text", Text(8000)),
        ("edited", Bool),
        ("needsReview", Bool),
        ("baseSource", SOURCE),
        ("baseObservation", OBSERVATION),
    ],
    &[(
        "revisionOf",
        Object(
            &[
                ("feedbackId", Key),
                ("expectedRevision", Integer),
                (
                    "responses",
                    Array(
                        100,
                        &Object(&[("commentId", Key), ("text", Text(4000))], &[]),
                    ),
                ),
            ],
            &[],
        ),
    )],
);
const DISCUSSION: Rule<'static> = Object(
    &[
        ("text", Text(4000)),
        ("visibility", OneOf(&["members", "public"])),
        (
            "baseline",
            Object(
                &[],
                &[
                    ("statementVersionId", Key),
                    ("sourceDigest", Hash),
                    (
                        "context",
                        Object(
                            &[
                                ("runId", Key),
                                ("statementVersionId", Key),
                                ("observationRef", OBSERVATION),
                                ("taskRef", TASK),
                            ],
                            &[("commit", Commit), ("taskTitle", Text(1000))],
                        ),
                    ),
                ],
            ),
        ),
    ],
    &[],
);
const ISSUE: Rule<'static> = Object(
    &[("title", Text(200)), ("text", Text(4000))],
    &[
        ("target", TARGET),
        ("sourceFeedbackId", Key),
        ("statementVersionId", Key),
    ],
);
const ISSUE_REPLY: Rule<'static> = Object(
    &[
        ("text", Text(4000)),
        ("kind", OneOf(&["comment", "proposal"])),
        ("replyTo", Text(128)),
        ("proposalId", Text(128)),
        ("feedbackId", Text(128)),
        ("revision", Integer),
    ],
    &[],
);
const GUIDANCE: Rule<'static> = Object(
    &[("text", Text(4000)), ("observationRef", OBSERVATION)],
    &[("planVersion", Identifier)],
);

fn anchor(value: &Value) -> bool {
    match value["kind"].as_str() {
        Some("source") => Object(
            &[
                ("kind", OneOf(&["source"])),
                ("sourceDigest", Hash),
                ("file", Text(512)),
                ("startLine", PositiveInteger),
                ("endLine", PositiveInteger),
                ("quote", Text(64_000)),
            ],
            &[],
        )
        .accepts(value),
        Some("mathematics") => Object(
            &[
                ("kind", OneOf(&["mathematics"])),
                (
                    "field",
                    OneOf(&[
                        "objective",
                        "statement",
                        "premises",
                        "derivation",
                        "finding",
                        "feedback",
                    ]),
                ),
                ("fieldDigest", Hash),
                ("startOffset", Integer),
                ("endOffset", Integer),
                ("quote", Text(64_000)),
            ],
            &[],
        )
        .accepts(value),
        _ => false,
    }
}
const ANNOTATION: Rule<'static> = Object(
    &[("text", Text(4000)), ("observationRef", OBSERVATION)],
    &[("anchor", Check(anchor))],
);
const COMMENT: Rule<'static> = Object(&[("text", Text(4000))], &[]);
const DECISION: Rule<'static> = Object(
    &[
        ("text", Text(4000)),
        ("status", OneOf(&["", "accepted", "declined", "needs-info"])),
        ("evidence", Text(64_000)),
        ("planVersion", Text(128)),
        ("revision", Integer),
    ],
    &[],
);
const ENVIRONMENT: Rule<'static> = OneOf(&["standard", "mathlib"]);
const RESEARCH_EFFORT: Rule<'static> = OneOf(&["low", "high", "max"]);
const NATURAL: Rule<'static> = Object(
    &[
        ("mode", OneOf(&["natural"])),
        ("text", Text(32768)),
        (
            "settings",
            Object(
                &[
                    ("providerId", Text(64)),
                    ("model", Text(128)),
                    ("environment", ENVIRONMENT),
                    ("effort", RESEARCH_EFFORT),
                    ("participation", OneOf(&["guided", "automatic"])),
                    ("maxRunSeconds", Nonnegative),
                    ("maxTotalTokens", Nonnegative),
                    (
                        "research",
                        Object(
                            &[
                                ("maxRunSeconds", Nonnegative),
                                ("maxTotalTokens", Nonnegative),
                                ("maxTurns", Nonnegative),
                            ],
                            &[],
                        ),
                    ),
                ],
                &[
                    ("autoExplain", Bool),
                    ("explanationLanguage", OneOf(&["zh", "en"])),
                    ("researchEffort", RESEARCH_EFFORT),
                ],
            ),
        ),
    ],
    &[],
);

fn lean_problem(value: &Value, source_limit: usize) -> bool {
    Object(
        &[
            ("mode", OneOf(&["lean"])),
            (
                "draft",
                Object(
                    &[
                        ("providerId", Text(64)),
                        ("model", Text(128)),
                        ("source", Utf8Text(source_limit)),
                        ("task", Text(8000)),
                        ("maxTurns", Text(40)),
                        ("maxRunSeconds", Text(40)),
                        ("workers", Text(40)),
                        (
                            "effort",
                            OneOf(&["none", "low", "medium", "high", "xhigh", "max"]),
                        ),
                        ("environment", ENVIRONMENT),
                        ("coordination", OneOf(&["cooperative", "independent"])),
                        ("templateId", Text(64)),
                    ],
                    &[
                        ("maxTotalTokens", Text(40)),
                        ("planApproval", True),
                        ("researchMode", OneOf(&["legacy", "skill"])),
                        ("skillLoading", OneOf(&["native", "file"])),
                        ("nativeTeamCapacity", Check(team_capacity)),
                        ("nativeTeamPreferredProfiles", Array(256, &Trimmed(100))),
                        ("modulePlan", Check(module_plan)),
                        ("knowledgeDigest", NullableText(256)),
                        (
                            "sharedProofOrigin",
                            Object(
                                &[("readingId", Key), ("title", Text(500)), ("digest", Hash)],
                                &[],
                            ),
                        ),
                        (
                            "classicOrigin",
                            Object(
                                &[("id", Key), ("title", Text(500)), ("sourceSha256", Hash)],
                                &[],
                            ),
                        ),
                        (
                            "libraryProposalOrigin",
                            Object(
                                &[
                                    ("projectId", Key),
                                    ("feedbackId", Key),
                                    ("trialDigest", Hash),
                                ],
                                &[],
                            ),
                        ),
                    ],
                ),
            ),
        ],
        &[(
            "libraries",
            Array(
                64,
                &Object(
                    &[("assetId", Key), ("version", Text(64))],
                    &[("digest", Hash)],
                ),
            ),
        )],
    )
    .accepts(value)
}

// JSON.parse gives Zod a JS number even when the JSON used a whole-number
// decimal spelling. Store those numbers as integers when representable so
// equality checks and as_u64 lookups agree with records written by Node.
fn normalize_integers(value: &mut Value) {
    match value {
        Value::Object(fields) => fields.values_mut().for_each(normalize_integers),
        Value::Array(items) => items.iter_mut().for_each(normalize_integers),
        Value::Number(number) => {
            if let Some(n) = number.as_f64()
                && n >= 0.0
                && n.fract() == 0.0
                && n < u64::MAX as f64
            {
                *number = (n as u64).into();
            }
        }
        _ => {}
    }
}

pub(super) fn save(input: &mut Value, source_limit: usize) -> Result<Value, ReadError> {
    if !SAVE.accepts(input) {
        return Err(INVALID);
    }
    let raw = &input["value"];
    let valid = match input["scope"]["kind"].as_str() {
        Some("problem") if raw["mode"] == "lean" => lean_problem(raw, source_limit),
        Some("problem") => NATURAL.accepts(raw),
        Some("candidate") => CANDIDATE.accepts(raw),
        Some("discussion") => DISCUSSION.accepts(raw),
        Some("issue") => ISSUE.accepts(raw),
        Some("issue-reply") => ISSUE_REPLY.accepts(raw),
        Some("guidance") => GUIDANCE.accepts(raw),
        Some("annotation") => ANNOTATION.accepts(raw),
        Some("review") if input["scope"]["purpose"] == "decision" => DECISION.accepts(raw),
        Some("annotation-reply" | "review") => COMMENT.accepts(raw),
        _ => false,
    };
    if !valid {
        return Err(INVALID);
    }
    let mut value = raw.clone();
    if let Some(profiles) = value
        .get_mut("draft")
        .and_then(|draft| draft.get_mut("nativeTeamPreferredProfiles"))
        .and_then(Value::as_array_mut)
    {
        for profile in profiles {
            *profile = Value::String(profile.as_str().unwrap().trim_matches(whitespace).into());
        }
    }
    if canonical_json(&value).len() > 1_000_000 {
        return Err(ReadError::Http(400, "账号草稿过大，请减少附带源码。"));
    }
    let device = input["deviceName"]
        .as_str()
        .unwrap()
        .trim_matches(whitespace)
        .to_owned();
    input["deviceName"] = Value::String(device);
    normalize_integers(&mut input["scope"]);
    normalize_integers(&mut input["expectedRevision"]);
    normalize_integers(&mut value);
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::digest;
    use serde_json::json;

    fn legacy_lean_save() -> Value {
        let module = |id| {
            json!({
                "id": id, "name": "", "slot": "M1", "mode": "replace", "enabled": true, "instructions": ""
            })
        };
        json!({
            "requestId": "save-legacy-1",
            "expectedRevision": 1.0,
            "scope": {"kind": "problem", "draftKey": "lean-draft"},
            "value": {
                "mode": "lean",
                "draft": {
                    "providerId": "local", "model": "", "source": "theorem t : True := trivial",
                    "task": "", "maxTurns": "", "maxRunSeconds": "", "workers": "", "effort": "high",
                    "environment": "mathlib", "coordination": "independent", "templateId": "",
                    "nativeTeamCapacity": 2,
                    "nativeTeamPreferredProfiles": ["\u{feff} algebra \u{3000}", "\u{85}"],
                    "modulePlan": {
                        "scheduler": "plan", "context": "full", "custom": [module("first"), module("second")]
                    }
                }
            },
            "summary": "",
            "deviceId": "sample-device",
            "deviceName": "\u{feff} Laptop \u{3000}",
            "clientUpdatedAt": "2024-02-29T03:04Z"
        })
    }

    #[test]
    fn legacy_retry_hash_uses_raw_preferences_but_the_saved_value_uses_trimmed_preferences() {
        let mut input = legacy_lean_save();
        let value = save(&mut input, 128 * 1024).unwrap();
        assert_eq!(input["deviceName"], "Laptop");
        assert_eq!(input["expectedRevision"].as_u64(), Some(1));
        assert_eq!(
            value["draft"]["nativeTeamPreferredProfiles"],
            json!(["algebra", "\u{85}"])
        );
        // Produced with the TypeScript save envelope, canonicalMathJson and SHA-256.
        assert_eq!(
            digest(&canonical_json(&input)),
            "664095ba88579ec26d593c06a78ed4d41fd05c288cd8a810040176d55cc43e5e"
        );
    }

    #[test]
    fn legacy_save_enforces_strict_fields_utc_timestamps_and_utf8_limits() {
        let mut input = legacy_lean_save();
        input["value"]["draft"]["source"] = json!("αβ");
        input["clientUpdatedAt"] = json!("0000-02-29T03:04:59.123456789123Z");
        assert!(save(&mut input.clone(), 4).is_ok());
        assert!(save(&mut input.clone(), 3).is_err());

        let mut invalid_date = input.clone();
        invalid_date["clientUpdatedAt"] = json!("2023-02-29T03:04Z");
        assert!(save(&mut invalid_date, 4).is_err());

        let mut extra_field = input.clone();
        extra_field["value"]["draft"]["modulePlan"]["custom"][0]["extra"] = json!(true);
        assert!(save(&mut extra_field, 4).is_err());

        let mut duplicate_id = input.clone();
        duplicate_id["value"]["draft"]["modulePlan"]["custom"][1]["id"] = json!("first");
        assert!(save(&mut duplicate_id, 4).is_err());

        input["value"]["draft"]["modulePlan"]["custom"][0]["instructions"] =
            json!("α".repeat(2001));
        assert!(save(&mut input, 4).is_err());
    }
}
