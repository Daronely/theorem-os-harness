//! Private trial history and the projects that can receive a checked trial.
use super::{INVALID, UNAUTHENTICATED, attempt, current_trial, directory, key, load, targets};
use crate::{
    ReadError,
    research_assets::reads,
    research_projects::{
        candidate_check::Checks,
        candidate_submit, history as project_history, rows,
        view::{Viewer, query_param, visible_projects},
    },
    run_reads,
};
use serde_json::{Value, json};
use url::Url;

const MISSING_SOURCE: ReadError = ReadError::Http(404, "试用对应的固定源码记录已不可访问。");
const CHANGED_RELEASE: ReadError = ReadError::Http(409, "成果版本的固定身份已改变，请重新选择。");

fn read_history(
    viewer: &Viewer,
    stored: &Value,
    include_attempt: bool,
    checks: &Checks,
) -> Result<Value, ReadError> {
    let draft = &stored["draft"];
    let target = &draft["target"]["ref"];
    let reference = &draft["release"];
    let asset = reference["assetId"].as_str().ok_or(INVALID)?;
    let version = reference["version"].as_str().ok_or(INVALID)?;
    // The release owner can still read the saved trial after withdrawal.
    let release = reads::detail_release(viewer.root, asset, version, viewer.owner)?;
    if release["digest"] != reference["digest"] {
        return Err(CHANGED_RELEASE);
    }
    let (run, owner) = targets::resolve_run(viewer, target)?;
    let frames = project_history::observations(viewer.root, &owner, &run)?;
    if !frames
        .iter()
        .flat_map(|frame| rows(&frame["sources"]))
        .any(|source| {
            [
                "taskId",
                "taskVersion",
                "commit",
                "sourceDigest",
                "environmentDigest",
                "file",
            ]
            .iter()
            .all(|key| target[*key].is_string() && source[*key] == target[*key])
        })
    {
        return Err(MISSING_SOURCE);
    }
    let (mut trial, reason) = match current_trial(viewer, stored) {
        Ok(trial) => (trial, None),
        Err(ReadError::Http(409, reason)) => (draft.clone(), Some(reason)),
        Err(error) => return Err(error),
    };
    if trial["status"] == "prepared"
        && trial["check"].is_null()
        && trial["id"]
            .as_str()
            .is_some_and(|id| checks.busy(viewer.owner, id))
    {
        trial["status"] = "checking".into();
    }
    let mut result = json!({
        "trial":trial,
        "current":reason.is_none(),
        "personalAttempt":false,
        "libraryPack":stored["libraryPack"],
        "dependencySources":stored["dependencySources"],
    });
    if let Some(reason) = reason {
        result["reason"] = reason.into();
    } else if include_attempt && trial["status"] == "passed" && owner == viewer.owner {
        let expected = trial["digest"].as_str().ok_or(INVALID)?;
        match attempt::checked(viewer, stored, &run, expected) {
            Ok(_) => result["personalAttempt"] = true.into(),
            Err(ReadError::Http(400 | 403 | 404 | 409, reason)) => {
                result["personalAttemptReason"] = reason.into();
            }
            Err(error) => return Err(error),
        }
    }
    Ok(result)
}

pub(super) fn history(viewer: &Viewer, id: &str, checks: &Checks) -> Result<Value, ReadError> {
    read_history(viewer, &load(viewer, id)?, true, checks)
}

