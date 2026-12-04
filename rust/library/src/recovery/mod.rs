//! Materialize filtered historical snapshots in a new workspace, retaining their original evidence.
mod checkout;
mod history;
pub mod recheck;
mod snapshot;
pub(crate) use checkout::Git;
use checkout::{restore_files, write};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use snapshot::Snapshot;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn fail<T>(message: &str) -> Result<T> {
    Err(message.into())
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn oid(s: &str) -> bool {
    (40..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn relative(s: &str) -> bool {
    !s.contains(['\\', '\0']) && s.split('/').all(|p| !matches!(p, "" | "." | ".."))
}
fn destination(path: &Path) -> Result<PathBuf> {
    let path = crate::io::absolute(path)?;
    for parent in path.ancestors() {
        match parent.symlink_metadata() {
            Ok(_) => return Ok(parent.canonicalize()?.join(path.strip_prefix(parent)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    fail("math_path_invalid")
}
fn durable(path: &Path, value: &Value) -> Result<()> {
    let parent = path.parent().ok_or("math_path_invalid")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(canonical_json(value).as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
fn references(
    node: &Value,
    prefix: &str,
    missing: &mut Map<String, Value>,
    known: &HashMap<String, String>,
) {
    if let Some(list) = node.as_array() {
        for (i, child) in list.iter().enumerate() {
            references(child, &format!("{prefix}.{i}"), missing, known)
        }
    } else if let Some(map) = node.as_object() {
        for (key, child) in map {
            let column = format!("{prefix}.{key}");
            if matches!(
                key.as_str(),
                "commit" | "targetCommit" | "seedCommit" | "canonicalCommit"
            ) && let Some(id) = child
                .as_str()
                .filter(|id| oid(id) && !known.contains_key(*id))
            {
                missing
                    .entry(id)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .unwrap()
                    .push(column.into());
            } else {
                references(child, &column, missing, known)
            }
        }
    }
}
fn candidates(tasks: &[Value]) -> Vec<Value> {
    tasks
        .iter()
        .filter(|n| n["proof"]["passed"] == true || n["integratedCheck"]["passed"] == true)
        .map(|n| n["task"]["id"].clone())
        .collect()
}
pub fn recover(
    snapshot: &Path,
    output: &Path,
    source: Option<&Path>,
    env: &HashMap<String, String>,
) -> Result<Value> {
    let snap = Snapshot::open(snapshot)?;
    let output = destination(output)?;
    if output.try_exists()? {
        return fail("math_recovery_output_exists");
    }
    if output.starts_with(&snap.root) {
        return fail("math_recovery_output_inside_snapshot");
    }
    let (stream, original_marks) = history::stream(&snap)?;
    let git = Git::new(env)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(output.parent().ok_or("math_path_invalid")?)?;
    fs::DirBuilder::new().mode(0o700).create(&output)?;
    let history = output.join("history");
    fs::create_dir(&history)?;
    git.run(&history, &["init", "--quiet", "--bare"])?;
    let marks = output.join("imported-marks");
    git.bytes(
        &history,
        &[
            "fast-import",
            "--quiet",
            "--force",
            &format!("--export-marks={}", marks.display()),
        ],
        &stream,
    )?;
    let imported = fs::read_to_string(marks)?;
    let mark_map: HashMap<_, _> = imported.lines().filter_map(|l| l.split_once(' ')).collect();
    let originals = original_marks
        .into_iter()
        .map(|(id, mark)| {
            Ok((
                id,
                mark_map
                    .get(mark.as_str())
                    .ok_or("math_recovery_invalid_export")?
                    .to_string(),
            ))
        })
        .collect::<Result<HashMap<_, _>>>()?;
    let archived = &snap.state;
    let mut problem = archived["problem"].clone();
    let canonical = archived["cooperation"]["canonicalCommit"]
        .as_str()
        .ok_or("math_recovery_canonical_missing")?;
    let base = problem["baseCommit"]
        .as_str()
        .and_then(|id| originals.get(id))
        .ok_or("math_recovery_base_missing")?;
    let head = originals
        .get(canonical)
        .ok_or("math_recovery_canonical_missing")?;
    let workspace = output.join("workspace");
    let project = &snap.manifest.project_relative;
    fs::create_dir(&workspace)?;
    git.run(&workspace, &["init", "--quiet"])?;
    fs::create_dir_all(workspace.join(project))?;
    let pin = problem["contract"]["officialManifestId"]
        .as_str()
        .and_then(|s| s.rsplit(':').next())
        .filter(|s| oid(s));
    for (file, expected) in problem["trustedFiles"].as_object().unwrap() {
        let name = format!("{project}/{file}");
        let mut bytes = git
            .file(&history, base, &name)
            .ok()
            .or_else(|| snap.files.get(&format!("workers/solver/{name}")).cloned());
        if bytes.as_ref().is_none_or(|b| expected != &digest(b))
            && let (Some(repo), Some(pin)) = (source, pin)
        {
            bytes = git.file(repo, pin, &name).ok()
        }
        let bytes = bytes
            .filter(|b| expected == &digest(b))
            .ok_or_else(|| format!("math_recovery_trusted_file_missing:{file}"))?;
        write(&workspace, &name, &bytes)?;
    }
    restore_files(&git, &history, &workspace, &problem, head)?;
    git.run(&workspace, &["add", "--", "."])?;
    git.commit(&workspace, "Recover frozen problem sources")?;
    let canonical_commit = git.run(&workspace, &["rev-parse", "HEAD"])?;
    problem["workspace"] = json!(workspace);
    problem["activeProblemPath"] = json!(snap.root.join("state.json"));
    problem["baseCommit"] = json!(canonical_commit);
    if let Some(source) = source {
        problem["sourceRepository"] = json!(source)
    } else {
        problem
            .as_object_mut()
            .unwrap()
            .shift_remove("sourceRepository");
    }
    git.check(&workspace, &problem)?;
    let mut materialized = HashMap::from([(canonical.to_owned(), canonical_commit.clone())]);
    let mut workers = Map::new();
    let mut errors = Map::new();
    let run = fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned();
    for worker in &snap.manifest.workers {
        let original = &worker.source_head_after;
        let commit = if let Some(commit) = materialized.get(original) {
            commit.clone()
        } else {
            let imported = originals
                .get(original)
                .ok_or_else(|| format!("math_recovery_source_commit_missing:{original}"))?;
            git.run(
                &workspace,
                &["reset", "--quiet", "--hard", &canonical_commit],
            )?;
            restore_files(&git, &history, &workspace, &problem, imported)?;
            let commit = git.checkout(&workspace, &problem)?;
            git.run(
                &workspace,
                &[
                    "update-ref",
                    &format!("refs/recovery/original/{original}"),
                    &commit,
                ],
            )?;
            materialized.insert(original.clone(), commit.clone());
            commit
        };
        let id = &worker.id;
        let worker_root = output.join("workers").join(id);
        git.run(
            &workspace,
            &[
                "worktree",
                "add",
                "--quiet",
                "--detach",
                worker_root.to_str().ok_or("math_path_invalid")?,
                &commit,
            ],
        )?;
        let prefix = format!("workers/{id}/");
        for (name, bytes) in &snap.files {
            if let Some(file) = name.strip_prefix(&prefix) {
                write(&worker_root, file, bytes)?
            }
        }
        let commit = git.checkout(&worker_root, &problem)?;
        if let Err(error) = git.check(&worker_root, &problem) {
            errors.insert(id.clone(), error.to_string().into());
        }
        git.run(
            &workspace,
            &[
                "update-ref",
                &format!("refs/math/{run}/workers/{id}"),
                &commit,
            ],
        )?;
        workers.insert(id.clone(), commit.into());
    }
    git.run(
        &workspace,
        &["reset", "--quiet", "--hard", &canonical_commit],
    )?;
    git.check(&workspace, &problem)?;
    let mut coop = archived["cooperation"].clone();
    let original_tasks = coop["tasks"]
        .as_array()
        .ok_or("math_recovery_snapshot_identity_changed")?;
    let candidates = candidates(original_tasks);
    let tasks: Vec<_> = original_tasks
        .iter()
        .map(|node| {
            let completed = matches!(node["task"]["kind"].as_str(), Some("research" | "sketch"))
                && node["status"] == "completed";
            let status = if completed { "completed" } else { "pending" };
            let mut record = json!({ "task": node["task"], "attempts": 0, "status": status });
            if let Some(finding) = node.get("finding") {
                record["finding"] = finding.clone();
            }
            record
        })
        .collect();
    let mut missing = Map::new();
    references(&coop["tasks"], "tasks", &mut missing, &originals);
    coop["tasks"] = tasks.into();
    coop["canonicalCommit"] = canonical_commit.clone().into();
    for key in ["deliveries", "history", "statementReviews", "edits"] {
        coop[key] = json!([]);
    }
    for key in ["review", "recheck", "error"] {
        coop.as_object_mut().unwrap().shift_remove(key);
    }
    write(&output, "task.md", snap.task()?)?;
    let file = output.join("state.json");
    let state = json!({"schema":"deepscientist.math.solver.v1","runId":run,"problem":problem,"worktree":workspace,"taskDigest":archived["taskDigest"],"buildDigest":"snapshot-recovery-not-an-execution-run","environmentDigest":"","evaluatorDigest":"not-evaluated","model":"none","effort":"none","phase":"prepared","turns":0,"cooperation":coop});
    durable(&file, &state)?;
    let missing = missing
        .into_iter()
        .map(|(commit, fields)| json!({"commit":commit,"fields":fields}))
        .collect::<Vec<_>>();
    let report = json!({"schema":"theorem-os.snapshot-recovery.v1","runId":run,"originalRunId":archived["runId"],"snapshot":snap.root,"manifestDigest":snap.manifest_digest,"stateFile":file,"workspace":workspace,"history":history,"originalToImported":originals,"originalToMaterialized":materialized,"candidates":candidates,"workerCommits":workers,"workerSourceErrors":errors,"canonicalCommit":canonical_commit,"missingCommitReferences":missing,"verification":"not-run","evidence":"recovered-sources-require-recheck","resumable":false});
    durable(&output.join("recovery.json"), &report)?;
    Ok(report)
}
