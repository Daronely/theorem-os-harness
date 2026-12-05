//! Verify that a completed draft points to evidence saved by the submitting account.
use super::{Project, ReadError, Value, Viewer, annotations, digest, feedback, json, record, rows};
use crate::{
    formalization_reads,
    research_projects::participants,
    run_list,
    run_reads::{by_id, number},
    run_write::command_path,
};
use theoremos_lean::{configuration::canonical_json, declarations::whitespace};
use url::{
    Url,
    form_urlencoded::{Serializer, Target},
};

const WRONG_TYPE: ReadError = ReadError::Http(400, "提交记录类型与草稿不一致。");
const WRONG_CONTENT: ReadError = ReadError::Http(409, "提交记录与草稿内容不一致。");
const WRONG_SCOPE: ReadError = ReadError::Http(409, "提交记录与草稿范围不一致。");

fn add_scope<T: Target>(query: &mut Serializer<'_, T>, scope: &Value, keys: &[(&str, &str)]) {
    for (field, parameter) in keys {
        if let Some(value) = scope[*field].as_str().filter(|value| !value.is_empty()) {
            query.append_pair(parameter, value);
        }
    }
}

fn equal(left: &Value, right: &Value) -> bool {
    canonical_json(left) == canonical_json(right)
}

fn matches_formalization(value: &Value, item: &Value) -> bool {
    if value["mode"] != "natural" {
        return false;
    }
    let settings = &value["settings"];
    item["original"] == value["text"]
        && item["workflow"] == "solve"
        && ["environment", "providerId", "effort"]
            .iter()
            .all(|field| item[*field] == settings[*field])
        && item["model"] == text(&settings["model"]).trim_matches(whitespace)
        && item
            .get("researchEffort")
            .filter(|value| !value.is_null())
            .unwrap_or(&item["effort"])
            == settings
                .get("researchEffort")
                .filter(|value| !value.is_null())
                .unwrap_or(&settings["effort"])
        && (item["humanReview"] == true) == (settings["participation"] == "guided")
        && ["maxRunSeconds", "maxTotalTokens", "research"]
            .iter()
            .all(|field| equal(&item[*field], &settings[*field]))
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn token_limit(value: &Value) -> Option<f64> {
    let value = text(value);
    let numeric = number(value)
        .map(|n| n as f64)
        .or_else(|| value.trim_matches(whitespace).parse().ok())?;
    let tokens = numeric * 10_000.0;
    // Math.round rounds halfway toward positive infinity.
    let floor = tokens.floor();
    tokens.is_finite().then_some(if tokens - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    })
}

fn matches_run(value: &Value, run: &Value) -> bool {
    if value["mode"] != "lean" {
        return false;
    }
    let draft = &value["draft"];
    let source = text(&draft["source"]);
    let submitted_source = if run["formalization"].is_object() {
        source
    } else {
        source.trim_matches(whitespace)
    };
    let team = run["nativeTeamCapacity"].as_u64().is_some_and(|n| n != 0);
    let mut profiles = rows(&draft["nativeTeamPreferredProfiles"])
        .iter()
        .map(text)
        .collect::<Vec<_>>();
    profiles.sort_unstable();
    profiles.dedup();
    let numerics_match = ["maxTurns", "maxRunSeconds", "workers"]
        .iter()
        .all(|field| {
            run[*field].as_f64().is_some_and(|actual| {
                number(text(&draft[*field])).is_some_and(|expected| actual == expected as f64)
            })
        });
    let approval = draft["planApproval"] == true
        && (team
            || (draft["coordination"] == "cooperative"
                && number(text(&draft["workers"])).is_some_and(|workers| workers >= 2)));
    if run["source"] != submitted_source
        || run["task"] != text(&draft["task"]).trim_matches(whitespace)
        || run["model"] != text(&draft["model"]).trim_matches(whitespace)
        || [
            "providerId",
            "environment",
            "effort",
            "coordination",
            "nativeTeamCapacity",
        ]
        .iter()
        .any(|field| run[*field] != draft[*field])
        || run["researchMode"].as_str().unwrap_or("legacy")
            != draft["researchMode"].as_str().unwrap_or("legacy")
        || (run["researchMode"] == "skill"
            && run["skillLoading"].as_str().unwrap_or("native")
                != draft["skillLoading"].as_str().unwrap_or("native"))
        || !rows(&run["nativeTeamPreferredProfiles"])
            .iter()
            .map(text)
            .eq(profiles)
        || !numerics_match
        || Some(run["maxTotalTokens"].as_f64().unwrap_or(0.0))
            != token_limit(&draft["maxTotalTokens"])
        || (run["planApproval"] == true) != approval
        || draft
            .get("knowledgeDigest")
            .is_some_and(|digest| digest != &run["knowledgeDigest"])
    {
        return false;
    }
    matches_configuration(value, run, team)
}

