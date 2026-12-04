//! Authenticate the sources and task identities again before starting a helper recheck.
use super::{Result, checkout, fail, oid, snapshot::Snapshot};
use crate::{io, knowledge::task_version};
mod declarations;
mod execute;
pub use declarations::{DeclarationQuery, verify_declarations};
pub use execute::{run, seed};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, environment};
use theoremos_solver::projection::{
    assignment::type_contract_error, lookup::snapshot::Snapshot as Projection,
};

fn frozen_problem(value: &Value) -> Value {
    let mut frozen = value.clone();
    if let Some(fields) = frozen.as_object_mut() {
        for key in [
            "workspace",
            "baseCommit",
            "activeProblemPath",
            "sourceRepository",
        ] {
            fields.shift_remove(key);
        }
    }
    frozen
}
pub fn open(output: &Path, env: &HashMap<String, String>) -> Result<Value> {
    const IDENTITY: &str = "math_recovery_identity_changed";
    let directory = output.canonicalize()?;
    let file = directory.join("recovery.json");
    let report: Value = serde_json::from_str(&io::text(&file, isize::MAX as usize)?)?;
    let state_file = directory.join("state.json");
    let workspace = directory.join("workspace");
    if report["schema"] != "theorem-os.snapshot-recovery.v1"
        || report["stateFile"] != json!(state_file)
        || report["workspace"] != json!(workspace)
        || report["history"] != json!(directory.join("history"))
    {
        return fail(IDENTITY);
    }
    let snap = Snapshot::open(Path::new(report["snapshot"].as_str().ok_or(IDENTITY)?))?;
    if report["manifestDigest"] != snap.manifest_digest {
        return fail("math_recovery_snapshot_changed");
    }
    let raw = serde_json::from_str(&io::text(&state_file, isize::MAX as usize)?)?;
    let state = theoremos_solver::archive::parse(&raw)?;
    let problem = &state["problem"];
    let canonical = report["canonicalCommit"]
        .as_str()
        .filter(|s| oid(s))
        .ok_or(IDENTITY)?;
    let original = snap.state["cooperation"]["tasks"]
        .as_array()
        .ok_or(IDENTITY)?;
    let tasks = state["cooperation"]["tasks"].as_array().ok_or(IDENTITY)?;
    if state["runId"] != report["runId"]
        || problem["workspace"] != json!(workspace)
        || frozen_problem(problem) != frozen_problem(&snap.state["problem"])
        || problem["baseCommit"] != canonical
        || report["candidates"] != json!(super::candidates(original))
        || tasks.len() != original.len()
        || tasks
            .iter()
            .zip(original)
            .any(|(a, b)| task_version(&a["task"]) != task_version(&b["task"]))
    {
        return fail(IDENTITY);
    }
    let original_commit = snap.state["cooperation"]["canonicalCommit"]
        .as_str()
        .ok_or(IDENTITY)?;
    let imported = report["originalToImported"][original_commit]
        .as_str()
        .filter(|s| oid(s))
        .ok_or("math_recovery_canonical_changed")?;
    let git = checkout::Git::new(env)?;
    let history = directory.join("history");
    for file in checkout::owned(problem)? {
        if git.file(&history, imported, &file)? != git.file(&workspace, canonical, &file)? {
            return fail("math_recovery_canonical_changed");
        }
    }
    Ok(json!({"state":state,"report":report,"reportFile":file,"worktree":workspace}))
}

const CAPACITY: usize = 32;
type RecordedProof = (usize, Value);

#[derive(Deserialize)]
pub struct Check {
    pub proof: Value,
    pub attributed: bool,
}

