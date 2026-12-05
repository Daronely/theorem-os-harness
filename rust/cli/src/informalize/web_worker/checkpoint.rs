use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    fs::{DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
    sync::LazyLock,
};
use theoremos_library::{formal_eval::frozen, informalization::read_run_state, io};
use theoremos_solver::archive::diagnostic;

const CHECKPOINT_SCHEMA: &str = "theorem-os.web-explanation-checkpoint.v1";
const MAX_CHECKPOINT_BYTES: usize = 32 * 1024 * 1024 - 1024;
const MAX_STATE_BYTES: usize = 64_000_000;
const MAX_INPUT_BYTES: usize = 8_000_000;
const MAX_ROLE_BYTES: usize = 1_000_000;
const MAX_OUTPUT_BYTES: usize = 4_000_000;
static WORKSPACE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"\Abatches/[0-9]+/round-[0-9]+/(?:retry-[a-f0-9-]{36}/)?(?:write|audit-[A-Za-z0-9_-]{1,80}-[0-9]+)\z",
    )
    .unwrap()
});

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    schema: String,
    state: String,
    outline: String,
    workspaces: BTreeMap<String, Role>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Role {
    #[serde(rename = "INPUT.json")]
    input: String,
    #[serde(rename = "ROLE.md")]
    instructions: String,
    #[serde(rename = "OUTPUT.schema.json")]
    schema: String,
    #[serde(rename = "OUTPUT.json")]
    output: String,
}

impl Role {
    fn read(workspace: &Path) -> Result<Self, String> {
        Ok(Self {
            input: io::text(&workspace.join("INPUT.json"), MAX_INPUT_BYTES)?,
            instructions: io::text(&workspace.join("ROLE.md"), MAX_ROLE_BYTES)?,
            schema: io::text(&workspace.join("OUTPUT.schema.json"), MAX_ROLE_BYTES)?,
            output: io::text(&workspace.join("OUTPUT.json"), MAX_OUTPUT_BYTES)?,
        })
    }

    fn files(&self) -> [(&'static str, &str, usize); 4] {
        [
            ("INPUT.json", &self.input, MAX_INPUT_BYTES),
            ("ROLE.md", &self.instructions, MAX_ROLE_BYTES),
            ("OUTPUT.schema.json", &self.schema, MAX_ROLE_BYTES),
            ("OUTPUT.json", &self.output, MAX_OUTPUT_BYTES),
        ]
    }
}

pub(super) fn restore(
    directory: &Path,
    request_digest: &str,
    checkpoint: &Checkpoint,
) -> Result<bool, String> {
    let Ok(identity) = serde_json::from_str::<Value>(&checkpoint.state) else {
        return Ok(false);
    };
    if identity["requestDigest"] != request_digest || identity["status"] != "stopped" {
        return Ok(false);
    }
    if checkpoint.schema != CHECKPOINT_SCHEMA
        || checkpoint.state.len() > MAX_STATE_BYTES
        || checkpoint.outline.len() > MAX_STATE_BYTES
        || checkpoint.workspaces.iter().any(|(relative, role)| {
            !WORKSPACE.is_match(relative)
                || role
                    .files()
                    .into_iter()
                    .any(|(_, contents, limit)| contents.len() > limit)
        })
    {
        return Err("informalization_checkpoint_invalid".into());
    }
    let directory = io::resolve(directory)?;
    for (relative, role) in &checkpoint.workspaces {
        let workspace = io::resolve(&directory.join(relative))?;
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&workspace)
            .map_err(|error| error.to_string())?;
        for (name, contents, _) in role.files() {
            frozen(&workspace.join(name), contents)?;
        }
    }
    frozen(&directory.join("outline.json"), &checkpoint.outline)?;
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("state.json"))
        .and_then(|mut file| {
            file.write_all(checkpoint.state.as_bytes())?;
            file.sync_all()
        })
        .map_err(|error| error.to_string())?;
    Ok(true)
}