fn same_release(expected: &Value, actual: &Value) -> bool {
    expected["assetId"] == actual["assetId"]
        && expected["version"] == actual["version"]
        && (text(&expected["digest"]).is_empty() || expected["digest"] == actual["digest"])
}

fn covered(expected: &[&Value], actual: &[&Value]) -> bool {
    expected
        .iter()
        .all(|wanted| actual.iter().any(|item| same_release(wanted, item)))
}

fn matches_configuration(value: &Value, run: &Value, team: bool) -> bool {
    let draft = &value["draft"];
    let config = &run["researchConfiguration"];
    let agent = &config["agent"];
    let skills = rows(&config["skills"]);
    let mut selected = rows(&value["libraries"]).iter().collect::<Vec<_>>();
    let expert = &config["personalExpertSelection"];
    if team && expert.is_object() {
        let explicit = expert
            .get("agent")
            .into_iter()
            .chain(rows(&expert["skills"]))
            .chain(rows(&expert["libraries"]))
            .collect::<Vec<_>>();
        return covered(&selected, &explicit)
            && explicit
                .iter()
                .all(|item| selected.iter().any(|wanted| same_release(wanted, item)))
            && run["modulePlan"].is_null()
            && draft["modulePlan"].is_null();
    }
    let refs = agent
        .get("ref")
        .into_iter()
        .chain(
            skills
                .iter()
                .chain(rows(&config["libraries"]))
                .map(|item| &item["ref"]),
        )
        .collect::<Vec<_>>();
    if !covered(&selected, &refs) {
        return false;
    }
    // Frozen Agent and Skill references include their transitive dependencies.
    let mut index = 0;
    while let Some(release) = selected.get(index).copied() {
        index += 1;
        let agent_content = same_release(release, &agent["ref"]).then(|| &agent["content"]);
        let skill_content = skills
            .iter()
            .find(|skill| same_release(release, &skill["ref"]))
            .map(|skill| &skill["content"]);
        let dependencies = agent_content
            .into_iter()
            .flat_map(|content| {
                rows(&content["skills"])
                    .iter()
                    .chain(rows(&content["libraries"]))
            })
            .chain(
                skill_content
                    .into_iter()
                    .flat_map(|content| rows(&content["dependencies"])),
            );
        for dependency in dependencies {
            if !selected
                .iter()
                .any(|existing| same_release(dependency, existing))
            {
                selected.push(dependency);
            }
        }
    }
    if !refs
        .iter()
        .all(|item| selected.iter().any(|wanted| same_release(wanted, item)))
    {
        return false;
    }
    let default = json!({"scheduler":"plan","context":"full","custom":[]});
    let expected = draft
        .get("modulePlan")
        .filter(|value| !value.is_null())
        .or_else(|| {
            agent["content"]
                .get("modulePlan")
                .filter(|value| !value.is_null())
        })
        .unwrap_or(&default);
    let actual = run
        .get("modulePlan")
        .filter(|value| !value.is_null())
        .unwrap_or(&default);
    if equal(expected, actual) {
        return true;
    }
    let skill_ids = skills
        .iter()
        .flat_map(|skill| {
            let asset = text(&skill["ref"]["assetId"]);
            let version = text(&skill["ref"]["version"]);
            rows(&skill["content"]["slots"]).iter().map(move |slot| {
                let digest = digest(&format!("{asset}\0{version}\0{}", text(slot)));
                format!("skill_{}", &digest[..24])
            })
        })
        .collect::<Vec<_>>();
    let mut stripped = actual.clone();
    stripped["custom"] = json!(
        rows(&actual["custom"])
            .iter()
            .filter(|item| !skill_ids.iter().any(|id| item["id"] == id.as_str()))
            .collect::<Vec<_>>()
    );
    equal(expected, &stripped)
}

