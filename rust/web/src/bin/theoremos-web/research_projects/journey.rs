//! Project saved proof attempts and the research timeline.
use super::{
    ReadError, Value, brief, digest,
    history::evidence,
    journey_evidence::{Located, observation_ref, sources},
    json, rows,
    view::{Viewer, query_param},
};
use crate::{conversations, run_list};
use serde_json::Map;
use std::collections::{HashMap, HashSet};
use theoremos_lean::configuration::canonical_json;
use url::{Url, form_urlencoded::Serializer};

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

pub(super) fn href<'a>(
    located: &'a Located,
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> String {
    let mut query = Serializer::new(String::new());
    query.append_pair("run", text(&located.run["id"]));
    if let Some(project) = &located.project {
        query.append_pair("project", project);
    }
    query.extend_pairs(fields);
    format!("problem.html?{}", query.finish())
}

fn position(frame: &Value) -> Value {
    json!({"sequence":frame["sequence"],"stateDigest":frame["snapshot"]["stateDigest"]})
}

pub(super) fn problem(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    located: &Located,
) -> Result<Value, ReadError> {
    let mut url = url.clone();
    url.set_query(None);
    if let Some(project) = &located.project {
        url.query_pairs_mut().append_pair("project", project);
    }
    brief::read(viewer, conversations, &url, text(&located.run["id"]), true)
}

fn checks(frames: &[Value]) -> Vec<Value> {
    let mut saved = Map::new();
    for receipt in frames.iter().flat_map(|frame| rows(&frame["checks"])) {
        saved.insert(text(&receipt["id"]).to_owned(), receipt.clone());
    }
    saved.into_values().collect()
}

fn attempt(located: &Located, problem: &Value, frames: &[Value], frozen: bool) -> Value {
    let run = &located.run;
    let brief = &problem["brief"];
    let tasks = rows(&brief["tasks"]);
    let tasks = tasks
        .iter()
        .map(|task| {
            let mut candidates = sources(frames, &task["id"]).filter(|saved| {
                ["commit", "sourceDigest", "environmentDigest"]
                    .iter()
                    .all(|field| {
                        !text(&task[*field]).is_empty() && saved.source[*field] == task[*field]
                    })
                    && saved.source["taskVersion"] == task["version"]
            });
            let first = candidates.next();
            let dependents = tasks
                .iter()
                .filter(|other| rows(&other["dependsOn"]).contains(&task["id"]))
                .map(|other| &other["id"])
                .collect::<Vec<_>>();
            let mut view = json!({"task":task,"sourceStatus":"unrecorded","dependents":dependents});
            if let Some(first) = first {
                if candidates.next().is_some() {
                    view["sourceStatus"] = "ambiguous".into();
                } else {
                    view["sourceStatus"] = "available".into();
                    view["source"] = located.source_ref(first);
                }
            }
            view
        })
        .collect::<Vec<_>>();

    let mut view = json!({
        "id":run["id"],"title":run["title"],"status":brief["status"],"accepted":brief["accepted"],
        "createdAt":run["createdAt"],"href":href(located,[("tab","route")]),
        "statement":brief["statement"],"sourceDigest":brief["sourceDigest"],
        "tasks":tasks,"checks":checks(frames),"decisions":brief["decisions"],
    });
    if let Some(project) = &located.project {
        view["projectId"] = json!(project);
    }
    if let Some(version) = rows(&problem["project"]["runs"])
        .iter()
        .find(|binding| binding["runId"] == run["id"])
        .and_then(|binding| binding.get("statementVersionId"))
    {
        view["statementVersionId"] = version.clone();
    }
    if let Some(observation) = problem.get("observationRef") {
        view["observation"] = observation.clone();
    }
    if !frozen
        && let Some(failure) = run["failure"]
            .get("kind")
            .or_else(|| run.get("error"))
            .filter(|failure| !failure.is_null())
    {
        view["failure"] = failure.clone();
    }
    view
}

pub(super) struct Journey<'a> {
    viewer: &'a Viewer<'a>,
    url: &'a Url,
    conversations: &'a conversations::Store,
    pub attempts: Vec<(Located, Value)>,
    known: HashSet<String>,
}

