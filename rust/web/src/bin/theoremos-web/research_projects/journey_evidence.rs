//! Read the exact source and Lean receipts behind a saved research journey.
use super::{
    ReadError, Value,
    history::{self, evidence},
    id, json, rows,
    view::{Project, Viewer, query_param, visible_projects},
};
use crate::{run_list, run_reads};
use std::collections::HashSet;
use theoremos_lean::configuration::canonical_json;
use url::{Url, form_urlencoded::Serializer};

const BAD_QUERY: ReadError = ReadError::Http(400, "研究路线请求格式无效。");
const MISSING: ReadError = ReadError::Http(404, "研究记录不存在。");
const NO_SOURCE: ReadError = ReadError::Http(404, "此任务的精确源码版本没有保存或已不可访问。");
const NO_BINDING: ReadError = ReadError::Http(404, "运行关联不存在。");

pub(crate) enum Route {
    Source,
    Check,
    Overview,
    Evolution,
    Record,
}

pub(super) struct Located {
    pub run: Value,
    pub project: Option<String>,
    pub frames: Vec<Value>,
}

fn binding<'a>(project: &'a Project, run_id: &str) -> Option<&'a Value> {
    rows(&project.0["bindings"])
        .iter()
        .find(|binding| binding["runId"] == run_id)
}

impl Located {
    pub(super) fn read(
        viewer: &Viewer,
        run_id: &str,
        explicit: Option<&str>,
    ) -> Result<Self, ReadError> {
        if viewer.owner == "public" {
            return Err(ReadError::Http(401, "请先登录。"));
        }
        let explicit = explicit.filter(|value| !value.is_empty());
        let key = |value: &str| id(value) && value.as_bytes()[0].is_ascii_alphanumeric();
        if !key(run_id) || explicit.is_some_and(|value| !key(value)) {
            return Err(BAD_QUERY);
        }
        let project = match explicit {
            Some(id) => Some(Project::read(viewer, id)?),
            None => visible_projects(viewer)?
                .into_iter()
                .filter(|(_, access)| access.member)
                .find_map(|(project, _)| {
                    let owner = binding(&project, run_id)?["runOwner"].as_str()?;
                    // A retired run is absent from the project's usable bindings.
                    match super::run(viewer.root, owner, run_id) {
                        Ok(Some(_)) => Some(Ok(project)),
                        Ok(None) => None,
                        Err(error) => Some(Err(error)),
                    }
                })
                .transpose()?,
        };
        let (owner, run) = if let Some(project) = &project {
            let binding = binding(project, run_id).ok_or(NO_BINDING)?;
            let owner = binding["runOwner"].as_str().ok_or(NO_BINDING)?;
            let private_access = owner == viewer.owner || project.access(viewer).member;
            if !private_access && binding["exposure"] != "public" {
                return Err(NO_BINDING);
            }
            let run = run_list::read_owned(viewer.root, owner, run_id)?.ok_or(NO_BINDING)?;
            if !private_access {
                return Err(ReadError::Http(403, "研究简报仅向有权查看运行的成员提供。"));
            }
            (owner, run)
        } else {
            let run = run_list::read_owned(viewer.root, viewer.owner, run_id)?
                .ok_or(ReadError::Http(404, "运行不存在或不属于当前会话。"))?;
            (viewer.owner, run)
        };
        Ok(Self {
            frames: history::observations(viewer.root, owner, &run)?,
            run,
            project: project
                .as_ref()
                .and_then(|project| project.0["project"]["id"].as_str().map(str::to_owned)),
        })
    }

    pub fn source_ref(&self, candidate: Source<'_>) -> Value {
        let Source { frame, source } = candidate;
        let mut reference = json!({
            "runId":self.run["id"],"taskId":source["taskId"],"taskVersion":source["taskVersion"],
            "commit":source["commit"],"sourceDigest":source["sourceDigest"],
            "environmentDigest":source["environmentDigest"],"file":source["file"],
            "observation":{"sequence":frame["sequence"],"stateDigest":frame["snapshot"]["stateDigest"]},
        });
        if let Some(project) = &self.project {
            reference["projectId"] = json!(project);
        }
        reference
    }

