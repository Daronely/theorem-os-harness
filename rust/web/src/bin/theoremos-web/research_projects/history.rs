//! Resolve history records from their original evidence and current research grants.
pub(super) mod evidence;

use super::{ReadError, Value, digest, json, record, rows, view};
use crate::{run_list, run_observations};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};
use theoremos_lean::configuration::canonical_json;
use url::form_urlencoded::Serializer;

const MISSING: ReadError = ReadError::Http(404, "研究记录不存在或不属于当前会话。");

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn copy(value: &mut Value, field: &str, source: Option<&Value>) {
    if let Some(source) = source {
        value[field] = source.clone();
    } else {
        value.as_object_mut().unwrap().shift_remove(field);
    }
}

fn join<'a>(lookup: impl IntoIterator<Item = &'a str>) -> String {
    lookup
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn href<'a>(page: &str, params: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    let query = Serializer::new(String::new()).extend_pairs(params).finish();
    format!("{page}?{query}")
}

fn run_href(run: &str, project: Option<&str>, task: Option<&Value>) -> String {
    let mut params = vec![("run", run)];
    if let Some(project) = project {
        params.push(("project", project));
    }
    if let Some(task) = task {
        params.extend([
            ("task", string(&task["id"])),
            ("taskVersion", string(&task["version"])),
        ]);
        if let Some(commit) = task["commit"].as_str().filter(|commit| !commit.is_empty()) {
            params.push(("commit", commit));
        }
    }
    href("problem.html", params)
}

fn history_href(id: &str) -> String {
    href("workspace.html", [("tab", "search"), ("history", id)])
}

fn observation_ref(observation: &Value) -> Value {
    json!({"sequence":observation["sequence"],"stateDigest":observation["snapshot"]["stateDigest"]})
}

pub(super) fn observations(root: &Path, owner: &str, run: &Value) -> Result<Vec<Value>, ReadError> {
    let run_id = string(&run["id"]);
    let directory = root
        .join("owners")
        .join(digest(owner))
        .join("runs")
        .join(run_id);
    let mut frames = run_observations::observations(&directory, None)?;
    if run["observation"].is_object() {
        frames.push(run["observation"].clone());
    }
    // Match the original Map keyed by sequence and state digest. Its latest
    // value wins, while ties keep their order in the observation journal.
    let mut unique = Vec::new();
    let mut indexes = HashMap::new();
    for frame in frames
        .into_iter()
        .filter(|frame| frame["webRunId"] == run_id)
    {
        let key = format!(
            "{}:{}",
            frame["sequence"],
            string(&frame["snapshot"]["stateDigest"])
        );
        let index = indexes.entry(key).or_insert(unique.len());
        if *index == unique.len() {
            unique.push(frame);
        } else {
            unique[*index] = frame;
        }
    }
    unique.sort_by_key(|frame| frame["sequence"].as_u64());
    Ok(unique)
}

struct Records<'a> {
    wanted: Option<&'a str>,
    items: serde_json::Map<String, Value>,
}

impl Records<'_> {
    fn includes(&self, id: &str) -> bool {
        self.wanted.is_none_or(|wanted| wanted == id)
    }

    fn save(&mut self, value: Value) -> bool {
        self.items
            .entry(string(&value["id"]).to_owned())
            .or_insert(value);
        self.wanted.is_some()
    }
}

