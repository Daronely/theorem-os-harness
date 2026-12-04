//! Prepare and install the canonical continuation commit under the caller's run lease.
use crate::{io, recovery::Git};
use serde_json::Value;
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

const CHANGED: &str = "math_continuation_seed_destination_changed";
const NOTES: &str = "RESEARCH.md";

struct Destination<'a> {
    git: Git,
    worktree: &'a Path,
    base: &'a str,
    state: &'a Value,
}

impl<'a> Destination<'a> {
    fn new(state: &'a Value) -> Result<Self, String> {
        let worktree = Path::new(state["worktree"].as_str().ok_or(CHANGED)?);
        io::canonical(worktree)?;
        Ok(Self {
            git: Git::new(&env::vars().collect()).map_err(|e| e.to_string())?,
            worktree,
            base: revision(state["problem"]["baseCommit"].as_str().ok_or(CHANGED)?)?,
            state,
        })
    }

    fn run(&self, root: &Path, args: &[&str]) -> Result<String, String> {
        self.git
            .run(root, args)
            .map_err(|_| format!("math_git_failed:{}", args[0]))
    }

    fn source(&self, commit: &str, path: &str) -> Result<String, String> {
        self.git
            .source(self.worktree, commit, path)
            .map_err(|e| e.to_string())
    }

    fn notes(&self, commit: &str) -> Result<Option<String>, String> {
        if self
            .run(
                self.worktree,
                &["ls-tree", "--format=%(objectname)", commit, "--", NOTES],
            )?
            .is_empty()
        {
            return Ok(None);
        }
        self.source(commit, NOTES).map(Some)
    }

