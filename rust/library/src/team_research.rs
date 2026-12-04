//! Freeze advisory member notes from the commit recorded at a stopped writer's checkpoint.
use crate::{catalog, io};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::configuration::{canonical, canonical_json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Checkpoint {
    pub directory: PathBuf,
    pub worktree: PathBuf,
    pub run_id: String,
    pub environment_digest: String,
    pub problem_receipt_digest: String,
    pub agent_id: String,
    pub task_id: String,
    pub commit: String,
    pub summary: String,
    pub status: String,
}

fn oid(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && catalog::hex(text)
}

async fn notes(worktree: &Path, commit: &str) -> Result<Value, String> {
    const SOURCE: &str = "math_agent_team_research_source_unavailable";
    let root = worktree.to_str().ok_or("math_path_invalid")?;
    let env = HashMap::from([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
        ("GIT_ALLOW_PROTOCOL".into(), String::new()),
    ]);
    let git = |args: Vec<String>| {
        let env = &env;
        async move {
            let result =
                theoremos_solver::git::run(root, &args, env, &[], 0, Duration::from_secs(30)).await;
            if result.error.is_some() || !result.status.is_some_and(|s| s.success()) {
                return Err(SOURCE);
            }
            Ok(result.stdout)
        }
    };
    let args = |args: &[&str]| args.iter().map(|s| (*s).to_owned()).collect();
    if git(args(&["cat-file", "-t", commit])).await? != b"commit\n" {
        return Err("math_agent_team_research_commit_invalid".into());
    }
    let entry = git(args(&[
        "ls-tree",
        "--full-tree",
        "-z",
        commit,
        "--",
        "RESEARCH.md",
    ]))
    .await?;
    if entry.is_empty() {
        return Ok(Value::Null);
    }
    let blob = std::str::from_utf8(&entry)
        .ok()
        .and_then(|line| {
            let (mode, rest) = line.split_once(" blob ")?;
            let hash = rest.strip_suffix("\tRESEARCH.md\0")?;
            (matches!(mode, "100644" | "100755") && oid(hash)).then_some(hash)
        })
        .ok_or("math_agent_team_research_notes_not_regular_file")?;
    let text = String::from_utf8(git(args(&["cat-file", "blob", blob])).await?)
        .map_err(|_| "math_agent_team_research_notes_invalid_utf8")?;
    Ok(json!({"file":"RESEARCH.md","sha256":catalog::hash(&text),"bytes":text.len(),"text":text}))
}

fn publish(path: &Path, text: &str) -> Result<(), Box<dyn std::error::Error>> {
    let directory = path.parent().ok_or("math_path_invalid")?;
    let verify = || -> Result<(), Box<dyn std::error::Error>> {
        if io::bytes(path, usize::MAX)? != text.as_bytes() {
            return Err("math_agent_team_research_artifact_changed".into());
        }
        if path.symlink_metadata()?.mode() & 0o777 != 0o400 {
            return Err("math_agent_team_research_artifact_not_frozen".into());
        }
        Ok(())
    };
    canonical(path)?;
    if path.try_exists()? {
        return verify();
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)?;
    let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o400))?;
    tmp.as_file().sync_all()?;
    match tmp.persist_noclobber(path) {
        Ok(_) => crate::author::sync(directory)?,
        Err(e) if e.error.kind() == ErrorKind::AlreadyExists => verify()?,
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

pub async fn save(checkpoint: Checkpoint) -> Result<Value, String> {
    let c = checkpoint;
    if !oid(&c.commit)
        || c.run_id.is_empty()
        || c.task_id.is_empty()
        || !catalog::digest(&c.environment_digest)
        || !catalog::digest(&c.problem_receipt_digest)
        || !(1..=64).contains(&c.agent_id.len())
        || !c
            .agent_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || !matches!(
            c.status.as_str(),
            "completed" | "interrupted" | "failed" | "cancelled" | "paused"
        )
    {
        return Err("math_agent_team_research_artifact_invalid".into());
    }
    canonical(&c.worktree)?;
    canonical(&c.directory)?;
    if c.directory.starts_with(&c.worktree) {
        return Err("math_agent_team_research_evidence_inside_source_workspace".into());
    }
    let notes = notes(&c.worktree, &c.commit).await?;
    let mut record = json!({"schema":"theorem-os.agent-team-research-artifact.v1","runId":c.run_id,
        "environmentDigest":c.environment_digest,"problemReceiptDigest":c.problem_receipt_digest,
        "agentId":c.agent_id,"taskId":c.task_id,"commit":c.commit,"summary":c.summary,"status":c.status,
        "advisory":true,"originalProblemAcceptance":"not-assessed","notes":notes});
    let id = catalog::hash(&canonical_json(&record));
    let file = c.directory.join(format!("{id}.json"));
    record["id"] = json!(id);
    publish(&file, &canonical_json(&record)).map_err(|e| e.to_string())?;
    Ok(json!({"id":id,"agentId":c.agent_id,"taskId":c.task_id,"commit":c.commit,"path":file}))
}