pub(super) fn capture(directory: &Path, key: &str) -> Result<Option<Checkpoint>, String> {
    let Some(mut state) = read_run_state(directory)? else {
        return Ok(None);
    };
    if state["status"] != "stopped" || state["outline"]["file"] != "outline.json" {
        return Ok(None);
    }
    let outline = io::text(
        &io::resolve(&directory.join("outline.json"))?,
        MAX_STATE_BYTES,
    )?;
    let batch = state["batches"]
        .as_array()
        .and_then(|batches| {
            batches
                .iter()
                .find(|batch| batch["open"] == true && batch["status"] == "pending")
        })
        .map(|batch| (batch["index"].clone(), batch["rounds"].clone()));
    let quoted_key = serde_json::to_string(key).map_err(|error| error.to_string())?;
    let escaped_key = &quoted_key[1..quoted_key.len() - 1];
    let contains_key = |text: &str| text.contains(key) || text.contains(escaped_key);
    if contains_key(&outline) {
        return Ok(None);
    }
    let mut workspaces = BTreeMap::new();
    let mut contents_bytes = outline.len();
    let sessions = state["sessions"]
        .as_array_mut()
        .ok_or("informalization_state_invalid")?;
    for session in sessions {
        redact_session(session);
        let Some((index, rounds)) = &batch else {
            continue;
        };
        if session["batch"] != *index
            || session["round"] != *rounds
            || session["turnId"].as_str().is_none_or(str::is_empty)
            || session["outputDigest"].as_str().is_none_or(str::is_empty)
            || !matches!(session["status"].as_str(), Some("completed" | "submitted"))
        {
            continue;
        }
        let relative = session["workspace"]
            .as_str()
            .filter(|relative| WORKSPACE.is_match(relative))
            .ok_or("informalization_checkpoint_invalid")?;
        if workspaces.contains_key(relative) {
            continue;
        }
        let role = Role::read(&io::resolve(&directory.join(relative))?)?;
        for (_, contents, _) in role.files() {
            contents_bytes += contents.len();
            if contents_bytes > MAX_CHECKPOINT_BYTES || contains_key(contents) {
                return Ok(None);
            }
        }
        workspaces.insert(relative.to_owned(), role);
    }
    let state = serde_json::to_string(&state).map_err(|error| error.to_string())?;
    if contents_bytes + state.len() > MAX_CHECKPOINT_BYTES || contains_key(&state) {
        return Ok(None);
    }
    let checkpoint = Checkpoint {
        schema: CHECKPOINT_SCHEMA.into(),
        state,
        outline,
        workspaces,
    };
    let serialized = serde_json::to_string(&checkpoint).map_err(|error| error.to_string())?;
    Ok(
        (serialized.len() <= MAX_CHECKPOINT_BYTES && !serialized.contains(escaped_key))
            .then_some(checkpoint),
    )
}

fn redact_session(session: &mut Value) {
    let failure = diagnostic(&session["failureDiagnostic"]);
    if let Some(failure) = failure {
        session["failureDiagnostic"] = failure;
    } else if let Some(session) = session.as_object_mut() {
        session.shift_remove("failureDiagnostic");
    }
    let usage = [
        "totalTokens",
        "inputTokens",
        "outputTokens",
        "cachedInputTokens",
        "reasoningOutputTokens",
    ]
    .into_iter()
    .filter_map(|name| {
        let count = session["usage"][name].as_f64()?;
        (count.fract() == 0. && (0. ..=9_007_199_254_740_991.).contains(&count))
            .then(|| (name.to_owned(), Value::from(count as u64)))
    })
    .collect::<Map<_, _>>();
    session["usage"] = usage.into();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    #[test]
    fn captures_only_resumable_roles_and_rejects_credentials() -> Result<(), String> {
        let map = |error: std::io::Error| error.to_string();
        let source = tempfile::tempdir().map_err(map)?;
        let target = tempfile::tempdir().map_err(map)?;
        let digest = "a".repeat(64);
        let relative = "batches/0/round-2/retry-abcdef01-2345-6789-abcd-ef0123456789/write";
        let session = json!({
            "role":"write", "batch":0, "round":2, "attempt":1, "turnId":"turn", "status":"completed",
            "inputDigest":digest, "outputDigest":digest, "model":"fixture", "effort":"high",
            "configurationDigest":digest, "roleContract":{"roleInstructionsSha256":digest,"outputSchemaSha256":digest},
            "workspace":relative, "failureDiagnostic":{"code":"arbitrary-text"}, "turns":1,
            "usage":{"totalTokens":10,"inputTokens":-1,"unbounded":999},
            "usageAccounting":{"startedTurns":1,"reportedTurns":1,"pending":false,"incomplete":false},
        });
        let mut previous = session.clone();
        previous["round"] = 1.into();
        previous["workspace"] = "batches/0/round-1/write".into();
        let state = json!({
            "schema":"theorem-os.informalization-state.v1", "requestDigest":digest,
            "environmentDigest":digest, "profileDigest":digest, "status":"stopped",
            "outline":{"file":"outline.json","digest":digest}, "elapsedMs":10,
            "batches":[{"index":0,"declarations":["example"],"status":"pending","rounds":2,"open":true}],
            "sessions":[previous,session],
        });
        fs::write(source.path().join("state.json"), state.to_string()).map_err(map)?;
        fs::write(source.path().join("outline.json"), "{}").map_err(map)?;
        let workspace = source.path().join(relative);
        fs::create_dir_all(&workspace).map_err(map)?;
        for name in ["INPUT.json", "ROLE.md", "OUTPUT.schema.json", "OUTPUT.json"] {
            fs::write(workspace.join(name), "fixture").map_err(map)?;
        }

        let key = "fixture-key-\"";
        let checkpoint = capture(source.path(), key)?.expect("resumable checkpoint");
        assert_eq!(checkpoint.workspaces.keys().collect::<Vec<_>>(), [relative]);
        assert!(!restore(target.path(), "different", &checkpoint)?);
        assert!(restore(target.path(), &digest, &checkpoint)?);
        let restored = read_run_state(target.path())?.expect("restored state");
        assert_eq!(restored["sessions"][1]["usage"], json!({"totalTokens":10}));
        assert!(restored["sessions"][1].get("failureDiagnostic").is_none());
        assert!(target.path().join(relative).join("OUTPUT.json").is_file());

        fs::write(
            workspace.join("OUTPUT.json"),
            json!({"proof":key}).to_string(),
        )
        .map_err(map)?;
        assert!(capture(source.path(), key)?.is_none());
        Ok(())
    }
}