impl Journey<'_> {
    fn add(&mut self, id: &str, project: Option<&str>) -> Result<(), ReadError> {
        if self.known.contains(id) {
            return Ok(());
        }
        let load = |context| {
            let located = Located::read(self.viewer, id, context)?;
            let problem = problem(self.viewer, self.conversations, self.url, &located)?;
            Ok((located, problem))
        };
        let selected = match load(project) {
            Err(ReadError::Http(403 | 404, _)) if project.is_some() => load(None),
            result => result,
        };
        match selected {
            Ok(attempt) => {
                self.attempts.push(attempt);
                self.known.insert(id.to_owned());
            }
            Err(ReadError::Http(403 | 404, _)) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

pub(super) fn overview(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run_id: &str,
) -> Result<Value, ReadError> {
    let journey = collect(viewer, conversations, url, run_id)?;
    Ok(journey.overview())
}

pub(super) fn collect<'a>(
    viewer: &'a Viewer<'a>,
    conversations: &'a conversations::Store,
    url: &'a Url,
    run_id: &str,
) -> Result<Journey<'a>, ReadError> {
    let selected = Located::read(viewer, run_id, query_param(url, "project").as_deref())?;
    let selected_problem = problem(viewer, conversations, url, &selected)?;
    let project = selected.project.clone();
    let candidates = if selected_problem["project"]["permissions"]["member"] == true {
        rows(&selected_problem["project"]["runs"])
            .iter()
            .map(|binding| text(&binding["runId"]).to_owned())
            .collect::<Vec<_>>()
    } else {
        rows(&selected_problem["brief"]["attempts"])
            .iter()
            .map(|attempt| text(&attempt["id"]).to_owned())
            .collect::<Vec<_>>()
    };
    let mut journey = Journey {
        viewer,
        url,
        conversations,
        attempts: vec![(selected, selected_problem)],
        known: HashSet::from([run_id.to_owned()]),
    };
    for id in candidates {
        journey.add(&id, project.as_deref())?;
    }
    let mut index = 0;
    while index < journey.attempts.len() {
        let (located, _) = &journey.attempts[index];
        if let Some(origin) = located.run["continueFrom"]["runId"].as_str() {
            let origin = origin.to_owned();
            let project = located.project.clone();
            journey.add(&origin, project.as_deref())?;
        }
        index += 1;
    }

    // Follow recorded continuation links even when a new attempt changed the statement.
    let owned = run_list::read_owned_runs(viewer.root, viewer.owner)?;
    loop {
        let before = journey.known.len();
        for run in &owned {
            if run["continueFrom"]["runId"]
                .as_str()
                .is_some_and(|origin| journey.known.contains(origin))
            {
                journey.add(text(&run["id"]), None)?;
            }
        }
        if journey.known.len() == before {
            break;
        }
    }

    Ok(journey)
}

impl Journey<'_> {
    pub fn projected_attempts(&self) -> Vec<Value> {
        let mut attempts = self
            .attempts
            .iter()
            .map(|(located, problem)| attempt(located, problem, &located.frames, false))
            .collect::<Vec<_>>();
        attempts.sort_by(|a, b| {
            text(&a["createdAt"])
                .cmp(text(&b["createdAt"]))
                .then_with(|| text(&a["id"]).cmp(text(&b["id"])))
        });
        attempts
    }

    fn overview(&self) -> Value {
        let attempts = self.projected_attempts();
        let by_id = self
            .attempts
            .iter()
            .map(|(located, _)| (text(&located.run["id"]), located))
            .collect::<HashMap<_, _>>();
        let lineage = self
            .attempts
            .iter()
            .filter_map(|(child, _)| {
                let continuation = child
                    .run
                    .get("continueFrom")
                    .filter(|value| value.is_object())?;
                let from = &continuation["runId"];
                let mut edge = json!({
                    "id":digest(&canonical_json(&json!([child.run["id"],continuation]))),
                    "fromRunId":from,"toRunId":child.run["id"],"taskId":continuation["taskId"],
                    "commit":continuation["commit"],"status":"unavailable",
                });
                if let Some(origin) = by_id.get(text(from)) {
                    let mut matching =
                        sources(&origin.frames, &continuation["taskId"]).filter(|saved| {
                            saved.source["commit"] == continuation["commit"]
                                && ["taskVersion", "sourceDigest", "environmentDigest", "file"]
                                    .iter()
                                    .all(|key| {
                                        continuation
                                            .get(*key)
                                            .is_none_or(|value| saved.source[*key] == *value)
                                    })
                        });
                    if let Some(source) = matching.next() {
                        if matching.next().is_some() {
                            edge["status"] = "ambiguous".into();
                        } else {
                            edge["status"] = "recorded".into();
                            edge["source"] = origin.source_ref(source);
                            if let Some(task) = origin.source_view(source).get("task") {
                                edge["task"] = task.clone();
                            }
                        }
                    }
                }
                Some(edge)
            })
            .collect::<Vec<_>>();
        let (located, selected) = &self.attempts[0];
        json!({
            "schema":"theorem-os.research-journey.v1","key":selected["key"],
            "title":selected["brief"]["title"],"selectedRunId":located.run["id"],"attempts":attempts,"lineage":lineage,
        })
    }
}

fn task_changed(before: &Value, after: &Value) -> bool {
    [
        "version",
        "objective",
        "informalStatement",
        "premises",
        "plannedDependencies",
        "informalProof",
        "proof",
        "status",
        "finding",
        "feedback",
    ]
    .iter()
    .any(|field| before.get(*field) != after.get(*field))
}

