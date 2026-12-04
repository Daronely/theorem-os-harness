//! Schedule a stopped member's pending tasks and manage its independent source repository.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub stopped: bool,
    pub tasks: Vec<String>,
    pub budget: String,
    pub turns_left: bool,
    pub time_left: bool,
}
/// A blocked budget pauses the first queued assignment even when time has also expired.
pub fn next_member(m: Member) -> Value {
    if !m.stopped
        && let Some(index) = m.tasks.iter().position(|t| t == "queued")
    {
        let reason = match m.budget.as_str() {
            "unlimited" | "available" if !m.turns_left => Some("math_team_total_turn_limit"),
            "unlimited" | "available" if m.time_left => {
                return json!({"index":index,"action":"dispatch"});
            }
            "unlimited" | "available" => None,
            "usage-unavailable" => Some("math_model_usage_unavailable"),
            _ => Some("math_total_token_limit"),
        };
        if let Some(reason) = reason {
            return json!({"index":index,"action":"pause","reason":reason});
        }
    }
    json!({"action":"stop"})
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Workspace {
    Prepare {
        source_worktree: PathBuf,
        worktree: PathBuf,
        seed_commit: String,
        migration_directory: PathBuf,
    },
    Archive {
        directory: PathBuf,
        source: PathBuf,
        commits: Vec<String>,
    },
    Import {
        source: PathBuf,
        target: PathBuf,
        commit: String,
    },
}
fn directory(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    Ok(())
}
fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "math_path_invalid".into())
}
fn valid_commit(hash: &str) -> bool {
    matches!(hash.len(), 40 | 64)
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
async fn git(path: &Path, args: &[&str]) -> Result<String> {
    let mut env = std::env::vars().collect::<std::collections::HashMap<_, _>>();
    env.insert("GIT_NO_REPLACE_OBJECTS".into(), "1".into());
    let argv = ["-c", "core.hooksPath=/dev/null"]
        .into_iter()
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let out = crate::git::run(
        text(path)?,
        &argv,
        &env,
        &[],
        1024 * 1024,
        Duration::from_secs(30),
    )
    .await;
    if !out.status.is_some_and(|s| s.success()) || out.error.is_some() {
        return Err(format!("math_git_failed:{}", args[0]).into());
    }
    Ok(String::from_utf8(out.stdout)?.trim().into())
}
async fn import(source: &Path, target: &Path, commit: &str) -> Result<()> {
    theoremos_lean::configuration::canonical(source)?;
    theoremos_lean::configuration::canonical(target)?;
    if !valid_commit(commit) {
        return Err("math_agent_team_source_commit_invalid".into());
    }
    git(
        target,
        &[
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-recurse-submodules",
            text(source)?,
            commit,
        ],
    )
    .await?;
    if git(target, &["rev-parse", &format!("{commit}^{{commit}}")]).await? != commit {
        return Err("math_agent_team_source_commit_changed".into());
    }
    Ok(())
}
async fn init(source: &Path, target: &Path, bare: bool) -> Result<()> {
    directory(target)?;
    let format = format!(
        "--object-format={}",
        git(source, &["rev-parse", "--show-object-format"]).await?
    );
    let mut args = vec!["init", "--quiet", &format];
    if bare {
        args.push("--bare");
    }
    git(target, &args).await?;
    Ok(())
}
async fn excludes(source: &Path, metadata: &Path) -> Result<()> {
    let from = PathBuf::from(
        git(
            source,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "info/exclude",
            ],
        )
        .await?,
    );
    if from.try_exists()? {
        fs::copy(from, metadata.join("info/exclude"))?;
    }
    Ok(())
}
async fn prepare(source: &Path, target: &Path, seed: &str, migrations: &Path) -> Result<()> {
    for path in [source, target, migrations] {
        theoremos_lean::configuration::canonical(path)?;
    }
    if migrations.starts_with(target) || target == source || !valid_commit(seed) {
        return Err("math_agent_team_source_workspace_invalid".into());
    }
    directory(target)?;
    let metadata = target.join(".git");
    let stage = migrations.join(format!("{:x}", Sha256::digest(text(target)?)));
    let repo = stage.join("repository");
    let replacement = repo.join(".git");
    let previous = stage.join("linked.git");
    for path in [&stage, &metadata, &previous, &replacement] {
        theoremos_lean::configuration::canonical(path)?;
    }
    if !metadata.try_exists()? && previous.try_exists()? && replacement.try_exists()? {
        fs::rename(&replacement, &metadata)?;
    }
    if metadata.is_dir() {
        let common = git(
            target,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?;
        if text(&metadata)? != common || metadata.join("objects/info/alternates").try_exists()? {
            return Err("math_agent_team_source_repository_not_independent".into());
        }
        git(target, &["merge-base", "--is-ancestor", seed, "HEAD"]).await?;
        return Ok(());
    }
    if !metadata.try_exists()? {
        init(source, target, false).await?;
        import(source, target, seed).await?;
        git(target, &["checkout", "--quiet", "--detach", seed]).await?;
        return excludes(source, &metadata).await;
    }
    let head = git(target, &["rev-parse", "HEAD"]).await?;
    git(target, &["merge-base", "--is-ancestor", seed, &head]).await?;
    let old = PathBuf::from(
        git(
            target,
            &["rev-parse", "--path-format=absolute", "--git-dir"],
        )
        .await?,
    );
    let common = PathBuf::from(
        git(
            target,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .await?,
    );
    let registrations = common.join("worktrees");
    theoremos_lean::configuration::canonical(&old)?;
    if old.parent() != Some(&registrations)
        || fs::read_to_string(old.join("gitdir"))?.trim() != text(&metadata)?
    {
        return Err("math_agent_team_source_worktree_registration_invalid".into());
    }
    if stage.try_exists()? {
        fs::remove_dir_all(&stage)?;
    }
    init(target, &repo, false).await?;
    import(target, &repo, &head).await?;
    git(&repo, &["update-ref", "--no-deref", "HEAD", &head]).await?;
    git(&repo, &["read-tree", &head]).await?;
    excludes(target, &replacement).await?;
    fs::rename(&metadata, &previous)?;
    if let Err(e) = fs::rename(replacement, &metadata) {
        fs::rename(previous, &metadata)?;
        return Err(e.into());
    }
    fs::remove_dir_all(old)?;
    fs::remove_dir_all(stage)?;
    Ok(())
}
pub async fn workspace(request: Workspace) -> Result<()> {
    match request {
        Workspace::Prepare {
            source_worktree,
            worktree,
            seed_commit,
            migration_directory,
        } => {
            prepare(
                &source_worktree,
                &worktree,
                &seed_commit,
                &migration_directory,
            )
            .await
        }
        Workspace::Import {
            source,
            target,
            commit,
        } => import(&source, &target, &commit).await,
        Workspace::Archive {
            directory,
            source,
            commits,
        } => {
            theoremos_lean::configuration::canonical(&directory)?;
            theoremos_lean::configuration::canonical(&source)?;
            if !directory.try_exists()? {
                init(&source, &directory, true).await?;
            }
            let mut archived = HashSet::new();
            for commit in commits {
                if !archived.insert(commit.clone()) {
                    continue;
                }
                import(&source, &directory, &commit).await?;
                git(
                    &directory,
                    &[
                        "update-ref",
                        &format!("refs/math/agent-team/evidence/{commit}"),
                        &commit,
                    ],
                )
                .await?;
            }
            Ok(())
        }
    }
}
