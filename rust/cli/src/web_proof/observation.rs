//! Project the stored native proof checkpoint for the Web workbench.
use crate::edit::{Lease, Run};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
    time::Duration,
};
use theoremos_lean::{image::hash, sources};
use theoremos_library::{
    inspection::{artifacts, report},
    io, knowledge,
};
use theoremos_solver::{git, projection::assignment::task_version, receipts};

type Result<T> = std::result::Result<T, String>;
const MAX_SOURCE: usize = 4 << 20;
const MAX_SOURCES: usize = 6 << 20;
const MAX_CHECKS: usize = 2 << 20;
const META_SCHEMA: &str = "theorem-os.web-bridge.v1";
const INVALID: &str = "web_bridge_source_selection_invalid";

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn pick(value: &Value, fields: &[&str]) -> Value {
    Value::Object(
        fields
            .iter()
            .filter_map(|key| value.get(key).map(|item| (key.to_string(), item.clone())))
            .collect(),
    )
}

fn contained(directory: &Path, path: &Path) -> bool {
    path.is_absolute()
        && path != directory
        && path.starts_with(directory)
        && io::resolve(path).is_ok_and(|p| p == path)
}

fn valid_oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn relative(path: &str) -> bool {
    !path.contains('\\') && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

struct Snapshot {
    files: Vec<(String, String)>,
    digest: String,
}

impl Snapshot {
    fn file(&self, file: &str) -> Option<&str> {
        self.files
            .iter()
            .find_map(|(name, text)| (name == file).then_some(text.as_str()))
    }
}

struct SourceReader<'a> {
    base: &'a str,
    owned: Vec<(&'a str, String)>,
    roots: Vec<&'a str>,
    env: HashMap<String, String>,
}

impl<'a> SourceReader<'a> {
    fn new(directory: &Path, state: &'a Value) -> Result<Self> {
        let problem = &state["problem"];
        let project = problem["projectRelative"]
            .as_str()
            .filter(|p| relative(p))
            .ok_or(INVALID)?;
        let base = problem["baseCommit"]
            .as_str()
            .filter(|s| valid_oid(s))
            .ok_or(INVALID)?;
        let mut owned = Vec::new();
        for file in rows(&problem["ownedFiles"]) {
            let name = file
                .as_str()
                .filter(|p| relative(p) && sources::allowed(p))
                .ok_or(INVALID)?;
            owned.push((name, format!("{project}/{name}")));
        }
        if owned.is_empty() {
            return Err(INVALID.into());
        }
        let mut roots = Vec::new();
        for root in [&state["worktree"], &problem["workspace"]]
            .into_iter()
            .chain(
                rows(&state["workers"])
                    .iter()
                    .map(|worker| &worker["worktree"]),
            )
            .chain(
                rows(&state["agentTeam"]["workers"])
                    .iter()
                    .map(|worker| &worker["worktree"]),
            )
            .filter_map(Value::as_str)
        {
            if !roots.contains(&root) && contained(directory, Path::new(root)) {
                roots.push(root);
            }
        }
        let env = HashMap::from([
            (
                "PATH".into(),
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
            ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
        ]);
        Ok(Self {
            base,
            owned,
            roots,
            env,
        })
    }

    async fn git(&self, root: &str, args: &[String], limit: usize) -> Result<Vec<u8>> {
        let out = git::run(root, args, &self.env, &[], limit, Duration::from_secs(3)).await;
        if out.error.is_none() && out.status.is_some_and(|status| status.success()) {
            Ok(out.stdout)
        } else {
            Err("web_bridge_source_unavailable".into())
        }
    }

    async fn committed(&self, root: &str, commit: &str) -> Result<Snapshot> {
        self.git(
            root,
            &["merge-base", "--is-ancestor", self.base, commit].map(str::to_owned),
            8192,
        )
        .await?;
        let mut args = [
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "-z",
            commit,
            "--",
        ]
        .map(str::to_owned)
        .to_vec();
        args.extend(self.owned.iter().map(|(_, path)| path.clone()));
        let tree = self.git(root, &args, 8192 * self.owned.len()).await?;
        let mut files = Vec::new();
        let mut bytes = 0;
        for &(file, ref path) in &self.owned {
            let oid = tree
                .split(|byte| *byte == 0)
                .find_map(|entry| {
                    let separator = entry.iter().position(|b| *b == b'\t')?;
                    if &entry[separator + 1..] != path.as_bytes() {
                        return None;
                    }
                    let metadata = std::str::from_utf8(&entry[..separator]).ok()?;
                    let oid = metadata
                        .strip_prefix("100644 blob ")
                        .or_else(|| metadata.strip_prefix("100755 blob "))?;
                    valid_oid(oid).then_some(oid)
                })
                .ok_or("web_bridge_source_not_regular_file")?;
            let blob = self
                .git(
                    root,
                    &["cat-file", "blob", oid].map(str::to_owned),
                    MAX_SOURCE.min(MAX_SOURCES - bytes),
                )
                .await?;
            bytes += blob.len();
            if bytes >= MAX_SOURCES {
                return Err("web_bridge_source_too_large".into());
            }
            files.push((file.to_owned(), String::from_utf8(blob).map_err(error)?));
        }
        let hashes: Vec<_> = files
            .iter()
            .map(|(name, source)| json!([name, hash(source)]))
            .collect();
        Ok(Snapshot {
            files,
            digest: report::digest(&json!(hashes)),
        })
    }

    async fn snapshot(&self, commit: &str) -> Result<Snapshot> {
        if valid_oid(commit) {
            for &root in &self.roots {
                if let Ok(snapshot) = self.committed(root, commit).await {
                    return Ok(snapshot);
                }
            }
        }
        Err("web_bridge_source_unavailable".into())
    }
}

#[derive(Default)]
struct Projection {
    sources: Vec<Value>,
    checks: Vec<Value>,
    source_texts: HashSet<String>,
    source_keys: HashSet<(String, String, String)>,
    check_keys: HashSet<String>,
    source_bytes: usize,
    check_bytes: usize,
    source_partial: bool,
    check_partial: bool,
}

impl Projection {
    fn add_source(&mut self, task: &Value, commit: &str, environment: &Value, snapshot: &Snapshot) {
        let (Some(id), Some(file)) = (task["id"].as_str(), task["proofPath"].as_str()) else {
            self.source_partial = true;
            return;
        };
        let Some(source) = snapshot.file(file) else {
            self.source_partial = true;
            return;
        };
        let version = task_version(task);
        let key = (id.to_owned(), version.clone(), commit.to_owned());
        if self.source_keys.contains(&key) {
            return;
        }
        let texts: HashMap<_, _> = snapshot
            .files
            .iter()
            .map(|(_, text)| (hash(text), text.len()))
            .collect();
        let bytes = texts
            .iter()
            .filter(|(digest, _)| !self.source_texts.contains(*digest))
            .map(|(_, bytes)| bytes)
            .sum::<usize>();
        if self.source_bytes + bytes > MAX_SOURCES {
            self.source_partial = true;
            return;
        }
        self.source_bytes += bytes;
        self.source_texts.extend(texts.into_keys());
        self.source_keys.insert(key);
        let mut record = json!({"taskId":id,"taskVersion":version,"commit":commit,"sourceDigest":snapshot.digest,
            "environmentDigest":environment,"file":file,"source":source,"scope":"owned-file"});
        if snapshot.files.len() > 1 {
            record["dependencySources"] = snapshot
                .files
                .iter()
                .filter(|(name, _)| name != file)
                .map(|(file, source)| json!({"file":file,"source":source}))
                .collect();
        }
        self.sources.push(record);
    }

    fn add_check(
        &mut self,
        task: &Value,
        original: Option<&Value>,
        proof: &Value,
        snapshot: Option<&Snapshot>,
        state: &Value,
    ) {
        let version = task_version(task);
        let batch = &proof["verification"];
        let Some(commit) = proof["commit"].as_str().filter(|s| valid_oid(s)) else {
            self.check_partial = true;
            return;
        };
        let Some(source_digest) = proof["sourceDigest"].as_str() else {
            self.check_partial = true;
            return;
        };
        if proof
            .get("taskDigest")
            .is_some_and(|digest| digest != &version)
            || batch["targetCommit"] != commit
            || snapshot.is_some_and(|s| s.digest != source_digest)
        {
            self.check_partial = true;
            self.source_partial = true;
            return;
        }
        if let Some(snapshot) = snapshot {
            self.add_source(task, commit, &state["environmentDigest"], snapshot);
        } else {
            self.source_partial = true;
        }
        let mut found = false;
        for receipt in rows(&batch["results"]).iter().filter(|r| {
            r["proofPath"] == task["proofPath"] && r["theoremName"] == task["theoremName"]
        }) {
            if receipt["targetCommit"] != commit {
                self.check_partial = true;
                continue;
            }
            let mut record = receipt.clone();
            let passed = if let Some(target) = original {
                let contract = &state["problem"]["contract"];
                let request = json!({
                    "proofPath":target["proofPath"],"theoremName":target["theoremName"],
                    "statementHash":contract["statementHash"],"leanStatementHash":contract["leanStatementHash"],
                    "expectedSourceDeclarationHash":target["declarationHash"],
                });
                if !receipts::identity(receipt, commit, &request) {
                    self.check_partial = true;
                    continue;
                }
                record["originalProblemPassed"] = proof["passed"].clone();
                receipt["status"] == "kernel_verified"
            } else {
                proof["passed"] == true
            };
            found = true;
            let id = receipt["receiptId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("observation-{}", report::digest(receipt)));
            let key = report::digest(&json!([
                task["id"],
                version,
                commit,
                id,
                batch["checkedAt"],
                record["originalProblemPassed"]
            ]));
            if self.check_keys.contains(&key) {
                continue;
            }
            for field in ["conditions", "references"] {
                if let Some(value) = proof.get(field) {
                    record[field] = value.clone();
                }
            }
            record["passed"] = passed.into();
            record["verification"] = pick(
                batch,
                &[
                    "schema",
                    "status",
                    "targetCommit",
                    "startedAt",
                    "checkedAt",
                    "durationMs",
                ],
            );
            record["evidence"] = "recorded-not-replayed".into();
            record["acceptance"] = "not-assessed".into();
            let bytes = serde_json::to_vec(&record).map_or(MAX_CHECKS + 1, |b| b.len());
            if self.check_bytes + bytes > MAX_CHECKS {
                self.check_partial = true;
                continue;
            }
            self.check_bytes += bytes;
            self.check_keys.insert(key);
            self.checks.push(json!({
                "id":id,"taskId":task["id"],"taskVersion":version,"commit":commit,"sourceDigest":source_digest,
                "environmentDigest":state["environmentDigest"],"record":record
            }));
        }
        self.check_partial |= !found;
    }
}

fn original_task(index: usize, target: &Value) -> Value {
    let mut task = target.clone();
    task["id"] = format!("original_goal_{}", index + 1).into();
    task["kind"] = "goal".into();
    task["objective"] = format!(
        "Prove {}",
        target["theoremName"].as_str().unwrap_or_default()
    )
    .into();
    task["revision"] = 0.into();
    task["dependsOn"] = json!([]);
    task
}

async fn projection(directory: &Path, state: &Value) -> Projection {
    let mut projection = Projection::default();
    let Ok(read) = SourceReader::new(directory, state) else {
        return Projection {
            source_partial: true,
            check_partial: true,
            ..projection
        };
    };
    let proof = &state["check"];
    let commit = proof["commit"]
        .as_str()
        .or_else(|| state["cooperation"]["canonicalCommit"].as_str())
        .unwrap_or(read.base);
    let snapshot = read.snapshot(commit).await.ok();
    let tasks = rows(&state["cooperation"]["tasks"]);
    for (index, target) in rows(&state["problem"]["targets"]).iter().enumerate() {
        let task = tasks
            .iter()
            .map(|node| &node["task"])
            .find(|task| {
                task["kind"] == "goal"
                    && task["proofPath"] == target["proofPath"]
                    && task["theoremName"] == target["theoremName"]
            })
            .cloned()
            .unwrap_or_else(|| original_task(index, target));
        if proof.is_object() {
            projection.add_check(&task, Some(target), proof, snapshot.as_ref(), state);
        } else if let Some(snapshot) = &snapshot {
            projection.add_source(&task, commit, &state["environmentDigest"], snapshot);
        } else {
            projection.source_partial = true;
        }
    }
    projection
}

fn plan(state: &Value) -> Value {
    let cooperation = &state["cooperation"];
    let tasks = rows(&cooperation["tasks"]);
    if !cooperation["planVersion"].is_string() || tasks.is_empty() {
        return Value::Null;
    }
    let mut plan = json!({"schema":"deepscientist.math.plan-edit.v1","baseVersion":cooperation["planVersion"],
        "tasks":tasks.iter().map(|node| &node["task"]).collect::<Vec<_>>()});
    if let Some(groups) = cooperation["groups"].as_array() {
        plan["groups"] = groups.iter().map(|node| node["group"].clone()).collect();
    }
    if !rows(&cooperation["proofRoutes"]).is_empty() {
        plan["proofRoutes"] = cooperation["proofRoutes"].clone();
    }
    plan
}

fn read_json(file: &Path, limit: usize) -> Result<Value> {
    io::canonical(file)?;
    serde_json::from_str(&io::text(file, limit)?).map_err(error)
}

fn active_team(state: &Value, runtime: &Path) -> Option<Value> {
    if state["researchDelegation"]["mode"] != "team" || state["phase"] == "finished" {
        return None;
    }
    let checkpoint = read_json(&runtime.join("agent-team/control.json"), 32 << 20).ok()?;
    let turns = checkpoint["allocatedTurns"].as_u64()?;
    if checkpoint["runId"] != state["runId"]
        || checkpoint["buildDigest"] != state["buildDigest"]
        || checkpoint["problemReceiptDigest"] != state["problem"]["receiptDigest"]
        || checkpoint["archive"]["transport"] != "native-agent-control"
        || !checkpoint["usage"].is_object()
        || turns < state["turns"].as_u64()?
    {
        return None;
    }
    let mut live = state.clone();
    live["agentTeam"] = checkpoint["archive"].clone();
    live["turns"] = turns.into();
    // Plan approval must use the version saved in state.json.
    theoremos_solver::archive::parse(&live).ok()
}

fn tail(value: &Value, limit: usize) -> &[Value] {
    let rows = rows(value);
    &rows[rows.len().saturating_sub(limit)..]
}

fn preview(value: &Value) -> Value {
    value.as_str().map_or(Value::Null, |text| {
        text.chars().take(1200).collect::<String>().into()
    })
}

fn team_tasks(team: &Value, overview: &Value) -> Vec<Value> {
    let mut tasks = Vec::new();
    for member in rows(&overview["workers"]) {
        let Some(worker) = rows(&team["workers"])
            .iter()
            .find(|worker| worker["id"] == member["id"])
        else {
            continue;
        };
        for view in rows(&member["tasks"]) {
            let Some(task) = rows(&worker["tasks"])
                .iter()
                .find(|task| task["id"] == view["id"])
            else {
                continue;
            };
            let status = if worker["pendingDelivery"].is_object()
                && worker["pendingDelivery"]["taskId"] == task["id"]
            {
                if member["activity"] == "checking" {
                    "checking"
                } else {
                    "stopping"
                }
            } else if task["deliveryId"].is_string() {
                "delivered"
            } else {
                match task["status"].as_str() {
                    Some("failed")
                        if task["failedCheck"].is_object() || task["nomination"].is_object() =>
                    {
                        "rejected"
                    }
                    Some("running")
                        if member["activity"] == "stopping"
                            || task["pauseRequested"].is_object() =>
                    {
                        "stopping"
                    }
                    Some("queued") if member["activity"] == "preparing" => "preparing",
                    Some(status) => status,
                    None => continue,
                }
            };
            let profiles: Vec<_> = rows(&view["profileEvidence"]["selected"])
                .iter()
                .take(12)
                .collect();
            let mut item = json!({"id":task["id"], "memberId":member["id"], "status":status,
                "objective":view["objective"].as_str().unwrap_or_default(), "revision":view["objectiveRevision"], "profiles":profiles });
            let fields = [
                (
                    "finding",
                    preview(
                        rows(&view["progress"])
                            .last()
                            .and_then(|row| row.get("summary"))
                            .unwrap_or(&view["summary"]),
                    ),
                ),
                (
                    "reason",
                    preview(
                        view.get("error")
                            .unwrap_or(&view["pauseRequested"]["reason"]),
                    ),
                ),
                ("deliveryId", task["deliveryId"].clone()),
            ];
            for (field, value) in fields {
                if !value.is_null() {
                    item[field] = value;
                }
            }
            tasks.push(item);
        }
    }
    tasks
}

fn team_findings(team: &Value) -> Vec<Value> {
    let member = |path: &Value| {
        if path == "/root" {
            return Some(Value::from("lead"));
        }
        rows(&team["workers"])
            .iter()
            .find(|row| row["native"]["agentPath"] == *path)
            .map(|row| row["id"].clone())
    };
    tail(&team["nativeControl"]["mailbox"], 24).iter().filter_map(|entry| {
        let from = member(&entry["author"])?;
        let to = member(&entry["recipient"])?;
        let id = entry["id"].as_str()?;
        let task_id = entry["originTaskId"].as_str()?;
        let at = entry["sentAt"].as_u64()?;
        if !rows(&team["workers"]).iter().any(|row| row["id"] == from
            && rows(&row["tasks"]).iter().any(|task| task["id"] == task_id)) {
            return None;
        }
        let mut finding = json!({"ref":format!("message:{id}"),"from":from,"to":to,"taskId":task_id,"at":at,"status":entry["status"]});
        let text = preview(&entry["message"]["text"]);
        if !text.is_null() {
            finding["text"] = text;
        }
        Some(finding)
    }).collect()
}

fn delivery_record(runtime: &Path, state: &Value, reference: &Value) -> Option<Value> {
    let id = reference["id"].as_str()?;
    if id.len() != 64 || !valid_oid(id) {
        return None;
    }
    let file = runtime
        .join("agent-team/deliveries")
        .join(format!("{id}.json"));
    if reference["path"].as_str().map(Path::new) != Some(file.as_path()) {
        return None;
    }
    let delivery = read_json(&file, 4 << 20).ok()?;
    if delivery["schema"] != "theorem-os.rust-team-helper-delivery.v1"
        || delivery["runId"] != state["runId"]
        || delivery["problemReceiptDigest"] != state["problem"]["receiptDigest"]
        || delivery["agentId"] != reference["agentId"]
        || delivery["taskId"] != reference["taskId"]
        || delivery["verification"]["status"] != "kernel_verified"
    {
        return None;
    }
    let mut sorted = delivery.clone();
    sorted.sort_all_objects();
    (hash(sorted.to_string()) == id).then_some(delivery)
}

async fn native_team(
    directory: &Path,
    runtime: &Path,
    state: &Value,
    inspection: &Value,
) -> Option<Value> {
    let team = &state["agentTeam"];
    if team["transport"] != "native-agent-control" {
        return None;
    }
    let report = &inspection["agentTeam"];
    let overview = &report["overview"];
    let tasks = team_tasks(team, overview);
    let total = overview["totals"]["tasks"].as_u64().unwrap_or_default();
    let mut findings = team_findings(team);
    let mut deliveries = Vec::new();
    let mut team_source_bytes = 0;
    let reader = SourceReader::new(directory, state).ok();
    for reference in tail(&team["deliveries"], 16) {
        let mut view = json!({"id":reference["id"],"memberId":reference["agentId"],
            "taskId":reference["taskId"],"references":[]});
        if let Some(record) = delivery_record(runtime, state, reference) {
            let commit = record["commit"].as_str().unwrap_or_default();
            let verification = &record["verification"];
            let mut declarations = Vec::new();
            let mut proof_sources = Vec::new();
            let mut selected = HashSet::new();
            let snapshot = if let Some(reader) = &reader {
                reader
                    .snapshot(commit)
                    .await
                    .ok()
                    .filter(|source| record["sourceDigest"] == source.digest)
            } else {
                None
            };
            for declaration in rows(&record["declarations"]).iter().take(24) {
                let (Some(file), Some(name)) =
                    (declaration["file"].as_str(), declaration["name"].as_str())
                else {
                    continue;
                };
                let Some(receipt) = rows(&verification["results"])
                    .iter()
                    .find(|item| item["name"] == name)
                else {
                    continue;
                };
                declarations.push(json!({"file":file,"name":name,"type":preview(&declaration["type"]),
                    "checkedCommit":commit,"receipts":[{"id":report::digest(receipt),"status":verification["status"]}]}));
                if let Some(source) = snapshot.as_ref().and_then(|snapshot| snapshot.file(file))
                    && source.len() <= 128 << 10
                    && team_source_bytes + source.len() <= 768 << 10
                    && selected.insert(file)
                {
                    team_source_bytes += source.len();
                    proof_sources.push(json!({"file":file,"source":source}));
                }
            }
            view["proof"] = json!({"commit":record["commit"],"sourceDigest":record["sourceDigest"],
                "environmentDigest":state["environmentDigest"],"sources":proof_sources,"declarations":declarations});
            let targets: Vec<_> = rows(&report["contributions"]["declarations"]).iter()
                .filter(|row| row["deliveryId"] == reference["id"] && row["sourceCommit"] == commit)
                .flat_map(|row| {
                    rows(&row["targets"])
                        .iter()
                        .filter(|target| matches!(target["relation"].as_str(), Some("direct" | "indirect" | "referenced" | "target-proof")))
                        .map(|target| json!({"file":row["file"],"name":row["name"],"target":target["name"],"relation":target["relation"]}))
                })
                .take(24)
                .collect();
            view["references"] = targets.into();
            let mut finding = json!({"ref":format!("delivery:{}", reference["id"].as_str()?),
                "from":reference["agentId"],"taskId":reference["taskId"],"status":"recorded"});
            if let Some(summary) = reference.get("summary") {
                finding["text"] = preview(summary);
            }
            findings.push(finding);
        }
        deliveries.push(view);
    }
    let adoptions: Vec<_> = tail(&team["adoptions"], 24)
        .iter()
        .filter(|entry| {
            deliveries
                .iter()
                .any(|delivery| delivery["id"] == entry["deliveryId"])
        })
        .map(|entry| {
            pick(
                entry,
                &[
                    "id",
                    "deliveryId",
                    "targetId",
                    "status",
                    "commit",
                    "receiptId",
                    "error",
                ],
            )
        })
        .collect();
    Some(json!({
        "schema":"theorem-os.web-native-team.v1","runId":state["runId"],"maxAgents":report["maxAgents"],
        "memberCount":overview["totals"]["workers"],"transport":team["transport"],"taskCount":total,
        "taskOmissions":total.saturating_sub(tasks.len() as u64),"tasks":tasks,"findings":findings,
        "deliveries":deliveries,"adoptions":adoptions
    }))
}

pub(super) struct Observation {
    pub value: Value,
    pub catalog: Option<CatalogUpdate>,
}

pub(super) struct CatalogUpdate {
    pub key: String,
    pub value: Option<Value>,
    pub partial: bool,
}

/// The bridge serializes periodic and explicit captures through the same sequence store.
pub(super) fn capture(
    directory: &Path,
    output: &Path,
    web_run_id: &str,
    previous_catalog: (Option<String>, Option<Arc<Value>>),
) -> Result<Observation> {
    if output.parent() != Some(directory)
        || output.file_name().is_none_or(|name| name != "result.json")
        || !contained(directory, output)
        || web_run_id.is_empty()
    {
        return Err("web_bridge_active_run_invalid".into());
    }
    let lease = Lease::acquire(directory, "web-bridge.lock").map_err(error)?;
    let run = Run::open(output.to_str().ok_or("math_path_invalid")?).map_err(error)?;
    if !contained(directory, &run.state) {
        return Err("web_bridge_active_run_invalid".into());
    }
    let (state, result) = run.read_observation().map_err(error)?;
    let solver_run_id = state["runId"]
        .as_str()
        .ok_or("web_bridge_run_identity_changed")?;
    if state["worktree"].as_str().map(Path::new)
        != run.state.parent().map(|p| p.join("worktree")).as_deref()
        || !state["worktree"]
            .as_str()
            .is_some_and(|tree| contained(directory, Path::new(tree)))
    {
        return Err("web_bridge_active_run_invalid".into());
    }
    let runtime = run.state.parent().ok_or("web_bridge_active_run_invalid")?;
    let live = active_team(&state, runtime);
    let working = live.as_ref().unwrap_or(&state);
    let mut inspection = report::base(working, &result);
    report::details(&mut inspection, working);
    let exec = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(error)?;
    let (team, projection) = exec.block_on(async {
        tokio::join!(
            native_team(directory, runtime, working, &inspection),
            projection(directory, working)
        )
    });
    if let Some(team) = team {
        inspection
            .as_object_mut()
            .unwrap()
            .shift_remove("agentTeam");
        inspection["nativeTeam"] = team;
    }
    let mut declarations = artifacts::declarations(&run.state, &state);
    declarations.as_object_mut().unwrap().shift_remove("file");
    if declarations["status"] == "recorded" {
        let rows = declarations["declarations"].as_array_mut().unwrap();
        let count = rows.len();
        let mut bytes = 0;
        let mut keep = 0;
        for row in rows.iter().take(128) {
            bytes += serde_json::to_vec(row).map_err(error)?.len();
            if bytes > 4 << 20 {
                break;
            }
            keep += 1;
        }
        rows.truncate(keep);
        declarations["omitted"] = (count - keep).into();
    } else if declarations["status"] == "unknown" {
        declarations["reason"] = "web_declaration_artifacts_unavailable".into();
    }
    let cooperation = &state["cooperation"];
    let records: Vec<_> = rows(&cooperation["tasks"])
        .iter()
        .chain(rows(&cooperation["history"]))
        .map(|record| pick(record, &["task", "proof", "integratedCheck", "finding"]))
        .collect();
    let key = report::digest(&json!({
        "runId":state["runId"], "records":records, "deliveries":cooperation["deliveries"],
        "teamDeliveries":working["agentTeam"]["deliveries"],"declarations":declarations["digest"],
        "result":result["solution_commit"],"verification":result["evaluator"]["verification"],
    }));
    let catalog = if previous_catalog.0.as_deref() == Some(&key) {
        None
    } else {
        let (value, partial) = match knowledge::capture_run(
            &run.state,
            &state,
            live.as_ref(),
            &result,
            previous_catalog.1.as_deref(),
        ) {
            Ok((value, skipped)) => (value, skipped != 0),
            Err(_) => (None, true),
        };
        Some(CatalogUpdate {
            key,
            value,
            partial,
        })
    };
    let mut observation = json!({
        "schema":"theorem-os.web-observation.v1","webRunId":web_run_id,"solverRunId":solver_run_id,
        "sequence":0,"observedAt":"","evidence":"recorded-not-replayed","acceptance":"not-assessed",
        "snapshot":inspection["snapshot"],"inspection":inspection,"plan":plan(&state),"sources":projection.sources,
        "checks":projection.checks,"guidance":[],"declarations":declarations,"deliveries":rows(&state["cooperation"]["deliveries"]),
        "history":[],"coverage":{
            "sources":if projection.source_partial{"partial"}else{"recorded"},
            "checks":if projection.check_partial{"partial"}else{"recorded"},
        },
    });
    let digest = report::digest(&observation);
    let meta_file = directory.join("web-bridge.json");
    let previous = if meta_file.try_exists().map_err(error)? {
        let previous: Value =
            serde_json::from_str(&io::text(&meta_file, 32 * 1024)?).map_err(error)?;
        if previous["schema"] != META_SCHEMA
            || previous["webRunId"] != web_run_id
            || previous["solverRunId"] != solver_run_id
        {
            return Err("web_bridge_run_identity_changed".into());
        }
        previous
    } else {
        Value::Null
    };
    let old_sequence = if previous.is_null() {
        0
    } else {
        previous["sequence"]
            .as_u64()
            .ok_or("web_bridge_sequence_invalid")?
    };
    let sequence = old_sequence
        .checked_add(u64::from(previous["contentDigest"] != digest))
        .filter(|value| (1..=(1_u64 << 53) - 1).contains(value))
        .ok_or("web_bridge_sequence_invalid")?;
    if sequence != old_sequence {
        crate::startup::write(
            &meta_file,
            &json!({
                "schema":META_SCHEMA,"webRunId":web_run_id,"solverRunId":solver_run_id,
                "sequence":sequence,"contentDigest":digest,
            }),
            0o600,
            &lease,
        )
        .map_err(error)?;
    }
    observation["sequence"] = sequence.into();
    observation["observedAt"] = super::now().into();
    Ok(Observation {
        value: observation,
        catalog,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    fn git(worktree: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(["-C", worktree.to_str().unwrap()])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    #[test]
    fn source_and_partial_target_verdicts_stay_bound_to_the_checked_commit() {
        let directory = tempfile::tempdir().unwrap();
        let worktree = directory.path().join("worktree");
        let source_path = worktree.join("project/Submission.lean");
        let source = "theorem first : True := by trivial\ntheorem second : True := by sorry\n";
        fs::create_dir_all(source_path.parent().unwrap()).unwrap();
        fs::write(&source_path, source).unwrap();
        git(&worktree, &["init", "-q"]);
        git(&worktree, &["add", "project/Submission.lean"]);
        git(
            &worktree,
            &[
                "-c",
                "user.name=TheoremOS",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--no-gpg-sign",
                "-qm",
                "Fixture",
            ],
        );
        let commit = git(&worktree, &["rev-parse", "HEAD"]);
        fs::write(&source_path, "unsaved candidate").unwrap();
        let source_digest = report::digest(&json!([["Submission.lean", hash(source)]]));
        let target = |name, declaration_hash| json!({"proofPath":"Submission.lean","theoremName":name,"declarationHash":declaration_hash});
        let mut state = json!({
            "worktree":worktree,"environmentDigest":"e".repeat(64),
            "problem":{"projectRelative":"project","ownedFiles":["Submission.lean"],"baseCommit":commit,
                "contract":{"statementHash":"s".repeat(64),"leanStatementHash":"l".repeat(64)},
                "targets":[target("first","a".repeat(64)),target("second","b".repeat(64))]},
            "check":{"commit":commit,"sourceDigest":source_digest,"passed":false,"verification":{
                "schema":"deepscientist.mathematics.verification-batch/v1","targetCommit":commit,"status":"failed",
                "results":[]
            }}
        });
        let receipt = |name, status, declaration_hash| {
            json!({"receiptId":format!("fixture-{name}"),"targetCommit":commit,"proofPath":"Submission.lean",
                "theoremName":name,"claim":"statement","statementHash":"s".repeat(64),"leanStatementHash":"l".repeat(64),
                "sourceDeclarationHash":declaration_hash,"status":status})
        };
        state["check"]["verification"]["results"] = json!([
            receipt("first", "kernel_verified", "a".repeat(64)),
            receipt("second", "failed", "b".repeat(64))
        ]);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let projected = runtime.block_on(projection(directory.path(), &state));
        assert_eq!(projected.sources.len(), 2);
        assert!(
            projected
                .sources
                .iter()
                .all(|item| item["commit"] == commit && item["source"] == source)
        );
        assert_eq!(projected.checks.len(), 2);
        assert_eq!(projected.checks[0]["record"]["passed"], true);
        assert_eq!(projected.checks[1]["record"]["passed"], false);
        assert!(
            projected
                .checks
                .iter()
                .all(|item| item["record"]["originalProblemPassed"] == false
                    && item["record"]["acceptance"] == "not-assessed")
        );

        state["check"]["sourceDigest"] = "f".repeat(64).into();
        let projected = runtime.block_on(projection(directory.path(), &state));
        assert!(projected.sources.is_empty() && projected.checks.is_empty());
        assert!(projected.source_partial && projected.check_partial);
    }
}