    pub fn source_view(&self, candidate: Source<'_>) -> Value {
        let Source { frame, source } = candidate;
        let mut result = json!({"ref":self.source_ref(candidate),"source":source});
        if let Some(task) = rows(&frame["inspection"]["tasks"])
            .iter()
            .chain(rows(&frame["history"]))
            .find(|task| task["id"] == source["taskId"] && task["version"] == source["taskVersion"])
        {
            let mut frozen = task.clone();
            frozen["proof"]["commit"] = source["commit"].clone();
            frozen["proof"]["sourceDigest"] = source["sourceDigest"].clone();
            let environment = json!({"inspection":{
                "configuration":{"environmentDigest":source["environmentDigest"]},
                "workers":frame["inspection"]["workers"],
            }});
            result["task"] =
                evidence::task_with_checks(&frozen, &environment, rows(&frame["checks"]), |_| {
                    let mut params = Serializer::new(String::new());
                    params.append_pair("run", text(&self.run["id"]));
                    if let Some(project) = &self.project {
                        params.append_pair("project", project);
                    }
                    params.extend_pairs([
                        ("tab", "route"),
                        ("task", text(&source["taskId"])),
                        ("taskVersion", text(&source["taskVersion"])),
                        ("commit", text(&source["commit"])),
                    ]);
                    format!("problem.html?{}", params.finish())
                });
        }
        result
    }
}

const SOURCE_FIELDS: [&str; 6] = [
    "taskId",
    "taskVersion",
    "commit",
    "sourceDigest",
    "environmentDigest",
    "file",
];

#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    pub source: &'a Value,
    frame: &'a Value,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn sources<'a>(
    frames: &'a [Value],
    task: &'a Value,
) -> impl Iterator<Item = Source<'a>> + Clone {
    let mut identities = HashSet::new();
    frames
        .iter()
        .flat_map(|frame| {
            rows(&frame["sources"])
                .iter()
                .map(|source| Source { frame, source })
        })
        .filter(move |item| {
            item.source["taskId"] == *task
                && identities.insert(SOURCE_FIELDS.map(|key| text(&item.source[key])))
        })
}

fn nonempty(value: &str) -> bool {
    !value.is_empty() && value.encode_utf16().count() <= 500
}

