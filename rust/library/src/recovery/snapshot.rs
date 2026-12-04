use super::{Result, digest, fail, oid, relative};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Manifest {
    schema: String,
    problem_id: String,
    run_id: String,
    pub project_relative: String,
    original_base_commit: String,
    pub workers: Vec<Worker>,
    files: Vec<Entry>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Worker {
    pub id: String,
    pub source_head_after: String,
}
#[derive(Deserialize)]
struct Entry {
    file: String,
    bytes: u64,
    sha256: String,
}
pub(super) struct Snapshot {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub manifest_digest: String,
    pub files: HashMap<String, Vec<u8>>,
    pub state: Value,
}
fn protected(name: &str) -> bool {
    name.split('/')
        .any(|p| matches!(p, "Solution.lean" | ".git"))
}
impl Snapshot {
    pub fn open(path: &Path) -> Result<Self> {
        let root = path.canonicalize()?;
        let raw = crate::io::bytes(&root.join("manifest.json"), isize::MAX as usize)?;
        let manifest: Manifest = serde_json::from_slice(&raw)?;
        if manifest.schema != "lean-eval.problem-snapshot.v1"
            || !oid(&manifest.original_base_commit)
            || manifest.workers.iter().any(|w| {
                !oid(&w.source_head_after)
                    || !(1..=64).contains(&w.id.len())
                    || !w
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
        {
            return fail("math_recovery_invalid_snapshot");
        }
        let mut files = HashMap::new();
        for entry in &manifest.files {
            let name = &entry.file;
            if !relative(name) || protected(name) || files.contains_key(name) {
                return fail("math_recovery_invalid_snapshot_path");
            }
            let path = root.join(name);
            if path.canonicalize()? != path || !path.symlink_metadata()?.is_file() {
                return fail("math_recovery_snapshot_symlink");
            }
            let bytes = fs::read(path)?;
            if bytes.len() as u64 != entry.bytes || digest(&bytes) != entry.sha256 {
                return Err(format!("math_recovery_snapshot_changed:{name}").into());
            }
            files.insert(name.clone(), bytes);
        }
        let raw_state = files
            .get("state.json")
            .ok_or("math_recovery_snapshot_incomplete")?;
        if !files.contains_key("history.fast-export.gz") {
            return fail("math_recovery_snapshot_incomplete");
        }
        // Read the authenticated bytes already captured in this snapshot.
        let raw_state = raw_state
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(raw_state);
        let state = theoremos_solver::archive::parse(&serde_json::from_slice(raw_state)?)?;
        let problem = &state["problem"];
        if state["runId"] != manifest.run_id
            || problem["projectRelative"] != manifest.project_relative
            || problem["contract"]["problemId"] != manifest.problem_id
            || problem["baseCommit"] != manifest.original_base_commit
            || !relative(&manifest.project_relative)
            || protected(&manifest.project_relative)
        {
            return fail("math_recovery_snapshot_identity_changed");
        }
        let owned = problem["ownedFiles"]
            .as_array()
            .ok_or("math_recovery_invalid_source_path")?;
        let trusted = problem["trustedFiles"]
            .as_object()
            .ok_or("math_recovery_invalid_source_path")?;
        if owned
            .iter()
            .map(|v| v.as_str().unwrap_or(""))
            .chain(trusted.keys().map(String::as_str))
            .any(|p| !relative(p) || protected(p))
        {
            return fail("math_recovery_invalid_source_path");
        }
        Ok(Self {
            root,
            manifest_digest: digest(raw),
            manifest,
            files,
            state,
        })
    }
    pub fn task(&self) -> Result<&[u8]> {
        self.manifest
            .files
            .iter()
            .filter(|e| e.file.starts_with("task") && e.file.ends_with(".md"))
            .find(|e| self.state["taskDigest"] == e.sha256)
            .map(|e| self.files[e.file.as_str()].as_slice())
            .ok_or_else(|| "math_recovery_task_missing".into())
    }
}