/// Owns the recovery checkpoint and schedules checks of matching source projections.
/// The caller executes Lean and supplies the attributed result of that invocation.
pub struct Recheck {
    report: Value,
    state: Value,
    report_file: PathBuf,
    worktree: PathBuf,
    canonical: String,
    git: checkout::Git,
    pending: Vec<usize>,
    group: Vec<usize>,
    projected: HashMap<usize, std::result::Result<String, String>>,
    snapshot: Option<Projection>,
    attributed: HashMap<usize, Check>,
    completed: usize,
}
impl Recheck {
    pub fn start(
        opened: Value,
        git_env: &HashMap<String, String>,
        env: &environment::Env,
    ) -> Result<Self> {
        let mut opened = opened;
        let report = opened["report"].take();
        let mut state = opened["state"].take();
        let report_file = PathBuf::from(
            opened["reportFile"]
                .as_str()
                .ok_or("math_recovery_identity_changed")?,
        );
        let worktree = PathBuf::from(
            opened["worktree"]
                .as_str()
                .ok_or("math_recovery_identity_changed")?,
        );
        let canonical = report["canonicalCommit"]
            .as_str()
            .ok_or("math_recovery_identity_changed")?
            .to_owned();
        let candidates: HashSet<_> = report["candidates"]
            .as_array()
            .ok_or("math_recovery_identity_changed")?
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let mut pending = Vec::new();
        for (index, node) in state["cooperation"]["tasks"]
            .as_array_mut()
            .ok_or("math_recovery_identity_changed")?
            .iter_mut()
            .enumerate()
        {
            if node["task"]["id"]
                .as_str()
                .is_some_and(|id| candidates.contains(id))
            {
                pending.push(index);
                let node = node
                    .as_object_mut()
                    .ok_or("math_recovery_identity_changed")?;
                node.insert("status".into(), "pending".into());
                for key in ["proof", "integratedCheck", "feedback"] {
                    node.shift_remove(key);
                }
            }
        }
        state["environmentDigest"] =
            super::digest(canonical_json(&Value::Object(environment::projected(env)))).into();
        state["phase"] = "checking".into();
        state["cooperation"]["recheck"] =
            json!({"canonicalCommit":canonical,"total":pending.len(),"completed":0});
        let mut recheck = Self {
            report,
            state,
            report_file,
            worktree,
            canonical,
            git: checkout::Git::new(git_env)?,
            pending,
            group: Vec::new(),
            projected: HashMap::new(),
            snapshot: None,
            attributed: HashMap::new(),
            completed: 0,
        };
        recheck.report["verification"] = "checking".into();
        recheck.save()?;
        Ok(recheck)
    }

    pub fn context(&self) -> Value {
        json!({"problem": self.state["problem"], "canonicalCommit": self.canonical,
            "environmentDigest": self.state["environmentDigest"], "worktree": self.worktree})
    }

    fn source_files(&self) -> Result<Vec<(String, String)>> {
        let problem = &self.state["problem"];
        checkout::owned(problem)?
            .into_iter()
            .zip(problem["ownedFiles"].as_array().unwrap())
            .map(|(path, file)| {
                Ok((
                    file.as_str()
                        .ok_or("math_recovery_invalid_source_path")?
                        .to_owned(),
                    self.git.source(&self.worktree, &self.canonical, &path)?,
                ))
            })
            .collect()
    }

    fn make_snapshot(&self) -> Result<Projection> {
        let problem = &self.state["problem"];
        Ok(Projection::new(
            problem.clone(),
            self.canonical.clone(),
            self.source_files()?,
        )?)
    }

    fn project(&mut self, index: usize) -> Result<String> {
        let task = self.state["cooperation"]["tasks"][index]["task"].clone();
        let sources = self.project_sources(&task, false)?;
        Ok(super::digest(canonical_json(&sources)))
    }

    fn project_sources(&mut self, task: &Value, observe: bool) -> Result<Value> {
        if let Some(reason) = type_contract_error(task) {
            return Err(format!("math_task_type_invalid\n{reason}").into());
        }
        if self.snapshot.is_none() {
            self.snapshot = Some(self.make_snapshot()?);
        }
        let snapshot = self.snapshot.as_ref().unwrap();
        let problem = &self.state["problem"];
        let original = if snapshot.needs_base(task)? {
            let project = problem["projectRelative"].as_str().unwrap();
            let proof = task["proofPath"].as_str().unwrap();
            let base = problem["baseCommit"].as_str().unwrap();
            Some(
                self.git
                    .source(&self.worktree, base, &format!("{project}/{proof}"))?,
            )
        } else {
            None
        };
        Ok(snapshot.project(
            &json!({"task":task,"retained":[],"conditions":[],"observe":observe}),
            original.as_deref(),
        )?)
    }