fn lower_hex(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn hash(value: &str) -> bool {
    value.len() == 64 && lower_hex(value)
}

fn source(viewer: &Viewer, url: &Url, run_id: &str) -> Result<Value, ReadError> {
    let reference = [
        "task",
        "taskVersion",
        "commit",
        "sourceDigest",
        "environmentDigest",
        "file",
    ]
    .map(|field| query_param(url, field).unwrap_or_default());
    let [task, version, commit, source_digest, environment, file] = reference.each_ref();
    if ![task, version, file]
        .into_iter()
        .all(|value| nonempty(value))
        || !matches!(commit.len(), 40 | 64)
        || !lower_hex(commit)
        || !hash(source_digest)
        || !hash(environment)
    {
        return Err(BAD_QUERY);
    }
    let located = Located::read(viewer, run_id, query_param(url, "project").as_deref())?;
    let task_id = json!(task);
    // The saved digest identifies the owned source snapshot. Select the text
    // from the observation that holds the full snapshot and file identity.
    let selected = sources(&located.frames, &task_id)
        .find(|item| {
            SOURCE_FIELDS
                .into_iter()
                .zip(&reference)
                .all(|(key, expected)| item.source[key] == *expected)
        })
        .ok_or(NO_SOURCE)?;
    Ok(located.source_view(selected))
}

pub(super) fn observation_ref(url: &Url) -> Result<Option<(u64, String)>, ReadError> {
    let at = query_param(url, "at");
    let state = query_param(url, "atState");
    if at.is_none() && state.is_none() {
        return Ok(None);
    }
    let sequence = at
        .as_deref()
        .and_then(run_reads::number)
        .filter(|value| *value > 0)
        .ok_or(BAD_QUERY)?;
    let state = state.filter(|value| hash(value)).ok_or(BAD_QUERY)?;
    Ok(Some((sequence, state)))
}

fn check(viewer: &Viewer, url: &Url, run_id: &str) -> Result<Value, ReadError> {
    let check_id = query_param(url, "check")
        .filter(|id| nonempty(id))
        .ok_or(BAD_QUERY)?;
    let located = Located::read(viewer, run_id, query_param(url, "project").as_deref())?;
    let mut frames = located.frames.as_slice();
    let mut result = json!({});
    if let Some((sequence, state)) = observation_ref(url)? {
        if !frames
            .iter()
            .any(|frame| frame["sequence"] == sequence && frame["snapshot"]["stateDigest"] == state)
        {
            return Err(MISSING);
        }
        frames = &frames[..frames
            .partition_point(|frame| frame["sequence"].as_u64().unwrap_or_default() <= sequence)];
        result["observation"] = json!({"sequence":sequence,"stateDigest":state});
    }
    let mut receipts = frames
        .iter()
        .flat_map(|frame| rows(&frame["checks"]))
        .filter(|receipt| receipt["id"] == check_id);
    let receipt = receipts.next().ok_or(MISSING)?;
    let signature = canonical_json(receipt);
    if receipts.any(|other| canonical_json(other) != signature) {
        return Err(MISSING);
    }
    result["receipt"] = receipt.clone();
    let mut matching = sources(frames, &receipt["taskId"]).filter(|item| {
        SOURCE_FIELDS[..5]
            .iter()
            .all(|key| item.source[*key] == receipt[*key])
    });
    if let Some(selected) = matching.next()
        && matching.next().is_none()
    {
        result["source"] = located.source_view(selected);
        let sequence = |item: Source<'_>| item.frame["sequence"].as_u64().unwrap_or_default();
        let earlier = sources(frames, &receipt["taskId"]).filter(|item| {
            sequence(*item) < sequence(selected)
                && item.source["commit"] != receipt["commit"]
                && item.source["file"] == selected.source["file"]
                && item.source["environmentDigest"] == receipt["environmentDigest"]
        });
        if let Some(previous) = earlier.clone().max_by_key(|item| sequence(*item))
            && earlier
                .filter(|item| sequence(*item) == sequence(previous))
                .count()
                == 1
        {
            result["previous"] = located.source_view(previous);
        }
    }
    Ok(result)
}

pub(super) fn read(
    viewer: &Viewer,
    conversations: &crate::conversations::Store,
    url: &Url,
    run_id: &str,
    route: Route,
) -> Result<Value, ReadError> {
    match route {
        Route::Source => source(viewer, url, run_id),
        Route::Check => check(viewer, url, run_id),
        Route::Overview => super::journey::overview(viewer, conversations, url, run_id),
        Route::Evolution => super::journey::evolution(viewer, conversations, url, run_id),
        Route::Record => super::changes::saved_record(viewer, conversations, url, run_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn reads_frozen_source_and_receipts_under_current_project_grants() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let run_id = "fixture-run";
        let owner = "account:owner";
        let member = Viewer::new(root, "account:member").unwrap();
        let run_dir = root
            .join("owners")
            .join(super::super::digest(owner))
            .join("runs")
            .join(run_id);
        let project_file = root.join("research/projects/fixture-project.json");
        let mut project = json!({
            "owner":owner,
            "project":{"id":"fixture-project","visibility":"public","members":[{"researcherId":member.researcher,"role":"reader"}]},
            "bindings":[{"runId":run_id,"runOwner":owner,"exposure":"public"}],
        });
        write_record(&project_file, &project).unwrap();
        let environment = "f".repeat(64);
        let make_source = |version: &str, digit: &str, lean: &str| {
            json!({"taskId":"target","taskVersion":version,"commit":digit.repeat(40),
                "sourceDigest":digit.repeat(64),"environmentDigest":environment,"file":"Fixture.lean","source":lean})
        };
        let first_source = make_source("v1", "a", "first source");
        let exact_source = make_source("v2", "b", "saved source");
        let latest_source = make_source("v3", "c", "new source");
        let receipt = |source: &Value| {
            json!({"id":"same-check","taskId":"target","taskVersion":source["taskVersion"],
                "commit":source["commit"],"sourceDigest":source["sourceDigest"],"environmentDigest":environment,
                "record":{"passed":true}})
        };
        let saved_check = receipt(&exact_source);
        let frame = |sequence: u64, state: &str, source: &Value, checks: Vec<Value>| {
            json!({"webRunId":run_id,"sequence":sequence,"snapshot":{"stateDigest":state.repeat(64)},
                "sources":[source],"checks":checks,"inspection":{"workers":[],"configuration":{"environmentDigest":"later configuration"},
                "tasks":[{"id":"target","version":source["taskVersion"],"proof":{"commit":"later commit"}}]}})
        };
        for (sequence, value) in [
            (1, frame(1, "1", &first_source, vec![])),
            (2, frame(2, "2", &exact_source, vec![saved_check.clone()])),
            (
                3,
                frame(3, "3", &latest_source, vec![receipt(&latest_source)]),
            ),
        ] {
            write_record(
                &run_dir
                    .join("observations")
                    .join(format!("{sequence}.json")),
                &value,
            )
            .unwrap();
        }
        write_record(
            &run_dir.join("run.json"),
            &json!({"owner":owner,"run":{"id":run_id},"observationSequence":3}),
        )
        .unwrap();

        let base = Url::parse("http://localhost/").unwrap();
        let mut source_url = base.clone();
        source_url.query_pairs_mut().extend_pairs([
            ("task", "target"),
            ("taskVersion", "v2"),
            ("commit", text(&exact_source["commit"])),
            ("sourceDigest", text(&exact_source["sourceDigest"])),
            ("environmentDigest", &environment),
            ("file", "Fixture.lean"),
        ]);
        let saved = source(&member, &source_url, run_id).unwrap();
        assert_eq!(saved["source"], exact_source);
        assert_eq!(saved["ref"]["projectId"], "fixture-project");
        assert_eq!(saved["ref"]["observation"]["sequence"], 2);
        assert_eq!(saved["task"]["commit"], exact_source["commit"]);
        assert_eq!(
            saved["task"]["checks"],
            json!([{"id":"same-check","passed":true}])
        );

        let check_url = base.join("?check=same-check").unwrap();
        assert!(matches!(
            check(&member, &check_url, run_id),
            Err(ReadError::Http(404, _))
        ));
        let mut frozen_url = check_url.clone();
        frozen_url
            .query_pairs_mut()
            .append_pair("at", "2")
            .append_pair("atState", &"2".repeat(64));
        let evidence = check(&member, &frozen_url, run_id).unwrap();
        assert_eq!(evidence["receipt"], saved_check);
        assert_eq!(evidence["source"], saved);
        assert_eq!(evidence["previous"]["source"], first_source);
        assert_eq!(evidence["observation"], saved["ref"]["observation"]);

        project["project"]["members"] = json!([]);
        write_record(&project_file, &project).unwrap();
        frozen_url
            .query_pairs_mut()
            .append_pair("project", "fixture-project");
        assert!(matches!(
            check(&member, &frozen_url, run_id),
            Err(ReadError::Http(403, _))
        ));
        assert!(matches!(
            source(&member, &source_url, run_id),
            Err(ReadError::Http(404, _))
        ));
    }
}