pub(super) fn read(
    viewer: &Viewer,
    scope: &Value,
    input: &Value,
    value: &Value,
) -> Result<Value, ReadError> {
    let id = input["id"].as_str().ok_or(WRONG_TYPE)?;
    let kind = input["kind"].as_str().ok_or(WRONG_TYPE)?;
    let scope_kind = text(&scope["kind"]);
    let project_id = scope["projectId"].as_str();
    let run_id = scope["runId"].as_str();
    let owns = |record: &Value| record["author"]["id"] == viewer.researcher;
    let mut target = Serializer::new(String::new());
    add_scope(
        &mut target,
        scope,
        &[("projectId", "project"), ("runId", "run")],
    );
    let problem = |query: &mut Serializer<'_, String>, tab: &str| {
        query.append_pair("tab", tab);
        add_scope(
            query,
            scope,
            &[("taskId", "task"), ("taskVersion", "taskVersion")],
        );
    };
    let href = match (scope_kind, kind, project_id, run_id) {
        ("problem", "formalization", _, _) => {
            let item = formalization_reads::owned_record(
                viewer.root,
                &digest(viewer.owner),
                id,
                None,
                false,
            )?
            .ok_or(ReadError::Http(404, "提交的原题记录不存在。"))?;
            if !matches_formalization(value, &item) {
                return Err(WRONG_CONTENT);
            }
            format!("formalize.html?id={id}")
        }
        ("problem", "run", _, _) => {
            let run = run_list::read_owned(viewer.root, viewer.owner, id)?
                .ok_or(ReadError::Http(404, "提交的运行记录不存在。"))?;
            if !matches_run(value, &run) {
                return Err(WRONG_CONTENT);
            }
            format!("./?run={id}")
        }
        ("candidate" | "discussion" | "guidance", "feedback", Some(project), _) => {
            let detail = Project::read(viewer, project)?.detail(viewer)?;
            let item = feedback(&detail, &input["id"])?;
            let wanted = if scope_kind == "candidate" {
                "proof-submission"
            } else {
                scope_kind
            };
            let context = &item["discussionContext"];
            let reference = if context.is_null() {
                &item["target"]
            } else {
                context
            };
            if !owns(item)
                || item["kind"] != wanted
                || run_id.is_some_and(|run| reference["runId"] != run)
                || (!scope["taskId"].is_null()
                    && (reference["taskRef"]["id"] != scope["taskId"]
                        || reference["taskRef"]["version"] != scope["taskVersion"]))
            {
                return Err(WRONG_SCOPE);
            }
            if scope_kind == "discussion" {
                let expected = &value["baseline"]["context"];
                if expected.is_null() != context.is_null()
                    || (!expected.is_null()
                        && (expected["statementVersionId"] != context["statementVersionId"]
                            || expected["observationRef"]["sequence"]
                                != context["observationRef"]["sequence"]
                            || expected["observationRef"]["stateDigest"]
                                != context["observationRef"]["stateDigest"]
                            || expected["commit"] != context["commit"]))
                {
                    return Err(WRONG_SCOPE);
                }
                if !context.is_null() {
                    let mut query = target;
                    problem(&mut query, "discussion");
                    query
                        .append_pair("at", &context["observationRef"]["sequence"].to_string())
                        .append_pair("atState", text(&context["observationRef"]["stateDigest"]));
                    add_scope(&mut query, context, &[("commit", "commit")]);
                    query.append_pair("feedback", id);
                    return Ok(
                        json!({"kind":kind,"id":id,"href":format!("problem.html?{}#feedback-{id}", query.finish())}),
                    );
                }
            }
            let mut query = Serializer::new(String::new());
            query.append_pair("id", project);
            add_scope(&mut query, scope, &[("runId", "run")]);
            format!("theorems.html?{}#feedback-{id}", query.finish())
        }
        ("issue", "issue", Some(project), _) | ("issue-reply", "issue-reply", Some(project), _) => {
            let project_record = Project::read(viewer, project)?;
            let collaboration = participants::collaboration(&project_record, viewer, project)?;
            let issue = by_id(&collaboration["issues"], id)
                .ok_or(ReadError::Http(404, "提交的议题记录不存在。"))?;
            let authorized = if kind == "issue" {
                owns(issue)
            } else {
                issue["id"] == scope["issueId"]
                    && (owns(&issue["resolution"])
                        || rows(&issue["replies"])
                            .iter()
                            .chain(rows(&issue["resolutionHistory"]))
                            .any(owns))
            };
            if !authorized {
                return Err(ReadError::Http(403, "提交记录不属于当前草稿。"));
            }
            let mut query = Serializer::new(String::new());
            query.append_pair("id", project);
            format!("theorems.html?{}#issue-{id}", query.finish())
        }
        ("guidance", "guidance", None, Some(run)) => {
            let directory = viewer
                .root
                .join("owners")
                .join(digest(viewer.owner))
                .join("runs")
                .join(run);
            let receipt = record(&command_path(&directory, id))?.unwrap_or(Value::Null);
            if receipt["guidance"].is_null()
                || matches!(
                    receipt["status"].as_str(),
                    Some("unknown" | "failed" | "rejected")
                )
            {
                return Err(ReadError::Http(409, "指导提交尚未确认。"));
            }
            problem(&mut target, "route");
            format!("problem.html?{}", target.finish())
        }
        ("annotation" | "annotation-reply", "annotation" | "annotation-reply", _, Some(run))
            if scope_kind == kind
                && scope["taskId"].is_string()
                && scope["taskVersion"].is_string() =>
        {
            let mut url = Url::parse("http://localhost").unwrap();
            add_scope(
                &mut url.query_pairs_mut(),
                scope,
                &[
                    ("taskId", "task"),
                    ("taskVersion", "taskVersion"),
                    ("sourceFeedbackId", "feedback"),
                    ("commit", "commit"),
                ],
            );
            let page = match project_id {
                Some(project) => annotations::list_project(viewer, project, run, &url)?,
                None => annotations::list(viewer, run, &url)?,
            };
            let annotation = by_id(&page["items"], id).filter(|item| {
                item["target"]["taskRef"]["version"] == scope["taskVersion"]
                    && if kind == "annotation" {
                        owns(item)
                    } else {
                        item["id"] == scope["threadId"] && rows(&item["replies"]).iter().any(owns)
                    }
            });
            if annotation.is_none() {
                return Err(ReadError::Http(409, "批注提交记录与草稿范围不一致。"));
            }
            let mut query = target;
            problem(&mut query, "route");
            query.append_pair("annotation", id);
            add_scope(&mut query, scope, &[("sourceFeedbackId", "feedback")]);
            format!("problem.html?{}", query.finish())
        }
        ("review", "review", Some(project), _) if scope["sourceFeedbackId"] == id => {
            let detail = Project::read(viewer, project)?.detail(viewer)?;
            let item = feedback(&detail, &input["id"])?;
            if scope["purpose"] == "decision" {
                if !matches_decision(viewer, item, value) {
                    return Err(ReadError::Http(409, "评审决定尚未保存。"));
                }
                let mut query = Serializer::new(String::new());
                query.append_pair("id", project);
                add_scope(
                    &mut query,
                    scope,
                    &[
                        ("runId", "run"),
                        ("statementVersionId", "version"),
                        ("taskId", "task"),
                        ("taskVersion", "taskVersion"),
                    ],
                );
                format!("theorems.html?{}#feedback-{id}", query.finish())
            } else {
                let revision = item
                    .get("supersededBy")
                    .filter(|id| !text(id).is_empty())
                    .map(|id| feedback(&detail, id))
                    .transpose()?
                    .filter(|revision| {
                        owns(revision)
                            && revision["candidateRevision"]["parentFeedbackId"] == item["id"]
                            && revision["text"] == value["text"]
                    });
                let submitted = if scope["purpose"] == "resubmit" {
                    revision.is_some()
                        || rows(&item["reviewHistory"]).iter().any(|event| {
                            event["action"] == "resubmit"
                                && event["actor"]["id"] == viewer.researcher
                        })
                } else {
                    rows(&item["reviewComments"]).iter().any(owns)
                };
                if !submitted {
                    return Err(ReadError::Http(409, "评审补充记录尚未保存。"));
                }
                let mut query = target;
                query.append_pair("tab", "route");
                add_scope(&mut query, scope, &[("taskId", "task")]);
                if let Some(version) =
                    revision.and_then(|item| item["target"]["taskRef"]["version"].as_str())
                {
                    query.append_pair("taskVersion", version);
                } else {
                    add_scope(&mut query, scope, &[("taskVersion", "taskVersion")]);
                }
                query.append_pair("feedback", revision.map_or(id, |item| text(&item["id"])));
                format!("problem.html?{}", query.finish())
            }
        }
        _ => return Err(WRONG_TYPE),
    };
    Ok(json!({"kind":kind,"id":id,"href":href}))
}

