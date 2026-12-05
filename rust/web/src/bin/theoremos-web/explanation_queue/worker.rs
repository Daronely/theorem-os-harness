//! Validate messages from the explanation worker.
use crate::language_worker::{self, Language};
use regex::Regex;
use serde_json::Value;
use std::{path::Path, sync::LazyLock};
use tokio::sync::oneshot;

fn reason_valid(reason: &str) -> bool {
    reason
        .strip_prefix("explanation_")
        .or_else(|| reason.strip_prefix("informalization_"))
        .is_some_and(|code| {
            (1..=80).contains(&code.len())
                && code
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
}

fn checkpoint_valid(checkpoint: &Value) -> bool {
    static WORKSPACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\Abatches/[0-9]+/round-[0-9]+/(?:retry-[a-f0-9-]{36}/)?(?:write|audit-[A-Za-z0-9_-]{1,80}-[0-9]+)\z",
        )
        .unwrap()
    });
    let bounded = |object: &Value, field: &str, max: usize| {
        object[field]
            .as_str()
            .is_some_and(|value| value.len() <= max || value.encode_utf16().count() <= max)
    };
    checkpoint
        .as_object()
        .is_some_and(|object| object.len() == 4)
        && checkpoint["schema"] == "theorem-os.web-explanation-checkpoint.v1"
        && bounded(checkpoint, "state", 64_000_000)
        && bounded(checkpoint, "outline", 64_000_000)
        && checkpoint["workspaces"]
            .as_object()
            .is_some_and(|workspaces| {
                workspaces.iter().all(|(name, workspace)| {
                    WORKSPACE.is_match(name)
                        && workspace
                            .as_object()
                            .is_some_and(|object| object.len() == 4)
                        && bounded(workspace, "INPUT.json", 8_000_000)
                        && bounded(workspace, "ROLE.md", 1_000_000)
                        && bounded(workspace, "OUTPUT.schema.json", 1_000_000)
                        && bounded(workspace, "OUTPUT.json", 4_000_000)
                })
            })
}

fn worker_message(raw: &str) -> Option<Value> {
    let message: Value = serde_json::from_str(raw).ok()?;
    let fields = message.as_object()?;
    let valid = match message["type"].as_str()? {
        "progress" => {
            let progress = message["progress"].as_object()?;
            fields.len() == 2
                && progress.iter().all(|(name, value)| match name.as_str() {
                    "phase" => matches!(
                        value.as_str(),
                        Some(
                            "queued"
                                | "waiting_review"
                                | "preparing"
                                | "extracting"
                                | "writing"
                                | "auditing"
                                | "revising"
                                | "retrying"
                                | "finishing"
                        )
                    ),
                    "batches" | "approvedBatches" | "round" | "tokens" | "modelRequestFailures" => {
                        value.as_f64().is_some_and(|count| {
                            (0.0..=1e12).contains(&count) && count.fract() == 0.0
                        })
                    }
                    _ => false,
                })
                && progress.contains_key("phase")
        }
        "result" => match message["status"].as_str()? {
            "approved" => fields.len() == 3 && message["evidence"].is_object(),
            "exhausted" | "error" => {
                message["reason"].as_str().is_some_and(reason_valid)
                    && match fields.get("checkpoint") {
                        None => fields.len() == 3,
                        Some(checkpoint) => fields.len() == 4 && checkpoint_valid(checkpoint),
                    }
            }
            _ => false,
        },
        _ => false,
    };
    valid.then_some(message)
}

pub(super) async fn run(
    helper: &Path,
    image: &str,
    request: &Value,
    cancel: oneshot::Receiver<()>,
    on_message: impl FnMut(Value),
) -> Result<(), &'static str> {
    language_worker::run(
        Language::Explanation,
        helper,
        image,
        request,
        cancel,
        worker_message,
        on_message,
    )
    .await
}