pub(super) fn list(viewer: &Viewer, url: &Url, checks: &Checks) -> Result<Value, ReadError> {
    if viewer.owner == "public" {
        return Err(UNAUTHENTICATED);
    }
    let filter = |name| match query_param(url, name) {
        Some(value) if !key(&json!(value)) => Err(INVALID),
        value => Ok(value),
    };
    let run_filter = filter("run")?;
    let asset_filter = filter("asset")?;
    let status = query_param(url, "status");
    if status
        .as_deref()
        .is_some_and(|status| !matches!(status, "prepared" | "checking" | "passed" | "failed"))
    {
        return Err(INVALID);
    }
    let integer = |name, default| match query_param(url, name) {
        Some(value) => run_reads::number(&value)
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(INVALID),
        None => Ok(default),
    };
    let offset = integer("offset", 0)?;
    let limit = integer("limit", 30)?;
    if !(1..=100).contains(&limit) {
        return Err(INVALID);
    }
    let mut items = Vec::new();
    for name in reads::names(&directory(viewer))? {
        let Some(file_id) = name.strip_suffix(".json") else {
            continue;
        };
        if !file_id.strip_prefix("trial_").is_some_and(|rest| {
            rest.len() == 32 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }) {
            continue;
        }
        let stored = match load(viewer, file_id) {
            Ok(stored) => stored,
            Err(ReadError::Http(404, _)) => continue,
            Err(error) => return Err(error),
        };
        let draft = &stored["draft"];
        if run_filter
            .as_deref()
            .is_some_and(|run| draft["target"]["ref"]["runId"] != run)
            || asset_filter
                .as_deref()
                .is_some_and(|asset| draft["release"]["assetId"] != asset)
        {
            continue;
        }
        let history = match read_history(viewer, &stored, false, checks) {
            Ok(history) => history,
            Err(ReadError::Http(403 | 404 | 409, _)) => continue,
            Err(error) => return Err(error),
        };
        let trial = &history["trial"];
        if status
            .as_deref()
            .is_some_and(|status| trial["status"] != status)
        {
            continue;
        }
        let mut item = json!({
            "id":trial["id"],"digest":trial["digest"],"release":trial["release"],
            "target":trial["target"]["ref"],"runTitle":trial["target"]["runTitle"],
            "taskTitle":trial["target"]["taskTitle"],"declaration":trial["declaration"]["name"],
            "createdAt":trial["createdAt"],"status":trial["status"],"current":history["current"],
        });
        if let Some(reason) = history.get("reason") {
            item["reason"] = reason.clone();
        }
        if let Some(check) = trial.get("check") {
            item["receiptId"] = check["receiptId"].clone();
            item["checkedAt"] = check["receipt"]["checkedAt"].clone();
        }
        items.push(item);
    }
    items.sort_by(|left, right| {
        right["createdAt"]
            .as_str()
            .cmp(&left["createdAt"].as_str())
            .then_with(|| left["id"].as_str().cmp(&right["id"].as_str()))
    });
    let total = items.len();
    let mut result = json!({
        "items":items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),
        "total":total,
    });
    if let Some(next) = offset.checked_add(limit).filter(|next| *next < total) {
        result["nextOffset"] = next.into();
    }
    Ok(result)
}

