use super::{Result, digest, fail, relative};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    time::Duration,
};
use theoremos_lean::{
    constraints,
    declarations::{self, Mode},
};

pub(crate) struct Git {
    rt: tokio::runtime::Runtime,
    env: HashMap<String, String>,
}
impl Git {
    pub fn new(env: &HashMap<String, String>) -> Result<Self> {
        Ok(Self {
            rt: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?,
            env: env.clone(),
        })
    }
    pub fn bytes(&self, root: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
        let args: Vec<_> = args.iter().map(|s| s.to_string()).collect();
        let out = self.rt.block_on(theoremos_solver::git::run(
            root.to_str().ok_or("math_path_invalid")?,
            &args,
            &self.env,
            input,
            8 << 20,
            Duration::from_secs(120),
        ));
        if out.error.is_some() || !out.status.is_some_and(|s| s.success()) {
            return Err(format!("math_recovery_git_failed:{}", args[0]).into());
        }
        Ok(out.stdout)
    }
    pub fn run(&self, root: &Path, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.bytes(root, args, &[])?)?
            .trim_end()
            .to_owned())
    }
    pub fn file(&self, root: &Path, commit: &str, name: &str) -> Result<Vec<u8>> {
        self.bytes(root, &["show", &format!("{commit}:{name}")], &[])
    }
    pub fn source(&self, root: &Path, commit: &str, name: &str) -> Result<String> {
        let args = ["show".to_owned(), format!("{commit}:{name}")];
        let out = self.rt.block_on(theoremos_solver::git::run(
            root.to_str().ok_or("math_path_invalid")?,
            &args,
            &self.env,
            &[],
            16 << 20,
            Duration::from_secs(30),
        ));
        if out.error.is_some() || !out.status.is_some_and(|s| s.success()) {
            return fail("math_task_source_unavailable");
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
    pub fn commit(&self, root: &Path, message: &str) -> Result<()> {
        self.run(
            root,
            &[
                "-c",
                "user.name=TheoremOS Recovery",
                "-c",
                "user.email=recovery@localhost",
                "-c",
                "core.hooksPath=/dev/null",
                "commit",
                "--quiet",
                "--no-gpg-sign",
                "-m",
                message,
            ],
        )?;
        Ok(())
    }
    pub fn checkout(&self, root: &Path, problem: &Value) -> Result<String> {
        let mut paths = owned(problem)?;
        if root.join("RESEARCH.md").exists() {
            paths.push("RESEARCH.md".into())
        }
        let args = ["add", "--"]
            .into_iter()
            .chain(paths.iter().map(String::as_str))
            .collect::<Vec<_>>();
        self.run(root, &args)?;
        if !self
            .run(root, &["diff", "--cached", "--name-only"])?
            .is_empty()
        {
            self.commit(root, "Recover worker proof sources")?
        }
        self.run(root, &["rev-parse", "HEAD"])
    }
    fn paths(&self, root: &Path, args: &[&str]) -> Result<HashSet<String>> {
        Ok(String::from_utf8(self.bytes(root, args, &[])?)?
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect())
    }
    pub fn check(&self, root: &Path, problem: &Value) -> Result<()> {
        self.check_sources(root, problem, false)
    }
    /// The seed caller authenticates the untracked skill independently under its run lease.
    pub fn check_sources(&self, root: &Path, problem: &Value, pinned_skill: bool) -> Result<()> {
        let project = problem["projectRelative"]
            .as_str()
            .ok_or("math_recovery_invalid_source_path")?;
        let base = problem["baseCommit"]
            .as_str()
            .ok_or("math_recovery_base_missing")?;
        constraints::check(&root.join(project), problem).map_err(|e| {
            e["message"]
                .as_str()
                .unwrap_or("math_recovery_worker_source_invalid")
                .to_owned()
        })?;
        self.run(root, &["merge-base", "--is-ancestor", base, "HEAD"])?;
        let untracked = self.paths(root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let mut changed = self.paths(root, &["diff", "--name-only", "-z", base])?;
        changed.extend(self.paths(root, &["diff", "--cached", "--name-only", "-z", base])?);
        changed.extend(untracked.iter().cloned());
        let allowed: HashSet<_> = owned(problem)?.into_iter().collect();
        for p in changed {
            if allowed.contains(&p)
                || matches!(
                    p.as_str(),
                    "RESEARCH.md"
                        | "DELIVERIES.jsonl"
                        | "COOPERATION.json"
                        | "CONTEXT-MANIFEST.json"
                        | "DECLARATIONS.jsonl"
                        | "LIBRARY.json"
                        | "LIBRARY_REQUEST.json"
                )
            {
                continue;
            }
            if p.strip_prefix("DELIVERIES-")
                .and_then(|s| s.strip_suffix(".jsonl"))
                .is_some_and(|v| {
                    v.len() == 64
                        && v.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
            {
                continue;
            }
            if untracked.contains(&p) {
                if !p.contains('/') && p.ends_with(".log") {
                    continue;
                }
                let scratch = |s: &str| {
                    s.split('/').next().is_some_and(|c| {
                        matches!(c, ".scratch" | "scratch" | ".probe") || c.starts_with("scratch_")
                    })
                };
                let probe = p
                    .rsplit('/')
                    .next()
                    .is_some_and(|f| f.starts_with("Probe") && f.ends_with(".lean"));
                let skill = pinned_skill && p.starts_with(".agents/skills/theoremos-research/");
                if (skill
                    || probe
                    || scratch(&p)
                    || p.strip_prefix(project)
                        .and_then(|s| s.strip_prefix('/'))
                        .is_some_and(scratch))
                    && root
                        .join(&p)
                        .canonicalize()
                        .is_ok_and(|v| v == root.join(&p))
                    && root.join(&p).is_file()
                {
                    continue;
                }
            }
            return fail("math_source_outside_ownership");
        }
        for t in problem["targets"]
            .as_array()
            .ok_or("math_original_declaration_changed")?
        {
            let file = t["proofPath"]
                .as_str()
                .filter(|v| relative(v))
                .ok_or("math_recovery_invalid_source_path")?;
            let name = t["theoremName"]
                .as_str()
                .ok_or("math_original_declaration_changed")?
                .rsplit('.')
                .next();
            let source = fs::read_to_string(root.join(project).join(file))?;
            let matching = |r: &declarations::Region<'_>| r.name.rsplit('.').next() == name;
            let current = declarations::scan(&source, Mode::Named)
                .into_iter()
                .find(matching);
            if !current.is_some_and(|r| t["declarationHash"] == digest(r.declaration_type))
                && !declarations::scan(&source, Mode::LegacyWhere)
                    .into_iter()
                    .any(|r| matching(&r) && t["declarationHash"] == digest(r.declaration_type))
            {
                return fail("math_original_declaration_changed");
            }
        }
        Ok(())
    }
}
pub fn owned(problem: &Value) -> Result<Vec<String>> {
    let project = problem["projectRelative"]
        .as_str()
        .ok_or("math_recovery_invalid_source_path")?;
    problem["ownedFiles"]
        .as_array()
        .ok_or("math_recovery_invalid_source_path")?
        .iter()
        .map(|v| {
            Ok(format!(
                "{project}/{}",
                v.as_str().ok_or("math_recovery_invalid_source_path")?
            ))
        })
        .collect()
}
pub fn write(root: &Path, file: &str, bytes: &[u8]) -> Result<()> {
    let path = root.join(file);
    fs::create_dir_all(path.parent().ok_or("math_path_invalid")?)?;
    fs::write(path, bytes)?;
    Ok(())
}
pub fn restore_files(
    git: &Git,
    history: &Path,
    workspace: &Path,
    problem: &Value,
    commit: &str,
) -> Result<()> {
    for path in owned(problem)? {
        write(workspace, &path, &git.file(history, commit, &path)?)?;
    }
    if let Ok(notes) = git.file(history, commit, "RESEARCH.md") {
        write(workspace, "RESEARCH.md", &notes)?
    }
    Ok(())
}