    fn observe(&mut self, task: &Value) -> Result<Value> {
        self.project_sources(task, true)
    }

    fn prepare(&mut self, requests: &[Value]) -> Result<execute::Prepared> {
        let problem = self.state["problem"].clone();
        let originals = self.source_files()?;
        let mut sources = None;
        let mut expected = serde_json::Map::new();
        for request in requests {
            let task = &request["task"];
            let projected = self.project_sources(task, false)?;
            if let Some(source) = &sources {
                if source != &projected {
                    return fail("math_task_batch_projection_mismatch");
                }
            } else {
                sources = Some(projected);
            }
            if let Some(ty) = self.snapshot.as_ref().unwrap().expected(task, &[]) {
                let name = task["theoremName"]
                    .as_str()
                    .ok_or("math_task_missing_declaration")?;
                expected.insert(name.to_owned(), ty.into());
            }
        }
        Ok(execute::Prepared {
            problem,
            originals,
            projected: sources.ok_or("math_recovery_check_failed")?,
            expected: expected.into(),
        })
    }

    fn projection(&mut self, index: usize) -> std::result::Result<String, String> {
        if let Some(saved) = self.projected.get(&index) {
            return saved.clone();
        }
        let value = self.project(index).map_err(|e| e.to_string());
        self.projected.insert(index, value.clone());
        value
    }

    fn request(&self, progress: bool) -> Value {
        let tasks = &self.state["cooperation"]["tasks"];
        let requests: Vec<_> = self.group.iter().map(|&index| {
            let task = &tasks[index]["task"];
            json!({"task": task,"retainedGoals":[],"assignment":{
                "taskId": task["id"],"taskDigest":task_version(task),"workerId":"recovery","seedCommit": self.canonical
            }})
        }).collect();
        json!({"requests":requests,"progress":progress})
    }

    pub fn next_batch(&mut self) -> Result<Option<Value>> {
        if !self.group.is_empty() {
            return fail("math_recovery_check_in_progress");
        }
        while let Some(&index) = self.pending.first() {
            self.group.push(index);
            self.state["cooperation"]["recheck"]["taskId"] =
                self.state["cooperation"]["tasks"][index]["task"]["id"].clone();
            self.save()?;
            if let Some(check) = self
                .attributed
                .remove(&index)
                .filter(|check| check.attributed)
            {
                self.complete(vec![(index, check.proof)])?;
                continue;
            }
            let projection = match self.projection(index) {
                Ok(projection) => projection,
                Err(reason) => {
                    self.failed(&reason);
                    self.advance()?;
                    continue;
                }
            };
            for offset in 1..self.pending.len() {
                if self.group.len() == CAPACITY {
                    break;
                }
                let other = self.pending[offset];
                if !self.attributed.contains_key(&other)
                    && self.projection(other).is_ok_and(|key| key == projection)
                {
                    self.group.push(other);
                }
            }
            return Ok(Some(self.request(true)));
        }
        self.state["phase"] = "prepared".into();
        self.report["verification"] = "finished".into();
        self.save()?;
        Ok(None)
    }

    pub fn rejected(&mut self, reason: &str) -> Result<Option<Value>> {
        if self.group.len() > 1 {
            self.group.truncate(1);
            return Ok(Some(self.request(false)));
        }
        self.failed(reason);
        self.advance()?;
        Ok(None)
    }