fn run_records(run: &Value, project: Option<&str>, frames: &[Value], output: &mut Records<'_>) {
    let run_id = string(&run["id"]);
    let mut signatures = HashSet::new();
    for frame in frames {
        for observed in rows(&frame["inspection"]["tasks"])
            .iter()
            .chain(rows(&frame["history"]))
        {
            let task = evidence::task(observed, frame, |task| {
                run_href(run_id, project, Some(task))
            });
            let mut signature = json!({"task":observed,"checks":task["checks"]});
            copy(
                &mut signature,
                "environment",
                frame["inspection"]["configuration"].get("environmentDigest"),
            );
            let signature = canonical_json(&signature);
            let id = digest(&format!(
                "history:{run_id}:{}:{}:{}:{}",
                frame["sequence"],
                string(&frame["snapshot"]["stateDigest"]),
                string(&task["id"]),
                digest(&signature),
            ));
            if !signatures.insert(signature) || !output.includes(&id) {
                continue;
            }
            let mut value = json!({
                "id":id,"kind":"history","title":task["title"],"context":run["title"],
                "text":evidence::task_text(&task,frame),"updatedAt":frame["observedAt"],
                "version":task["version"],"task":task,"observationRef":observation_ref(frame),"href":history_href(&id),
            });
            if output.wanted.is_some()
                && ["commit", "sourceDigest", "environmentDigest"]
                    .into_iter()
                    .all(|field| !string(&task[field]).is_empty())
                && let Some(source) = frames
                    .iter()
                    .flat_map(|saved| rows(&saved["sources"]))
                    .find(|source| {
                        source["taskId"] == task["id"]
                            && source["taskVersion"] == task["version"]
                            && source["commit"] == task["commit"]
                            && source["sourceDigest"] == task["sourceDigest"]
                            && source["environmentDigest"] == task["environmentDigest"]
                            && source["source"]
                                .as_str()
                                .is_some_and(|text| source["sourceDigest"] == digest(text))
                    })
            {
                value["source"] = json!({"file":source["file"],"text":source["source"],"digest":source["sourceDigest"],"commit":source["commit"]});
            }
            if output.save(value) {
                return;
            }
        }
    }
    // Repeated check or decision IDs project the last observation, as in the
    // history records built for the existing workbench search.
    for frame in frames.iter().rev() {
        for decision in evidence::decisions(frame, |task| run_href(run_id, project, Some(task)))
            .into_iter()
            .map(|(_, value)| value)
        {
            let id = digest(&format!("decision:{run_id}:{}", canonical_json(&decision)));
            if output.includes(&id) {
                let body = join(
                    ["text", "reason", "delivery", "decision"]
                        .map(|key| string(&decision[key]))
                        .into_iter()
                        .chain(rows(&decision["evidenceRefs"]).iter().map(string)),
                );
                let mut value = json!({
                    "id":id,"kind":"decision","title":decision["text"],"context":run["title"],"text":body,
                    "updatedAt":frame["observedAt"],"observationRef":observation_ref(frame),
                    "originHref":run_href(run_id, project, None),"href":history_href(&id),
                });
                copy(&mut value, "version", decision.get("planVersion"));
                if output.save(value) {
                    return;
                }
            }
        }
        for check in rows(&frame["checks"]).iter().rev() {
            let id = digest(&format!(
                "check:{run_id}:{}:{}",
                string(&check["id"]),
                canonical_json(check)
            ));
            if output.includes(&id) {
                let mut value = json!({
                    "id":id,"kind":"history","title":check["id"],"context":run["title"],"updatedAt":frame["observedAt"],
                    "check":check,"observationRef":observation_ref(frame),
                    "text":format!("{}\n{}", string(&check["taskId"]), canonical_json(&check["record"])),
                    "href":history_href(&id),
                });
                copy(&mut value, "version", check.get("taskVersion"));
                if output.save(value) {
                    return;
                }
            }
        }
    }
}

fn version(value: &Value) -> String {
    match value {
        Value::Number(n) => n.to_string(),
        Value::Null => "undefined".into(),
        _ => string(value).into(),
    }
}

