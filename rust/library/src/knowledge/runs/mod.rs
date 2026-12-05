//! Import historical declarations only when the selected Git sources match their recorded checks.
mod admission;
mod artifacts;
pub(crate) mod demand;
mod goals;
pub(crate) use artifacts::{checked as checked_artifact, selected_records};
mod findings;
mod routes;
pub use routes::closed_goals;
mod tasks;
pub(super) mod team;
use super::{
    Result,
    archive::{allowed, arr, digest_json},
    build::Builder,
};
use crate::{catalog::hash, io};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Duration,
};
pub(crate) use team::contribution_report;

const LIMIT: usize = 32 * 1024 * 1024;
const INVALID: &str = "math_knowledge_run_record_invalid";
fn error(reason: &str) -> String {
    format!("math_knowledge_run_{reason}")
}
fn oid(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| matches!(s.len(), 40 | 64) && crate::catalog::hex(s))
}
fn safe(dir: &str) -> bool {
    !dir.contains(['\\', '\0']) && dir.split('/').all(|p| !p.is_empty() && !p.starts_with('.'))
}
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.),
        _ => true,
    }
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().ok_or_else(|| INVALID.into())
}
fn strings(v: &Value) -> Result<Vec<&str>> {
    v.as_array()
        .ok_or_else(|| INVALID.to_owned())?
        .iter()
        .map(|v| v.as_str().ok_or_else(|| INVALID.to_owned()))
        .collect()
}
pub use theoremos_solver::projection::assignment::task_version;
struct Snapshot {
    files: Map<String, Value>,
    owned_digest: String,
}
struct Reader {
    git: tokio::runtime::Runtime,
    env: HashMap<String, String>,
    snapshots: HashMap<String, Snapshot>,
}
impl Reader {
    fn new() -> Result<Self> {
        Ok(Self {
            git: tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?,
            env: std::env::vars().collect(),
            snapshots: HashMap::new(),
        })
    }
    fn command(&self, root: &str, args: Vec<String>) -> Result<Vec<u8>> {
        let result = self.git.block_on(theoremos_solver::git::run(
            root,
            &args,
            &self.env,
            &[],
            1024 * 1024,
            Duration::from_secs(30),
        ));
        if result.error.is_some() || !result.status.is_some_and(|s| s.success()) {
            return Err(error("source_unavailable"));
        }
        Ok(result.stdout)
    }
    fn committed_files(
        &self,
        roots: &[&str],
        commit: &str,
        project: &str,
        names: &[&str],
    ) -> Result<Map<String, Value>> {
        let paths: Vec<_> = names
            .iter()
            .map(|name| {
                if project.is_empty() {
                    name.to_string()
                } else {
                    format!("{project}/{name}")
                }
            })
            .collect();
        for root in roots {
            if io::canonical(Path::new(root)).is_err() {
                continue;
            }
            let args = ["ls-tree", "--full-tree", "-z", commit, "--"]
                .into_iter()
                .map(str::to_owned)
                .chain(paths.iter().cloned())
                .collect();
            let Ok(tree) = self.command(root, args) else {
                continue;
            };
            let tree = String::from_utf8_lossy(&tree);
            let modes: HashMap<_, _> = tree
                .split('\0')
                .filter_map(|r| {
                    let (prefix, path) = r.split_once('\t')?;
                    let mut fields = prefix.split(' ');
                    let mode = fields.next()?;
                    if fields.next() != Some("blob") {
                        return None;
                    }
                    Some((path, mode))
                })
                .collect();
            if paths.iter().any(|p| !modes.contains_key(p.as_str())) {
                continue;
            }
            if paths
                .iter()
                .any(|p| !matches!(modes[p.as_str()], "100644" | "100755"))
            {
                return Err(error("forbidden_source"));
            }
            let mut files = Map::new();
            for (name, path) in names.iter().zip(&paths) {
                let Ok(bytes) = self.command(root, vec!["show".into(), format!("{commit}:{path}")])
                else {
                    break;
                };
                let Ok(source) = String::from_utf8(bytes) else {
                    break;
                };
                files.insert(
                    (*name).into(),
                    source.strip_prefix('\u{feff}').unwrap_or(&source).into(),
                );
            }
            if files.len() == names.len() {
                return Ok(files);
            }
        }
        Err(error("source_unavailable"))
    }
    fn files<'a>(
        &'a mut self,
        state: &Value,
        proof: &Value,
        root_file: &str,
        archive: Option<&str>,
    ) -> Result<&'a Map<String, Value>> {
        let problem = &state["problem"];
        let owned = strings(&problem["ownedFiles"])?;
        let project = text(problem, "projectRelative")?;
        if !owned.contains(&root_file) || !safe(project) || owned.iter().any(|f| !allowed(f)) {
            return Err(error("forbidden_source"));
        }
        let trusted = problem["trustedFiles"].as_object().ok_or(INVALID)?;
        let names = super::archive::strings(
            owned
                .iter()
                .copied()
                .chain(trusted.keys().map(String::as_str).filter(|f| allowed(f))),
        );
        if names.is_empty() || names.len() > 4096 {
            return Err(error("source_selection_invalid"));
        }
        let roots = match archive {
            Some(dir) => vec![dir],
            None => roots(state),
        };
        let commit = text(proof, "commit")?;
        let key = digest_json(&json!([roots, commit, project, names, owned]));
        if !self.snapshots.contains_key(&key) {
            let files = self.committed_files(&roots, commit, project, &names)?;
            let projection = owned
                .iter()
                .map(|f| json!([f, hash(files[*f].as_str().unwrap())]))
                .collect();
            self.snapshots.insert(
                key.clone(),
                Snapshot {
                    files,
                    owned_digest: digest_json(&Value::Array(projection)),
                },
            );
        }
        let snapshot = &self.snapshots[&key];
        if proof["sourceDigest"] != snapshot.owned_digest {
            return Err(error("source_digest_mismatch"));
        }
        for file in names {
            if trusted
                .get(file)
                .is_some_and(|digest| *digest != hash(snapshot.files[file].as_str().unwrap()))
            {
                return Err(error("trusted_source_mismatch"));
            }
        }
        Ok(&snapshot.files)
    }
}
fn roots(state: &Value) -> Vec<&str> {
    let mut seen = HashSet::new();
    [
        state["problem"]["workspace"].as_str(),
        state["worktree"].as_str(),
    ]
    .into_iter()
    .chain(
        arr(&state["workers"])
            .iter()
            .map(|w| w["worktree"].as_str()),
    )
    .flatten()
    .filter(|r| Path::new(r).is_absolute() && seen.insert(*r))
    .collect()
}
fn state_from(file: &Path) -> Result<(Value, String)> {
    if file.file_name().and_then(|v| v.to_str()) != Some("state.json") {
        return Err(error("state_path_invalid"));
    }
    io::canonical(file)?;
    let source = io::text(file, LIMIT)?;
    let raw = serde_json::from_str(&source).map_err(|_| error("state_invalid"))?;
    let state = theoremos_solver::archive::parse(&raw)?;
    if io::text(file, LIMIT)? != source {
        return Err(error("state_changed"));
    }
    Ok((state, hash(&source)))
}
pub(super) fn import(
    inputs: &[Value],
    include_findings: bool,
    builder: &mut Builder,
) -> Result<()> {
    let mut reader = Reader::new()?;
    let mut seen = HashSet::new();
    for input in inputs {
        let input = input.as_str().ok_or(INVALID)?;
        if !seen.insert(input) {
            continue;
        }
        let file = io::absolute(Path::new(input))?;
        let Ok((state, digest)) = state_from(&file) else {
            builder
                .skipped
                .push(json!({"source":file,"reason":error("state_invalid")}));
            continue;
        };
        records(
            &mut reader,
            &state,
            &file,
            &digest,
            include_findings,
            builder,
        );
    }
    Ok(())
}