    pub fn checked(&mut self, checks: Vec<Check>) -> Result<Option<Value>> {
        if checks.len() != self.group.len() || checks.is_empty() {
            return self.rejected("math_recovery_check_failed");
        }
        if self.group.len() == 1 {
            self.complete(
                self.group
                    .iter()
                    .copied()
                    .zip(checks.into_iter().map(|check| check.proof))
                    .collect(),
            )?;
        } else {
            for (index, check) in self.group.iter().copied().zip(checks) {
                if check.attributed || check.proof["passed"] == true {
                    self.attributed.insert(index, check);
                }
            }
            if self
                .group
                .iter()
                .any(|index| !self.attributed.contains_key(index))
            {
                self.group.truncate(1);
                let index = self.group[0];
                if let Some(check) = self.attributed.remove(&index) {
                    self.complete(vec![(index, check.proof)])?;
                } else {
                    return Ok(Some(self.request(false)));
                }
            } else {
                let checks = self
                    .group
                    .iter()
                    .map(|index| (*index, self.attributed.remove(index).unwrap().proof))
                    .collect();
                self.complete(checks)?;
            }
        }
        Ok(None)
    }

    fn pin(&self, proof: &Value) -> Result<()> {
        let run = self.state["runId"]
            .as_str()
            .ok_or("math_recovery_identity_changed")?;
        for commit in [&proof["commit"], &proof["verification"]["targetCommit"]] {
            if commit.is_null() || commit == "" {
                continue;
            }
            let commit = commit
                .as_str()
                .filter(|id| oid(id))
                .ok_or("math_recovery_invalid_receipt_commit")?;
            self.git.run(
                &self.worktree,
                &[
                    "update-ref",
                    &format!("refs/math/{run}/evidence/{commit}"),
                    commit,
                ],
            )?;
        }
        Ok(())
    }

    fn complete(&mut self, proofs: Vec<RecordedProof>) -> Result<()> {
        for (index, proof) in proofs {
            if let Err(error) = self.pin(&proof) {
                self.failed(&error.to_string());
                break;
            }
            let node = self.state["cooperation"]["tasks"][index]
                .as_object_mut()
                .unwrap();
            if proof["passed"] == true {
                node.insert("status".into(), "integrated".into());
                node.shift_remove("feedback");
            } else {
                node.insert("status".into(), "blocked".into());
                let messages = proof["verification"]["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|result| result["error"].as_str())
                    .filter(|msg| !msg.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let feedback = if messages.is_empty() {
                    proof["verification"]["status"].clone()
                } else {
                    messages.into()
                };
                node.insert("feedback".into(), feedback);
            }
            node.insert("integratedCheck".into(), proof);
        }
        self.advance()
    }

    fn failed(&mut self, reason: &str) {
        for index in &self.group {
            let node = &mut self.state["cooperation"]["tasks"][*index];
            node["status"] = "blocked".into();
            node["feedback"] = reason.into();
        }
    }

    fn advance(&mut self) -> Result<()> {
        self.pending.retain(|index| !self.group.contains(index));
        self.completed += self.group.len();
        self.group.clear();
        let recheck = &mut self.state["cooperation"]["recheck"];
        recheck["completed"] = self.completed.into();
        recheck.as_object_mut().unwrap().shift_remove("taskId");
        self.save()
    }

    fn save(&mut self) -> Result<()> {
        let candidates = self.report["candidates"].as_array().unwrap();
        let fresh = self.state["cooperation"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| {
                let proof = &node["integratedCheck"];
                let verification = &proof["verification"];
                candidates.contains(&node["task"]["id"])
                    && proof["passed"] == true
                    && verification["status"] == "kernel_verified"
                    && verification["results"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|result| {
                            result["status"] == "kernel_verified"
                                && result["receiptId"]
                                    .as_str()
                                    .is_some_and(|id| !id.is_empty())
                        })
            });
        self.report["evidence"] = if fresh {
            "fresh-helper-receipts"
        } else {
            "recovered-sources-require-recheck"
        }
        .into();
        let state_file = Path::new(
            self.report["stateFile"]
                .as_str()
                .ok_or("math_recovery_identity_changed")?,
        );
        io::replace(state_file, &canonical_json(&self.state))?;
        io::replace(&self.report_file, &canonical_json(&self.report))?;
        Ok(())
    }

    pub fn interrupt(&mut self) -> Result<()> {
        self.report["verification"] = "interrupted".into();
        self.save()
    }

    pub fn result(&self) -> Value {
        json!({"report": self.report, "state": self.state})
    }
}