// Project-generated feedback and issue IDs are URL-safe. URLSearchParams
// encodes the query fields for older records in the same way as the browser.
fn project_records(project: &view::Project, detail: &Value, output: &mut Records<'_>) {
    let project_id = string(&detail["id"]);
    for feedback in rows(&detail["feedback"]).iter().rev() {
        let feedback_id = string(&feedback["id"]);
        let id = digest(&format!("feedback:{project_id}:{feedback_id}"));
        if !output.includes(&id) {
            continue;
        }
        let target = &feedback["target"];
        let mut params = vec![("id", project_id), ("feedback", feedback_id)];
        if target.is_object() {
            params.push(("run", string(&target["runId"])));
            if target["taskRef"].is_object() {
                params.push(("task", string(&target["taskRef"]["id"])));
                params.push(("taskVersion", string(&target["taskRef"]["version"])));
            }
        }
        let body = join(
            [
                string(&feedback["text"]),
                string(&feedback["decision"]["reason"]),
            ]
            .into_iter()
            .chain(
                rows(&feedback["reviewComments"])
                    .iter()
                    .map(|comment| string(&comment["text"])),
            )
            .chain(
                rows(&feedback["candidateRevision"]["responses"])
                    .iter()
                    .map(|response| string(&response["text"])),
            )
            .chain(
                rows(&feedback["decisionHistory"])
                    .iter()
                    .map(|decision| string(&decision["reason"])),
            )
            .chain(
                rows(&feedback["reviewHistory"])
                    .iter()
                    .map(|review| string(&review["text"])),
            )
            .chain(std::iter::once(string(&feedback["payload"]["source"]))),
        );
        let title = feedback["text"]
            .as_str()
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| string(&feedback["kind"]));
        if output.save(json!({
            "id":id,"kind":"decision","title":title,"context":detail["title"],"updatedAt":feedback["updatedAt"],
            "version":version(&feedback["revision"]),"href":history_href(&id),
            "originHref":format!("{}#feedback-{feedback_id}",href("theorems.html", params)),
            "text":body,
        })) {
            return;
        }
    }
    if detail["permissions"]["member"] == true {
        for issue in rows(&project.0["collaboration"]["issues"]).iter().rev() {
            let issue_id = string(&issue["id"]);
            let id = digest(&format!("issue:{project_id}:{issue_id}"));
            if !output.includes(&id) {
                continue;
            }
            let body = join(
                std::iter::once(string(&issue["text"]))
                    .chain(
                        rows(&issue["replies"])
                            .iter()
                            .map(|reply| string(&reply["text"])),
                    )
                    .chain(
                        rows(&issue["resolutionHistory"])
                            .iter()
                            .map(|resolution| string(&resolution["text"])),
                    )
                    .chain(std::iter::once(string(&issue["resolution"]["text"]))),
            );
            if output.save(json!({
                "id":id,"kind":"decision","title":issue["title"],"context":detail["title"],"text":body,
                "version":version(&issue["revision"]),"updatedAt":issue["updatedAt"],"href":history_href(&id),
                "originHref":format!("{}#issue-{issue_id}", href("theorems.html",[("id",project_id),("issue",issue_id)])),
            })) {
                return;
            }
        }
    }
}

fn is_digest(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn stage_records(
    viewer: &view::Viewer,
    projects: &[(view::Project, Value)],
    readable: &HashSet<String>,
    output: &mut Records<'_>,
) -> Result<(), ReadError> {
    let directory = viewer
        .root
        .join("owners")
        .join(digest(viewer.owner))
        .join("stage-conclusions");
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        if !entry
            .file_name()
            .to_str()
            .and_then(|file| file.strip_suffix(".json"))
            .is_some_and(is_digest)
        {
            continue;
        }
        let Some(saved) = record(&entry.path())? else {
            continue;
        };
        for stage in rows(&saved).iter().rev() {
            let id = digest(&format!("stage:{}", string(&stage["id"])));
            if !output.includes(&id) {
                continue;
            }
            let snapshot = &stage["snapshot"];
            let selected = &snapshot["selectedRunId"];
            if !readable.contains(string(selected))
                || rows(&snapshot["attempts"])
                    .iter()
                    .any(|attempt| !readable.contains(string(&attempt["id"])))
            {
                continue;
            }
            if let Some(project_id) = stage["projectId"].as_str().filter(|id| !id.is_empty())
                && !projects.iter().any(|(_, detail)| {
                    detail["id"] == project_id
                        && detail["permissions"]["member"] == true
                        && rows(&detail["runs"]).iter().any(|binding| {
                            binding["runId"] == *selected && binding["permissions"]["read"] == true
                        })
                })
            {
                continue;
            }
            let body = ["conclusion", "boundaries", "unresolved", "next"]
                .map(|field| string(&stage[field]).to_owned())
                .into_iter()
                .chain(rows(&snapshot["tasks"]).iter().map(|task| {
                    join(
                        ["title", "statement", "derivation", "finding"]
                            .map(|field| string(&task[field])),
                    )
                }))
                .collect::<Vec<_>>()
                .join("\n");
            let mut value = json!({
                "id":id,"kind":"stage","title":stage["title"],"context":snapshot["title"],
                "updatedAt":stage["createdAt"],"text":body,"version":stage["evidenceDigest"],
                "href":history_href(&id),
            });
            if output.wanted.is_some() {
                value["snapshot"] = snapshot.clone();
            }
            if output.save(value) {
                return Ok(());
            }
        }
    }
    Ok(())
}

