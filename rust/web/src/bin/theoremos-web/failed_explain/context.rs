//! Build an explanation request from one saved Lean check and the reader's bounded questions.
use crate::ReadError;
use regex::Regex;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};

const BAD_INPUT: ReadError = ReadError::Http(400, "请检查问题、版本与 API Key。");
const NO_FAILED_CHECK: ReadError = ReadError::Http(409, "没有未通过的 Lean 检查可以解释。");
const QUESTION_LIMIT: usize = 2_000;
const ANSWER_LIMIT: usize = 6_000;
const TURN_LIMIT: usize = 5;

pub(super) const INSTRUCTIONS: &str = "You help a mathematician understand why one attempt at a Lean 4 proof was rejected by Lean.
Work only from the problem, the attempt's code and Lean's output given in the first message. If they do not show the cause, say so instead of guessing.
Explain the mathematical reason first, then the Lean detail behind the error, then the smallest change likely to fix it, with a short code snippet when it helps.
Never claim a suggested change compiles or that the proof is finished: nothing you write is checked by Lean.
Be brief. Answer in the language of the latest question.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    question: String,
    answer: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Input {
    pub(super) task_id: String,
    pub(super) commit: String,
    #[serde(default, deserialize_with = "present")]
    pub(super) task_version: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub(super) receipt_id: Option<String>,
    #[serde(default, deserialize_with = "timestamp")]
    pub(super) check_at: Option<u64>,
    #[serde(default)]
    pub(super) api_key: String,
    question: String,
    #[serde(default)]
    turns: Vec<Turn>,
}

fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<String>, D::Error> {
    String::deserialize(value).map(Some)
}

fn timestamp<'de, D: Deserializer<'de>>(value: D) -> Result<Option<u64>, D::Error> {
    let value = f64::deserialize(value)?;
    if !(0.0..=9_007_199_254_740_991.0).contains(&value) || value.fract() != 0.0 {
        return Err(serde::de::Error::custom("invalid check timestamp"));
    }
    Ok(Some(value as u64))
}

fn whitespace(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

fn fits(text: &str, limit: usize) -> bool {
    !text.is_empty() && text.encode_utf16().count() <= limit
}

impl Input {
    pub(super) fn parse(value: Value) -> Result<Self, ReadError> {
        let mut input: Self = serde_json::from_value(value).map_err(|_| BAD_INPUT)?;
        input.question = input.question.trim_matches(whitespace).to_owned();
        if !fits(&input.task_id, 200)
            || !(1..=128).contains(&input.commit.len())
            || !input
                .commit
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric())
            || input
                .task_version
                .as_ref()
                .is_some_and(|value| !fits(value, 200))
            || input
                .receipt_id
                .as_ref()
                .is_some_and(|value| !fits(value, 200))
            || (!input.api_key.is_empty()
                && (!(8..=4096).contains(&input.api_key.len())
                    || !input
                        .api_key
                        .bytes()
                        .all(|byte| (0x21..=0x7e).contains(&byte))))
            || !fits(&input.question, QUESTION_LIMIT)
            || input.turns.len() > TURN_LIMIT
            || input.turns.iter().any(|turn| {
                !fits(&turn.question, QUESTION_LIMIT) || !fits(&turn.answer, ANSWER_LIMIT)
            })
        {
            return Err(BAD_INPUT);
        }
        Ok(input)
    }
}

fn clip(text: &str, limit: usize) -> String {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        units += character.len_utf16();
        if units > limit {
            return format!("{}\n… (truncated)", &text[..index]);
        }
    }
    text.into()
}

fn fenced(text: &str, language: &str) -> String {
    let longest = text
        .as_bytes()
        .split(|byte| *byte != b'\x60')
        .map(<[u8]>::len)
        .max()
        .unwrap_or(0);
    let fence = "\x60".repeat(3.max(longest + 1));
    format!("{fence}{language}\n{text}\n{fence}")
}

fn feedback(detail: &Value) -> Option<String> {
    static MARKER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:DEEPSCIENTIST_(?:DECL|AXIOMS)_(?:BEGIN|END)_[0-9a-f]{16}|DS_(?:DECL_REFERENCES|PROOF_DEPENDENCIES)_[0-9a-f]{32}:[^\r\n\u{2028}\u{2029}]*)$").unwrap()
    });
    let mut notes = Vec::new();
    for check in detail["checks"]
        .as_array()?
        .iter()
        .filter(|check| check["record"]["passed"] != true)
    {
        let record = &check["record"];
        let name = record["theoremName"]
            .as_str()
            .or_else(|| check["taskId"].as_str())
            .unwrap_or_default();
        let status = record["status"].as_str().unwrap_or("failed");
        let mut parts = vec![format!("{name} ({status})")];
        let mut seen = HashSet::new();
        for field in ["error", "stdoutPreview", "stderrPreview"] {
            let Some(text) = record[field].as_str() else {
                continue;
            };
            let filtered;
            let text = if field == "error" {
                text
            } else {
                filtered = text
                    .split('\n')
                    .filter(|line| !MARKER.is_match(line.trim_matches(whitespace)))
                    .collect::<Vec<_>>()
                    .join("\n");
                &filtered
            };
            let text = text.trim_matches(whitespace);
            if !text.is_empty() && seen.insert(text.to_owned()) {
                parts.push(text.to_owned());
            }
        }
        notes.push(parts.join("\n"));
    }
    (!notes.is_empty()).then(|| clip(&notes.join("\n\n"), 12_000))
}

