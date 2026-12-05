//! Project a released library's immutable source reference through current run access.
use crate::{
    ReadError, identity::digest, proof_explanations, research_projects, run_list, run_observations,
};
use serde_json::{Value, json};
use std::path::Path;
use url::form_urlencoded::Serializer;

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|value| !value.is_empty())
}

struct Source<'a> {
    run: &'a str,
    task: Option<&'a str>,
    version: Option<&'a str>,
    commit: Option<&'a str>,
    proof_digest: Option<&'a str>,
}

impl<'a> Source<'a> {
    fn parse(release: &'a Value) -> Option<Self> {
        let origin = &release["mathematics"]["source"];
        if origin["kind"] != "run" {
            return None;
        }
        let run = nonempty(&origin["runId"])?;
        if run.len() > 128
            || !run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        Some(Self {
            run,
            task: nonempty(&origin["taskId"]),
            version: nonempty(&origin["taskVersion"]),
            commit: nonempty(&origin["commit"]),
            proof_digest: nonempty(&origin["proofDigest"]),
        })
    }

    fn matches(&self, data: &Path, owner: &str, run: &Value) -> Result<bool, ReadError> {
        if let Some(task) = self.task {
            let (Some(version), Some(commit)) = (self.version, self.commit) else {
                return Ok(false);
            };
            let dir = data
                .join("owners")
                .join(digest(owner))
                .join("runs")
                .join(self.run);
            let frames = run_observations::observations(&dir, None)?;
            return Ok(
                run_observations::task_source(&frames, task, Some(version), Some(commit)).is_some(),
            );
        }
        let Some(proof) = nonempty(&run["result"]["proof"]) else {
            return Ok(false);
        };
        Ok(match self.proof_digest {
            Some(expected) => digest(proof) == expected,
            None => self
                .commit
                .is_some_and(|expected| run["result"]["report"]["solution_commit"] == expected),
        })
    }

    fn href(&self, project: Option<(&str, &str)>) -> String {
        let mut params = Serializer::new(String::new());
        params.append_pair("run", self.run);
        if let Some((id, version)) = project {
            params.append_pair("id", id).append_pair("version", version);
        }
        if let (Some(task), Some(version), Some(commit)) = (self.task, self.version, self.commit) {
            params
                .append_pair("task", task)
                .append_pair("taskVersion", version)
                .append_pair("commit", commit);
            if project.is_none() {
                params.append_pair("view", "route");
            }
        } else if project.is_none() {
            params.append_pair("view", "source");
        }
        let page = if project.is_some() {
            "theorems.html"
        } else {
            "./"
        };
        format!("{page}?{}", params.finish())
    }
}

pub(super) fn source(data: &Path, viewer: &str, release: &Value) -> Result<Value, ReadError> {
    let published = json!({"kind":"published"});
    let Some(source) = Source::parse(release) else {
        return Ok(published);
    };
    if viewer != "public"
        && let Some(run) = run_list::read_owned(data, viewer, source.run)?
        && source.matches(data, viewer, &run)?
    {
        return Ok(json!({"kind":"owner","href":source.href(None)}));
    }
    let mut public_result = None;
    for binding in research_projects::asset_bindings(data, viewer, Some(source.run), false)? {
        let Some(version) = nonempty(&binding.binding["statementVersionId"]) else {
            continue;
        };
        let publicly_accepted = source.task.is_none()
            && binding.binding["exposure"] == "public"
            && proof_explanations::accepted(&binding.run);
        if (!binding.member && !publicly_accepted)
            || !source.matches(data, &binding.owner, &binding.run)?
        {
            continue;
        }
        let href = source.href(Some((&binding.project_id, version)));
        if binding.member {
            return Ok(json!({"kind":"project","href":href}));
        }
        public_result = Some(json!({"kind":"public-result","href":href}));
    }
    Ok(public_result.unwrap_or(published))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_file::write_record;

    #[test]
    fn release_source_tracks_current_project_access_and_the_exact_task_version() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path();
        let owner = "account:owner";
        let member = "account:reader";
        let stranger = "account:stranger";
        let run = "fixture-run";
        let version = "revision + 1";
        let task = "helper/数学";
        let commit = "a".repeat(40);
        let proof = "theorem fixture : True := by trivial\n";
        let run_path = data
            .join("owners")
            .join(digest(owner))
            .join("runs")
            .join(run);
        write_record(
            &run_path.join("run.json"),
            &json!({"owner":owner,"run":{
                "id":run,"status":"completed","result":{"status":"evaluated_passed","proof":proof,
                    "report":{"solution_commit":commit}}
            }}),
        )
        .unwrap();
        write_record(
            &run_path.join("observations/1.json"),
            &json!({"sources":[{"taskId":task,"taskVersion":version,"commit":commit,
                "source":"lemma fixture : True := by trivial\n"}],"checks":[]}),
        )
        .unwrap();
        let project_path = data.join("research/projects/project-fixture.json");
        let mut project = json!({"owner":owner,"project":{"id":"project-fixture","visibility":"members",
            "members":[{"researcherId":research_projects::researcher_id(member),"role":"reader"}]},
            "bindings":[{"runId":run,"runOwner":owner,"statementVersionId":"statement-v1","exposure":"members"}]});
        write_record(&project_path, &project).unwrap();
        let full = json!({"mathematics":{"source":{"kind":"run","runId":run,"proofDigest":digest(proof)}}});
        let mut checked = json!({"mathematics":{"source":{"kind":"run","runId":run,"taskId":task,
            "taskVersion":version,"commit":commit}}});

        assert_eq!(
            source(data, owner, &full).unwrap(),
            json!({"kind":"owner","href":"./?run=fixture-run&view=source"})
        );
        let project_source = source(data, member, &checked).unwrap();
        assert_eq!(project_source["kind"], "project");
        let href = project_source["href"].as_str().unwrap();
        assert!(href.contains("task=helper%2F%E6%95%B0%E5%AD%A6&taskVersion=revision+%2B+1"));
        assert_eq!(
            source(data, stranger, &full).unwrap(),
            json!({"kind":"published"})
        );
        assert_eq!(
            source(data, "public", &full).unwrap(),
            json!({"kind":"published"})
        );

        project["project"]["members"] = json!([]);
        project["project"]["visibility"] = "public".into();
        project["bindings"][0]["exposure"] = "public".into();
        write_record(&project_path, &project).unwrap();
        assert_eq!(
            source(data, member, &full).unwrap()["kind"],
            "public-result"
        );
        assert_eq!(
            source(data, "public", &full).unwrap()["kind"],
            "public-result"
        );
        assert_eq!(
            source(data, "public", &checked).unwrap(),
            json!({"kind":"published"})
        );
        checked["mathematics"]["source"]["taskVersion"] = "a different version".into();
        assert_eq!(
            source(data, owner, &checked).unwrap(),
            json!({"kind":"published"})
        );

        std::fs::remove_file(run_path.join("run.json")).unwrap();
        assert_eq!(
            source(data, "public", &full).unwrap(),
            json!({"kind":"published"})
        );
    }
}