pub(super) fn proposal_targets(viewer: &Viewer, id: &str) -> Result<Value, ReadError> {
    let stored = load(viewer, id)?;
    let trial = current_trial(viewer, &stored)?;
    if trial["check"]["receipt"]["passed"] != true {
        return Ok(json!({"items":[]}));
    }
    let target = &trial["target"]["ref"];
    let input = json!({"libraryTrialId":id,"libraryTrialDigest":trial["digest"]});
    let mut items = Vec::new();
    for (project, _) in visible_projects(viewer)? {
        let info = &project.0["project"];
        let Some(project_id) = info["id"].as_str() else {
            continue;
        };
        let read_target = || {
            let (binding, run) = candidate_submit::bound(viewer, &project, target)?;
            let Some(attachment) =
                candidate_submit::resolve_trial(viewer, &project, project_id, &input, &run)?
            else {
                return Ok(None);
            };
            let observation = &run["observation"];
            Ok(Some(json!({
                "projectId":project_id,"title":info["title"],
                "requiresNewAttempt":attachment["requiresNewAttempt"],
                "target":{
                    "runId":run["id"],"statementVersionId":binding["statementVersionId"],
                    "observationRef":{
                        "sequence":observation["sequence"],"stateDigest":observation["snapshot"]["stateDigest"],
                    },
                    "taskRef":{"id":target["taskId"],"version":target["taskVersion"]},
                },
            })))
        };
        match read_target() {
            Ok(Some(item)) => items.push(item),
            Ok(None) | Err(ReadError::Http(403 | 404 | 409, _)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(json!({"items":items}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{identity::digest, record_file::write_record};

    #[test]
    fn historical_trials_require_a_visible_release_and_current_project_grant() {
        let data = tempfile::tempdir().unwrap();
        let viewer = Viewer::new(data.path(), "account:trial-owner").unwrap();
        let owner = "account:run-owner";
        let run_id = "fixture-run";
        let project_id = "fixture-project";
        let trial_id = "trial_12341234123412341234123412341234";
        let source = "theorem target : True := by trivial";
        let mut target = json!({
            "taskId":"target","taskVersion":"v1","commit":"a".repeat(40),"sourceDigest":digest(source),
            "environmentDigest":digest("fixture-env"),"file":"Submission.lean",
        });
        let mut saved_source = target.clone();
        saved_source["source"] = source.into();
        target["runId"] = run_id.into();
        target["projectId"] = project_id.into();
        let run_dir = data
            .path()
            .join("owners")
            .join(digest(owner))
            .join("runs")
            .join(run_id);
        write_record(
            &run_dir.join("observations/1.json"),
            &json!({
                "webRunId":run_id,"sequence":1,"snapshot":{"stateDigest":digest("v1")},
                "inspection":{"tasks":[{"id":"target","kind":"goal","version":"v1"}]},
                "sources":[saved_source],"checks":[],
            }),
        )
        .unwrap();
        write_record(
            &run_dir.join("observations/2.json"),
            &json!({
                "webRunId":run_id,"sequence":2,"snapshot":{"stateDigest":digest("v2")},
                "inspection":{"tasks":[{"id":"target","kind":"goal","version":"v2"}]},
                "sources":[],"checks":[],
            }),
        )
        .unwrap();
        write_record(
            &run_dir.join("run.json"),
            &json!({
                "owner":owner,"run":{"id":run_id,"title":"Fixture","environment":"standard"},
                "observationSequence":2,
            }),
        )
        .unwrap();
        let project_file = data.path().join("research/projects/fixture-project.json");
        let mut project = json!({
            "owner":owner,
            "project":{
                "id":project_id,"visibility":"members",
                "members":[{"researcherId":viewer.researcher,"role":"collaborator"}],
            },
            "bindings":[{"runId":run_id,"runOwner":owner,"grants":{"proof":true}}],
        });
        write_record(&project_file, &project).unwrap();
        let asset_dir = data.path().join("research/assets/fixture-asset");
        write_record(
            &asset_dir.join("asset.json"),
            &json!({
                "id":"fixture-asset","owner":owner,"versions":["v1"],
            }),
        )
        .unwrap();
        write_record(
            &asset_dir.join("releases/v1.json"),
            &json!({
                "assetId":"fixture-asset","version":"v1","visibility":"public","type":"mathematics",
                "digest":digest("release"),"mathematics":{"environment":"standard"},
            }),
        )
        .unwrap();
        let saved = json!({
            "draft":{
                "id":trial_id,"digest":digest("trial"),"status":"passed",
                "release":{"assetId":"fixture-asset","version":"v1","digest":digest("release")},
                "target":{"ref":target,"taskTitle":"Unchanged first goal","runTitle":"Fixture"},
                "check":{"receiptId":"review-receipt","receipt":{"passed":true,"checkedAt":"2026-12-05T00:00:00.000Z"}},
            },
            "libraryPack":{"modules":[]},"dependencySources":[],
        });
        let record_path = data
            .path()
            .join("owners")
            .join(digest(viewer.owner))
            .join("library-trials")
            .join(format!("{trial_id}.json"));
        write_record(&record_path, &saved).unwrap();
        let checks = Checks::default();
        let returned = history(&viewer, trial_id, &checks).unwrap();
        assert_eq!(returned["trial"], saved["draft"]);
        assert_eq!(returned["current"], false);
        assert_eq!(returned["personalAttempt"], false);
        let query = Url::parse("http://localhost/?run=fixture-run&status=passed").unwrap();
        assert_eq!(
            list(&viewer, &query, &checks).unwrap()["items"][0]["receiptId"],
            "review-receipt"
        );

        project["bindings"][0]["grants"]["proof"] = false.into();
        write_record(&project_file, &project).unwrap();
        assert!(matches!(
            history(&viewer, trial_id, &checks),
            Err(ReadError::Http(403, _))
        ));
        assert_eq!(
            list(&viewer, &query, &checks).unwrap(),
            json!({"items":[],"total":0})
        );
    }
}