fn message(role: &str, kind: &str, text: &str) -> Value {
    json!({"type":"message","role":role,"content":[{"type":kind,"text":text}]})
}

pub(super) fn prompt(run: &Value, detail: &Value, input: &Input) -> Result<Vec<Value>, ReadError> {
    let feedback = feedback(detail).ok_or(NO_FAILED_CHECK)?;
    let source = clip(run["source"].as_str().unwrap_or_default(), 12_000);
    let task = clip(run["task"].as_str().unwrap_or_default(), 4_000);
    let mut context = vec![
        format!(
            "Problem, as given to the run (Lean, with \x60sorry\x60 where proofs go):\n{}",
            fenced(&source, "lean")
        ),
        format!("What the reader asked the run to do:\n{task}"),
    ];
    if let Some(objective) = detail["objective"]
        .as_str()
        .filter(|value| !value.is_empty())
    {
        let task = detail["taskId"].as_str().unwrap_or(&input.task_id);
        context.push(format!(
            "This attempt's task ({task}): {}",
            clip(objective, 1_000)
        ));
    }
    context.push(
        if let Some(source) = detail.get("source").filter(|source| source.is_object()) {
            let file = source["file"].as_str().unwrap_or_default();
            let code = clip(source["source"].as_str().unwrap_or_default(), 24_000);
            format!("The attempt ({file}):\n{}", fenced(&code, "lean"))
        } else {
            "The attempt's code was not recorded.".into()
        },
    );
    context.push(format!(
        "Lean's output for the attempt:\n{}",
        fenced(&feedback, "")
    ));
    let context = context.join("\n\n");
    let question = |index, text: &str| {
        let full;
        let text = if index == 0 {
            full = format!("{context}\n\nQuestion: {text}");
            &full
        } else {
            text
        };
        message("user", "input_text", text)
    };
    let mut messages = Vec::with_capacity(input.turns.len() * 2 + 1);
    for (index, turn) in input.turns.iter().enumerate() {
        messages.push(question(index, &turn.question));
        messages.push(message("assistant", "output_text", &turn.answer));
    }
    messages.push(question(input.turns.len(), &input.question));
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submitted() -> Value {
        json!({
            "taskId":"lemma-1","commit":"a123","checkAt":1000.0,
            "question":"  What change should I try?  ",
            "turns":[{"question":"Why did rfl fail?","answer":"The terms are not definitionally equal."}],
        })
    }

    #[test]
    fn explanation_projects_only_failed_checks_in_a_safe_fence() {
        let run =
            json!({"source":"theorem original : True := by sorry","task":"Prove the statement."});
        let detail = json!({
            "taskId":"lemma-1","objective":"Prove the proposed helper.",
            "source":{"file":"Submission.lean","source":"-- \x60\x60\x60\x60\n theorem helper : True := by sorry"},
            "checks":[
                {"taskId":"passed","record":{"passed":true,"stdoutPreview":"passed proof"}},
                {"taskId":"lemma-1","record":{
                    "theoremName":"helper","status":"failed","error":"error: rfl failed",
                    "stdoutPreview":"DEEPSCIENTIST_DECL_BEGIN_0123456789abcdef\nerror: rfl failed\nDEEPSCIENTIST_DECL_END_0123456789abcdef",
                    "stderrPreview":"DS_PROOF_DEPENDENCIES_0123456789abcdef0123456789abcdef:hidden\nremaining obligations",
                    "internal":"secret retained diagnostic",
                }},
            ],
        });
        let request = Input::parse(submitted()).unwrap();
        assert_eq!(request.check_at, Some(1000));
        let messages = prompt(&run, &detail, &request).unwrap();
        assert_eq!(messages.len(), 3);
        let first = messages[0]["content"][0]["text"].as_str().unwrap();
        assert!(first.contains("\x60\x60\x60\x60\x60lean\n-- \x60\x60\x60\x60\n"));
        assert!(first.contains("helper (failed)\nerror: rfl failed\nremaining obligations"));
        assert!(first.contains("Question: Why did rfl fail?"));
        assert!(!first.contains("DEEPSCIENTIST"));
        assert!(!first.contains("DS_PROOF_DEPENDENCIES"));
        assert!(!first.contains("passed proof"));
        assert!(!first.contains("secret retained diagnostic"));
        assert_eq!(messages[1]["content"][0]["type"], "output_text");
        assert_eq!(
            messages[2]["content"][0]["text"],
            "What change should I try?"
        );
        assert!(matches!(
            prompt(&run, &json!({"checks":[detail["checks"][0]]}), &request),
            Err(ReadError::Http(409, _))
        ));
    }

    #[test]
    fn version_and_history_reject_payloads_outside_the_contract() {
        for (field, value) in [
            ("taskVersion", Value::Null),
            ("checkAt", json!(9_007_199_254_740_992_u64)),
            ("receiptId", json!("")),
            ("feedback", json!("caller evidence")),
            ("question", json!("🟢".repeat(1001))),
            (
                "turns",
                json!(vec![json!({"question":"q","answer":"a"}); 6]),
            ),
        ] {
            let mut payload = submitted();
            payload[field] = value;
            assert!(
                matches!(Input::parse(payload), Err(ReadError::Http(400, _))),
                "{field}"
            );
        }
    }
}