fn matches_decision(viewer: &Viewer, item: &Value, value: &Value) -> bool {
    let mut evidence = text(&value["evidence"])
        .split('\n')
        .map(|line| line.trim_matches(whitespace))
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if let Some(version) = value["planVersion"]
        .as_str()
        .filter(|version| !version.is_empty())
    {
        evidence.push(format!("plan:{version}"));
    }
    let sort = |items: &mut [String]| {
        items.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()))
    };
    sort(&mut evidence);
    evidence.dedup();
    std::iter::once(&item["decision"])
        .chain(rows(&item["decisionHistory"]))
        .any(|decision| {
            if decision["actor"]["id"] != viewer.researcher
                || decision["actor"]["kind"] != "human"
                || decision["status"] != value["status"]
                || decision["reason"] != value["text"]
            {
                return false;
            }
            let mut actual = rows(&decision["evidenceRefs"])
                .iter()
                .map(|item| text(item).to_owned())
                .collect::<Vec<_>>();
            sort(&mut actual);
            actual == evidence
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn freezes_the_discussion_link_and_checks_the_saved_review() {
        let temporary = tempfile::tempdir().unwrap();
        let viewer = Viewer::new(temporary.path(), "account:alice").unwrap();
        let run_path = viewer
            .root
            .join("owners")
            .join(digest(viewer.owner))
            .join("runs/run-1/run.json");
        write_record(
            &run_path,
            &json!({"owner":viewer.owner,"run":{"id":"run-1"}}),
        )
        .unwrap();
        let context = json!({
            "statementVersionId":"statement-v1","runId":"run-1","taskRef":{"id":"task","version":"old version"},
            "observationRef":{"sequence":4,"stateDigest":"frozen-state"},"commit":"frozen-commit",
        });
        let scope = json!({
            "kind":"discussion","projectId":"project-1","runId":"run-1","taskId":"task","taskVersion":"old version",
        });
        let project = json!({
            "owner":viewer.owner,"project":{"id":"project-1","visibility":"private","members":[]},
            "bindings":[{"runOwner":viewer.owner,"runId":"run-1","statementVersionId":"statement-v1"}],
            "feedback":[
                {"id":"saved-discussion","kind":"discussion","author":viewer.author(),"discussionContext":context},
                {
                    "id":"old-candidate","author":viewer.author(),"supersededBy":"new-candidate",
                    "decisionHistory":[{"actor":{"id":viewer.researcher,"kind":"human"},"status":"needs-info","reason":"Show the step.",
                        "evidenceRefs":["plan:p1","check:c1"]}],
                },
                {"id":"new-candidate","author":viewer.author(),"text":"Updated proof",
                    "target":{"taskRef":{"id":"task","version":"new version"}},
                    "candidateRevision":{"parentFeedbackId":"old-candidate"}},
            ],
        });
        write_record(
            &viewer.root.join("research/projects/project-1.json"),
            &project,
        )
        .unwrap();
        let input = json!({"kind":"feedback","id":"saved-discussion"});
        let mut value = json!({"baseline":{"context":context}});
        let saved = read(&viewer, &scope, &input, &value).unwrap();
        assert_eq!(
            saved["href"],
            concat!(
                "problem.html?project=project-1&run=run-1&tab=discussion&task=task&taskVersion=old+version",
                "&at=4&atState=frozen-state&commit=frozen-commit&feedback=saved-discussion#feedback-saved-discussion",
            )
        );
        value["baseline"]["context"]["observationRef"]["sequence"] = 5.into();
        assert!(matches!(
            read(&viewer, &scope, &input, &value),
            Err(ReadError::Http(409, _))
        ));

        let input = json!({"kind":"review","id":"old-candidate"});
        let mut scope = scope;
        scope["kind"] = "review".into();
        scope["sourceFeedbackId"] = "old-candidate".into();
        scope["purpose"] = "decision".into();
        let mut value = json!({
            "text":"Show the step.","status":"needs-info","planVersion":"p1","evidence":" check:c1\r\ncheck:c1 ",
        });
        let saved = read(&viewer, &scope, &input, &value).unwrap();
        assert_eq!(
            saved["href"],
            "theorems.html?id=project-1&run=run-1&task=task&taskVersion=old+version#feedback-old-candidate"
        );
        value["evidence"] = "check:other".into();
        assert!(matches!(
            read(&viewer, &scope, &input, &value),
            Err(ReadError::Http(409, _))
        ));
        scope["purpose"] = "resubmit".into();
        let saved = read(&viewer, &scope, &input, &json!({"text":"Updated proof"})).unwrap();
        assert_eq!(
            saved["href"],
            "problem.html?project=project-1&run=run-1&tab=route&task=task&taskVersion=new+version&feedback=new-candidate"
        );
    }

    #[test]
    fn accepts_frozen_release_dependencies_and_only_generated_skill_slots() {
        let agent = json!({"assetId":"agent","version":"1"});
        let skill = json!({"assetId":"skill","version":"2"});
        let library = json!({"assetId":"library","version":"3","digest":"fixed"});
        let slot = format!("skill_{}", &digest("skill\u{0000}2\u{0000}M3")[..24]);
        let value = json!({"mode":"lean","libraries":[agent],"draft":{
            "source":"  theorem target : True := by\n  sorry\n","task":"  Prove True\n","model":" model ",
            "providerId":"provider","environment":"standard","effort":"high","coordination":"cooperative",
            "maxTurns":"7","maxRunSeconds":"900","workers":"3","maxTotalTokens":"1.25005","planApproval":true,
        }});
        let mut run = json!({
            "source":"theorem target : True := by\n  sorry","task":"Prove True","model":"model",
            "providerId":"provider","environment":"standard","effort":"high","coordination":"cooperative",
            "maxTurns":7,"maxRunSeconds":900,"workers":3,"maxTotalTokens":12501,"planApproval":true,
            "modulePlan":{"scheduler":"plan","context":"full","custom":[{"id":slot}]},
            "researchConfiguration":{
                "agent":{"ref":agent,"content":{"skills":[skill]}},
                "skills":[{"ref":skill,"content":{"slots":["M3"],"dependencies":[library]}}],
                "libraries":[{"ref":library}],
            },
        });
        assert!(matches_run(&value, &run));
        run["researchConfiguration"]["libraries"][0]["ref"]["digest"] = "different".into();
        assert!(!matches_run(&value, &run));
        run["researchConfiguration"]["libraries"][0]["ref"]["digest"] = "fixed".into();
        run["modulePlan"]["custom"][0]["id"] = "unselected-module".into();
        assert!(!matches_run(&value, &run));
    }
}