pub(super) struct Run {
    pub owner: String,
    pub project: Option<String>,
    pub value: Value,
}

pub(super) struct Workspace {
    pub runs: Vec<Run>,
    pub projects: Vec<(view::Project, Value)>,
}

impl Workspace {
    pub fn read(viewer: &view::Viewer) -> Result<Self, ReadError> {
        let mut runs = run_list::read_owned_runs(viewer.root, viewer.owner)?
            .into_iter()
            .map(|value| Run {
                owner: viewer.owner.into(),
                project: None,
                value,
            })
            .collect::<Vec<_>>();
        let mut included = runs
            .iter()
            .map(|run| string(&run.value["id"]).to_owned())
            .collect::<HashSet<_>>();
        let mut projects = Vec::new();
        for (project, access) in view::visible_projects(viewer)? {
            let detail = project.detail(viewer)?;
            if access.member {
                for binding in rows(&detail["runs"]) {
                    let Some(id) = binding["runId"]
                        .as_str()
                        .filter(|id| !included.contains(*id))
                    else {
                        continue;
                    };
                    if binding["permissions"]["read"] != true {
                        continue;
                    }
                    let Some(owner) = rows(&project.0["bindings"])
                        .iter()
                        .find(|saved| saved["runId"] == id)
                        .and_then(|saved| saved["runOwner"].as_str())
                    else {
                        continue;
                    };
                    if let Some(value) = run_list::read_owned(viewer.root, owner, id)? {
                        runs.push(Run {
                            owner: owner.into(),
                            project: Some(string(&detail["id"]).into()),
                            value,
                        });
                        included.insert(id.into());
                    }
                }
            }
            projects.push((project, detail));
        }
        Ok(Self { runs, projects })
    }

    pub fn history(
        &self,
        viewer: &view::Viewer,
        wanted: Option<&str>,
    ) -> Result<Vec<Value>, ReadError> {
        let mut output = Records {
            wanted,
            items: serde_json::Map::new(),
        };
        let mut readable = HashSet::new();
        for run in &self.runs {
            let frames = observations(viewer.root, &run.owner, &run.value)?;
            run_records(&run.value, run.project.as_deref(), &frames, &mut output);
            if wanted.is_some() && !output.items.is_empty() {
                return Ok(output.items.into_values().collect());
            }
            readable.insert(string(&run.value["id"]).to_owned());
        }
        for (project, detail) in &self.projects {
            project_records(project, detail, &mut output);
            if wanted.is_some() && !output.items.is_empty() {
                return Ok(output.items.into_values().collect());
            }
        }
        stage_records(viewer, &self.projects, &readable, &mut output)?;
        Ok(output.items.into_values().collect())
    }
}

pub(super) fn read(viewer: &view::Viewer, wanted: &str) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(ReadError::Http(401, "请先登录。"));
    }
    if !is_digest(wanted) {
        return Err(MISSING);
    }
    Workspace::read(viewer)?
        .history(viewer, Some(wanted))?
        .pop()
        .ok_or(MISSING)
}