fn records(
    reader: &mut Reader,
    state: &Value,
    file: &Path,
    digest: &str,
    include_findings: bool,
    builder: &mut Builder,
) {
    let declarations = file.with_file_name("declarations.json");
    if declarations.exists() {
        artifacts::import(reader, state, &declarations, builder);
    }
    let cooperation = &state["cooperation"];
    for record in arr(&cooperation["tasks"])
        .iter()
        .chain(arr(&cooperation["history"]))
    {
        let task = &record["task"];
        if !matches!(task["kind"].as_str(), Some("lemma" | "goal"))
            || record.get("proof").is_none() && record.get("integratedCheck").is_none()
        {
            continue;
        }
        if let Err(reason) = tasks::candidate(reader, state, record, file, digest, builder) {
            let mut skipped = json!({"source":file});
            if let Some(name) = task.get("theoremName") {
                skipped["name"] = name.clone();
            }
            skipped["reason"] = reason.into();
            builder.skipped.push(skipped);
        }
    }
    if include_findings {
        findings::import(reader, state, file, digest, builder);
    }
}

/// Build on the previously validated catalog for this worker. The saved
/// run and the result were admitted together by the observation bridge.
pub fn capture_run(
    file: &Path,
    expected_state: &Value,
    live_team: Option<&Value>,
    result: &Value,
    previous: Option<&Value>,
) -> Result<(Option<Value>, usize)> {
    let (state, digest) = state_from(file)?;
    if state != *expected_state {
        return Err(error("state_changed"));
    }
    let mut reader = Reader::new()?;
    let mut builder = Builder::with_catalog(previous.cloned());
    records(&mut reader, &state, file, &digest, true, &mut builder);
    let team_state = live_team.unwrap_or(&state);
    if team_state["agentTeam"]["transport"] == "native-agent-control" {
        team::capture(file, team_state, &mut reader, &mut builder)?;
    }
    if result["status"] == "evaluated_passed"
        && let Err(reason) =
            goals::accepted(&mut reader, &state, result, file, &digest, &mut builder)
    {
        builder.skipped.push(json!({"source":file,"reason":reason}));
    }
    let skipped = builder.skipped.len();
    if builder.count == 0 && builder.finding_count == 0 {
        return Ok((None, skipped));
    }
    let catalog = super::archive::Archive::validate_inline(builder.finish())?;
    Ok((Some(catalog), skipped))
}
