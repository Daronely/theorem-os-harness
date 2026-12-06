//! Commit only the writer's source and journal, then read the proof back by Git object ID.
use super::{Result, hash, string};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Component, Path},
    time::Duration,
};
use theoremos_lean::constraints;

pub struct Git<'a> {
    pub root: &'a Path,
}
impl Git<'_> {
    pub async fn bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        let env: HashMap<_, _> = [
            ("PATH", "/usr/bin:/bin"),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            ("GIT_NO_REPLACE_OBJECTS", "1"),
            ("GIT_LITERAL_PATHSPECS", "1"),
            ("GIT_TERMINAL_PROMPT", "0"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
        let prefix = [
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "user.name=DeepScientist Math",
            "-c",
            "user.email=math@localhost",
            "-c",
            "core.attributesFile=/dev/null",
        ];
        let argv = prefix
            .into_iter()
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let out = crate::git::run(
            self.root.to_str().ok_or("math_path_invalid")?,
            &argv,
            &env,
            &[],
            16 * 1024 * 1024,
            Duration::from_secs(30),
        )
        .await;
        if let Some(err) = out.error {
            return Err(err.to_string());
        }
        if !out.status.is_some_and(|s| s.success()) {
            return Err(format!(
                "math_git_failed:{}: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(out.stdout)
    }
    pub async fn head(&self) -> Result<String> {
        Ok(String::from_utf8(self.bytes(&["rev-parse", "HEAD"]).await?)
            .map_err(|e| e.to_string())?
            .trim()
            .to_owned())
    }
    async fn paths(&self, args: &[&str]) -> Result<Vec<String>> {
        Ok(String::from_utf8(self.bytes(args).await?)
            .map_err(|_| "math_path_invalid")?
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect())
    }
    pub async fn blob(&self, oid: &str, file: &str) -> Result<Vec<u8>> {
        let entry = self.bytes(&["ls-tree", "-z", oid, "--", file]).await?;
        let (header, name) = std::str::from_utf8(&entry)
            .map_err(|_| "math_git_tree_invalid")?
            .trim_end_matches('\0')
            .split_once('\t')
            .ok_or("math_git_tree_invalid")?;
        let (mode, id) = header.split_once(" blob ").ok_or("math_git_tree_invalid")?;
        if name != file || !matches!(mode, "100644" | "100755") {
            return Err(format!("math_git_blob_invalid: {file}"));
        }
        self.bytes(&["cat-file", "blob", id]).await
    }
}
pub(super) fn valid_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}
pub(super) fn normal(file: &str) -> bool {
    !file.is_empty()
        && !file.contains('\\')
        && file.split('/').all(|s| !matches!(s, "" | "." | ".."))
        && Path::new(file)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
}
pub(super) fn project_path(problem: &Value, file: &str) -> Result<String> {
    let project = string(problem, "projectRelative")?;
    if !normal(file) || !(project == "." || normal(project)) {
        return Err("math_path_invalid".into());
    }
    Ok(if project == "." {
        file.to_string()
    } else {
        format!("{project}/{file}")
    })
}
fn advisory(project: &str, path: &str) -> bool {
    let relative = path
        .strip_prefix(project)
        .and_then(|s| s.strip_prefix('/'))
        .unwrap_or(path);
    let scratch = |p: &str| {
        p.split('/').next().is_some_and(|c| {
            matches!(c, ".scratch" | "scratch" | ".probe") || c.starts_with("scratch_")
        })
    };
    matches!(
        path,
        "COOPERATION.json"
            | "CONTEXT-MANIFEST.json"
            | "DECLARATIONS.jsonl"
            | "DELIVERIES.jsonl"
            | "LIBRARY.json"
            | "LIBRARY_REQUEST.json"
    ) || path
        .strip_prefix("DELIVERIES-")
        .and_then(|s| s.strip_suffix(".jsonl"))
        .is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
        || (!path.contains('/') && path.ends_with(".log"))
        || scratch(path)
        || scratch(relative)
        || path
            .rsplit('/')
            .next()
            .is_some_and(|f| f.starts_with("Probe") && f.ends_with(".lean"))
}
fn owned_paths(problem: &Value) -> Result<Vec<String>> {
    if problem["kind"] != "lean-eval" {
        return Ok(vec![project_path(problem, "Submission.lean")?]);
    }
    problem["ownedFiles"]
        .as_array()
        .ok_or("math_owned_files_missing")?
        .iter()
        .map(|file| project_path(problem, file.as_str().ok_or("math_path_invalid")?))
        .collect()
}

pub async fn ownership(git: &Git<'_>, problem: &Value, commit: &str) -> Result<()> {
    let base = string(problem, "baseCommit")?;
    if !valid_oid(base) || !valid_oid(commit) {
        return Err("math_commit_invalid".into());
    }
    git.bytes(&["merge-base", "--is-ancestor", base, commit])
        .await?;
    let owned = owned_paths(problem)?;
    if git
        .paths(&[
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            base,
            commit,
            "--",
        ])
        .await?
        .iter()
        .any(|p| !owned.contains(p) && p != "RESEARCH.md")
    {
        return Err("math_source_outside_ownership".into());
    }
    Ok(())
}
pub async fn checkpoint(git: &Git<'_>, problem: &Value) -> Result<String> {
    let head = git.head().await?;
    ownership(git, problem, &head).await?;
    let project = string(problem, "projectRelative")?;
    let owned = owned_paths(problem)?;
    let root = git.root.join(project);
    constraints::check(&root, problem).map_err(|e| e.to_string())?;
    if problem["kind"] != "lean-eval" {
        let source = fs::read_to_string(root.join("Submission.lean")).map_err(|e| e.to_string())?;
        super::target_names(
            &source,
            string(&problem["contract"], "formalStatement")?,
            super::targets(problem)?,
        )?;
    }
    for args in [
        vec![
            "diff",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ],
        vec![
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-renames",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ],
    ] {
        if git
            .paths(&args)
            .await?
            .iter()
            .any(|p| !owned.contains(p) && p != "RESEARCH.md")
        {
            return Err("math_source_outside_ownership".into());
        }
    }
    for file in git
        .paths(&["ls-files", "--others", "--exclude-standard", "-z"])
        .await?
    {
        let path = git.root.join(&file);
        if !normal(&file)
            || !(owned.contains(&file) || file == "RESEARCH.md" || advisory(project, &file))
            || !fs::canonicalize(&path).is_ok_and(|p| p == path)
            || !path.is_file()
        {
            return Err("math_source_outside_ownership".into());
        }
    }
    let notes = git.root.join("RESEARCH.md");
    let mut paths = owned.iter().map(String::as_str).collect::<Vec<_>>();
    if notes.try_exists().map_err(|e| e.to_string())? {
        if !notes.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("math_source_outside_ownership".into());
        }
        paths.push("RESEARCH.md");
    } else if !git
        .bytes(&["ls-files", "--", "RESEARCH.md"])
        .await?
        .is_empty()
    {
        paths.push("RESEARCH.md");
    }
    let mut args = vec!["add", "--"];
    args.extend(&paths);
    git.bytes(&args).await?;
    if !git
        .bytes(&["diff", "--cached", "--name-only"])
        .await?
        .is_empty()
    {
        let mut args = vec![
            "commit",
            "--only",
            "--no-gpg-sign",
            "--quiet",
            "-m",
            "Checkpoint mathematical proof",
            "--",
        ];
        args.extend(paths);
        git.bytes(&args).await?;
    }
    git.head().await
}
pub(super) struct Snapshot {
    pub project: tempfile::TempDir,
    pub toolchain: String,
    pub source: String,
    pub digest: String,
    pub modules: HashMap<String, String>,
    pub module_setups: std::collections::BTreeMap<String, Value>,
}

pub(super) async fn frozen(git: &Git<'_>, problem: &Value, commit: &str) -> Result<Snapshot> {
    ownership(git, problem, commit).await?;
    // Rebuild the contract's input files exclusively from committed regular blobs,
    // including the protected reference which never enters the candidate sandbox.
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let write = |name: &str, bytes: Vec<u8>| -> Result<()> {
        let dest = dir.path().join(name);
        fs::create_dir_all(dest.parent().unwrap())
            .and_then(|()| fs::write(dest, bytes))
            .map_err(|e| e.to_string())
    };
    let trusted = problem["trustedFiles"]
        .as_object()
        .ok_or("math_trusted_files_missing")?;
    for name in trusted.keys() {
        let path = project_path(problem, name)?;
        write(name, git.blob(commit, &path).await?)?;
    }
    let mut modules = HashMap::new();
    if let Some(files) = problem["frozenFiles"].as_object() {
        for (file, expected) in files {
            if !super::imports::library_file(file) {
                return Err("math_library_pack_path_invalid".into());
            }
            let bytes = git.blob(commit, &project_path(problem, file)?).await?;
            if expected != &hash(&bytes) {
                return Err("math_library_module_changed".into());
            }
            write(file, bytes.clone())?;
            modules.insert(
                file.clone(),
                String::from_utf8(bytes).map_err(|e| e.to_string())?,
            );
        }
    }
    let source = git
        .blob(commit, &project_path(problem, "Submission.lean")?)
        .await?;
    write("Submission.lean", source.clone())?;
    constraints::check(dir.path(), problem).map_err(|e| e.to_string())?;
    let expected = fs::read(dir.path().join("Challenge.lean")).map_err(|e| e.to_string())?;
    if expected != string(&problem["contract"], "formalStatement")?.as_bytes() {
        return Err("math_original_statement_changed".into());
    }
    let toolchain = fs::read_to_string(dir.path().join("lean-toolchain"))
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned();
    if !super::supports_toolchain(&toolchain) {
        return Err("native_proof_toolchain_unsupported".into());
    }
    let mut hashes = Vec::new();
    for file in problem["ownedFiles"]
        .as_array()
        .ok_or("native_proof_requires_single_submission")?
    {
        let name = file.as_str().ok_or("math_path_invalid")?;
        let digest = if name == "Submission.lean" {
            hash(&source)
        } else {
            hash(modules.get(name).ok_or("math_library_module_changed")?)
        };
        hashes.push([name.to_owned(), digest]);
    }
    Ok(Snapshot {
        project: dir,
        toolchain,
        source: String::from_utf8(source).map_err(|e| e.to_string())?,
        digest: hash(serde_json::to_vec(&hashes).map_err(|e| e.to_string())?),
        modules,
        module_setups: Default::default(),
    })
}