fn humans(frame: &Value) -> HashMap<&str, &Value> {
    let mut saved = rows(&frame["guidance"])
        .iter()
        .chain(rows(&frame["inspection"]["edits"]))
        .map(|record| (text(&record["id"]), record))
        .collect::<HashMap<_, _>>();
    if let Some(approval) = frame["inspection"]
        .get("planApproval")
        .filter(|value| !value.is_null())
    {
        saved.insert("plan-approval", approval);
    }
    saved
}

fn moments(frames: &[Value]) -> Vec<Value> {
    let mut previous = &Value::Null;
    frames.iter().map(|frame| {
        let before = rows(&previous["inspection"]["tasks"]).iter().map(|task| (text(&task["id"]),task)).collect::<HashMap<_,_>>();
        let after = rows(&frame["inspection"]["tasks"]).iter().map(|task| (text(&task["id"]),task)).collect::<HashMap<_,_>>();
        let prior_checks = rows(&previous["checks"]).iter().map(|check| text(&check["id"])).collect::<HashSet<_>>();
        let prior_human = humans(previous);
        let mut moment = position(frame);
        moment["tasks"] = after.len().into();
        moment["checks"] = rows(&frame["checks"]).len().into();
        moment["changes"] = json!({
            "added":after.keys().filter(|id| !before.contains_key(*id)).count(),
            "removed":before.keys().filter(|id| !after.contains_key(*id)).count(),
            "changed":after.iter().filter(|(id, task)| before.get(**id).is_some_and(|prior| task_changed(prior,task))).count(),
            "checks":rows(&frame["checks"]).iter().filter(|check| !prior_checks.contains(text(&check["id"]))).count(),
            "human":humans(frame).iter().filter(|(id,record)| prior_human.get(**id) != Some(*record)).count(),
        });
        for (field,value) in [("observedAt",frame.get("observedAt")),("planVersion",frame["inspection"].get("planVersion"))] {
            if let Some(value) = value {
                moment[field] = value.clone();
            }
        }
        previous = frame;
        moment
    }).collect()
}

fn frozen(located: &Located, mut problem: Value, frame: &Value, prefix: &[Value]) -> Value {
    let reference = position(frame);
    let sequence = reference["sequence"].to_string();
    let task_href = |task: &Value| {
        let mut fields = vec![
            ("tab", "route"),
            ("task", text(&task["id"])),
            ("taskVersion", text(&task["version"])),
        ];
        if let Some(commit) = task["commit"].as_str().filter(|commit| !commit.is_empty()) {
            fields.push(("commit", commit));
        }
        fields.extend([
            ("at", sequence.as_str()),
            ("atState", text(&reference["stateDigest"])),
        ]);
        href(located, fields)
    };
    let checks = checks(prefix);
    let brief = &mut problem["brief"];
    let inspection = &frame["inspection"];
    let recorded = prefix.iter().collect::<Vec<_>>();
    brief["decisions"] =
        evidence::brief_decisions(&recorded, &[], &Value::Null, &located.run["id"], task_href)
            .into_values()
            .collect::<Vec<_>>()
            .into();
    for (field, value) in brief::observation_details(frame, &checks, task_href) {
        brief[field] = value;
    }
    brief["accepted"] = false.into();
    brief["status"] = "not-assessed".into();
    brief["acceptance"]["status"] = "not-assessed".into();
    brief["outcomes"] = json!([]);
    brief["usage"] = json!({"knownTokens":0,"missingEntries":0,"entries":[]});
    for (field, value) in [
        (
            "environmentDigest",
            inspection["configuration"].get("environmentDigest"),
        ),
        ("planApproval", inspection.get("planApproval")),
    ] {
        if let Some(value) = value {
            brief[field] = value.clone();
        } else if let Some(fields) = brief.as_object_mut() {
            fields.shift_remove(field);
        }
    }
    problem["observationRef"] = reference;
    problem
}

pub(super) fn evolution(
    viewer: &Viewer,
    conversations: &conversations::Store,
    url: &Url,
    run_id: &str,
) -> Result<Value, ReadError> {
    let located = Located::read(viewer, run_id, query_param(url, "project").as_deref())?;
    let moments = moments(&located.frames);
    let mut result = json!({"runId":run_id});
    if let Some((sequence, digest)) = observation_ref(url)? {
        let index = located
            .frames
            .iter()
            .position(|frame| {
                frame["sequence"] == sequence && frame["snapshot"]["stateDigest"] == digest
            })
            .ok_or(ReadError::Http(404, "研究记录不存在。"))?;
        let frame = &located.frames[index];
        let end = located
            .frames
            .partition_point(|frame| frame["sequence"].as_u64().unwrap_or_default() <= sequence);
        let prefix = &located.frames[..end];
        let problem = frozen(
            &located,
            problem(viewer, conversations, url, &located)?,
            frame,
            prefix,
        );
        result["selected"] = json!({
            "moment":moments[index],"brief":problem["brief"],"attempt":attempt(&located,&problem,prefix,true),
        });
    }
    result["moments"] = moments.into();
    Ok(result)
}