    fn check_checkout(&self, previous: Option<&str>, seeded: bool) -> Result<(), String> {
        let head = self.run(self.worktree, &["rev-parse", "HEAD"])?;
        let notes = self.worktree.join(NOTES);
        let actual = match fs::symlink_metadata(&notes) {
            Ok(_) => {
                io::canonical(&notes)?;
                Some(String::from_utf8(io::bytes(&notes, 16_000_000)?).map_err(|e| e.to_string())?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        };
        if (head != self.base && Some(head.as_str()) != previous)
            || !self
                .run(
                    self.worktree,
                    &["status", "--porcelain", "--untracked-files=no"],
                )?
                .is_empty()
            || actual != self.notes(&head)?
            || (!seeded && actual.is_some())
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn check_native_worktree(&self) -> Result<(), String> {
        let workspace = Path::new(self.state["problem"]["workspace"].as_str().ok_or(CHANGED)?);
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let untracked = self
            .git
            .bytes(
                self.worktree,
                &["ls-files", "--others", "--exclude-standard", "-z"],
                &[],
            )
            .map_err(|_| CHANGED)?;
        if self.run(self.worktree, &["rev-parse", "--show-toplevel"])?
            != self.worktree.to_str().ok_or(CHANGED)?
            || self.run(self.worktree, &["rev-parse", "--abbrev-ref", "HEAD"])? != "HEAD"
            || self.run(self.worktree, &common)? != self.run(workspace, &common)?
            || untracked
                .split(|b| *b == 0)
                .any(|file| !file.is_empty() && file != b".scratch/worker-project.json")
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn files<'b>(&self, source: &'b Value) -> Result<Vec<(String, &'b str)>, String> {
        let project = relative(
            self.state["problem"]["projectRelative"]
                .as_str()
                .ok_or(CHANGED)?,
        )?;
        source["canonicalSources"]
            .as_object()
            .ok_or(CHANGED)?
            .iter()
            .map(|(file, text)| {
                Ok((
                    format!("{project}/{}", relative(file)?),
                    text.as_str().ok_or(CHANGED)?,
                ))
            })
            .collect()
    }

    fn check_commit(&self, commit: &str, source: &Value) -> Result<(), String> {
        self.run(
            self.worktree,
            &["merge-base", "--is-ancestor", self.base, commit],
        )?;
        let files = self.files(source)?;
        let changed = self
            .git
            .bytes(
                self.worktree,
                &[
                    "diff",
                    "--name-only",
                    "--no-renames",
                    "-z",
                    self.base,
                    commit,
                    "--",
                ],
                &[],
            )
            .map_err(|_| "math_git_failed:diff")?;
        for file in changed.split(|c| *c == 0).filter(|f| !f.is_empty()) {
            let file = std::str::from_utf8(file).map_err(|_| CHANGED)?;
            if file != NOTES
                && !files
                    .iter()
                    .any(|(owned, _)| Path::new(owned) == Path::new(file))
            {
                return Err(CHANGED.into());
            }
        }
        for (file, text) in files {
            if self.source(commit, &file)? != text {
                return Err(CHANGED.into());
            }
        }
        if self.notes(commit)?.as_deref() != source["canonicalNotes"].as_str() {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn checkpoint(&self, source: &Value) -> Result<String, String> {
        let temp_root = env::var_os("TMPDIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let local = PathBuf::from("/data/lzh/default-storage/tmp");
                if local.is_dir() {
                    local
                } else {
                    env::temp_dir()
                }
            });
        let holder = tempfile::Builder::new()
            .prefix("theoremos-seed-")
            .tempdir_in(temp_root)
            .and_then(|dir| dir.path().canonicalize().map(|path| (dir, path)))
            .map_err(|e| e.to_string())?;
        let checkout = holder.1.join("worktree");
        let name = checkout.to_str().ok_or("math_path_invalid")?;
        self.run(
            self.worktree,
            &["worktree", "add", "--quiet", "--detach", name, self.base],
        )?;
        let result = self.draft_commit(&checkout, source);
        self.run(self.worktree, &["worktree", "remove", "--force", name])?;
        result
    }

    fn draft_commit(&self, checkout: &Path, source: &Value) -> Result<String, String> {
        let mut files = self.files(source)?;
        if let Some(notes) = source["canonicalNotes"].as_str() {
            files.push((NOTES.into(), notes));
        }
        for (file, bytes) in &files {
            let path = checkout.join(file);
            io::canonical(&path)?;
            fs::create_dir_all(path.parent().ok_or("math_path_invalid")?)
                .map_err(|e| e.to_string())?;
            fs::write(path, bytes).map_err(|e| e.to_string())?;
        }
        self.git
            .check(checkout, &self.state["problem"])
            .map_err(|e| e.to_string())?;
        let mut args = vec!["add", "--"];
        args.extend(files.iter().map(|(name, _)| name.as_str()));
        self.run(checkout, &args)?;
        if !self
            .run(checkout, &["diff", "--cached", "--name-only"])?
            .is_empty()
        {
            self.run(
                checkout,
                &[
                    "-c",
                    "user.name=DeepScientist Math",
                    "-c",
                    "user.email=math@localhost",
                    "commit",
                    "--no-gpg-sign",
                    "--quiet",
                    "-m",
                    "Checkpoint mathematical proof",
                ],
            )?;
        }
        let commit = self.run(checkout, &["rev-parse", "HEAD"])?;
        let run_id = self.state["runId"].as_str().ok_or(CHANGED)?;
        self.run(
            self.worktree,
            &[
                "update-ref",
                &format!("refs/math/{run_id}/continuation/source"),
                &commit,
            ],
        )?;
        Ok(commit)
    }
}

fn revision(commit: &str) -> Result<&str, String> {
    if matches!(commit.len(), 40 | 64)
        && commit
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(commit)
    } else {
        Err(CHANGED.into())
    }
}

fn relative(path: &str) -> Result<&str, String> {
    if !path.is_empty()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
    {
        Ok(path)
    } else {
        Err(CHANGED.into())
    }
}

pub fn check(state: &Value, previous: Option<&str>, seeded: bool) -> Result<(), String> {
    let destination = Destination::new(state)?;
    if super::seed::native_owner(state) {
        destination.check_native_worktree()?;
    }
    destination.check_checkout(previous, seeded)
}

pub fn prepare(state: &Value, source: &Value, previous: Option<&str>) -> Result<String, String> {
    let destination = Destination::new(state)?;
    let commit = match previous {
        Some(commit) => revision(commit)?.to_owned(),
        None => destination.checkpoint(source)?,
    };
    destination.check_commit(&commit, source)?;
    Ok(commit)
}

pub fn install(state: &Value, commit: &str) -> Result<(), String> {
    let destination = Destination::new(state)?;
    let commit = revision(commit)?;
    destination.check_checkout(Some(commit), true)?;
    destination.run(destination.worktree, &["reset", "--hard", commit])?;
    Ok(())
}

pub fn check_installed(state: &Value, source: &Value, commit: &str) -> Result<(), String> {
    let destination = Destination::new(state)?;
    let commit = revision(commit)?;
    destination.check_native_worktree()?;
    if destination.run(destination.worktree, &["rev-parse", "HEAD"])? != commit {
        return Err(CHANGED.into());
    }
    destination.check_checkout(Some(commit), true)?;
    destination.check_commit(commit, source)
}
