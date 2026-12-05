//! Remove a departed account from the research project records it could access.
use super::{ReadError, Value, id, json, record, researcher_id, rows, write};
use crate::record_file::write_record;
use std::{collections::HashSet, fs, io, path::Path};

// Serialize with project mutations while reading, scrubbing and replacing the records.
pub(super) fn forget_owner(data: &Path, owner: &str) -> Result<(), ReadError> {
    let researcher = researcher_id(owner);
    let directory = data.join("research/projects");
    match fs::read_dir(&directory) {
        Ok(entries) => {
            for entry in entries {
                let path = entry?.path();
                let Some(project_id) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .filter(|stem| id(stem))
                else {
                    continue;
                };
                if path.extension().is_none_or(|ext| ext != "json") {
                    continue;
                }
                let Some(mut project) = record(&path)? else {
                    continue;
                };
                let owned = project["owner"] == owner;
                if !owned && !forget_from_project(&mut project, owner, &researcher) {
                    continue;
                }
                if project["project"]["id"] != project_id {
                    return Err(ReadError::Invalid(
                        "research project ID does not match its record".into(),
                    ));
                }
                if owned {
                    remove_record(&path)?;
                } else {
                    let revision = project["project"]["revision"]
                        .as_u64()
                        .and_then(|revision| revision.checked_add(1))
                        .ok_or_else(|| {
                            ReadError::Invalid("invalid research project revision".into())
                        })?;
                    project["project"]["revision"] = revision.into();
                    project["project"]["updatedAt"] = write::now().into();
                    write_record(&path, &project)?;
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    remove_record(
        &data
            .join("research/people")
            .join(format!("{researcher}.json")),
    )
}

fn remove_record(path: &Path) -> Result<(), ReadError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(fs::File::open(path.parent().unwrap())?.sync_all()?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn keep(record: &mut Value, key: &str, mut check: impl FnMut(&Value) -> bool) -> bool {
    let Some(entries) = record.get_mut(key).and_then(Value::as_array_mut) else {
        return false;
    };
    let original = entries.len();
    entries.retain(|entry| check(entry));
    entries.len() != original
}

fn entries<'a>(record: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    record
        .get_mut(key)
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
}

fn ids(list: &Value, key: &str) -> HashSet<String> {
    rows(list)
        .iter()
        .filter_map(|value| value[key].as_str().map(str::to_owned))
        .collect()
}

fn includes(ids: &HashSet<String>, field: &Value) -> bool {
    field.as_str().is_some_and(|id| ids.contains(id))
}

fn remove(record: &mut Value, key: &str) {
    if let Some(object) = record.as_object_mut() {
        object.shift_remove(key);
    }
}

struct Departed<'a> {
    researcher: &'a str,
    removed_runs: HashSet<String>,
    replacement: Value,
    decision_actor: Value,
}

impl Departed<'_> {
    fn redact(&self, record: &mut Value, path: &str, decision: bool) -> bool {
        if let Some(author) = record.pointer_mut(path)
            && author["id"] == self.researcher
        {
            *author = if decision {
                &self.decision_actor
            } else {
                &self.replacement
            }
            .clone();
            return true;
        }
        false
    }

    fn authored(&self, record: &Value) -> bool {
        record["author"]["id"] == self.researcher
    }

    fn target_removed(&self, record: &Value) -> bool {
        includes(&self.removed_runs, &record["target"]["runId"])
    }

    fn forget_continuation(&self, record: &mut Value, path: &str) -> bool {
        let Some(continuation) = record.get_mut(path) else {
            return false;
        };
        if !self.redact(continuation, "/actor", false) {
            return false;
        }
        continuation["text"] = "".into();
        true
    }

    fn forget_feedback(&self, feedback: &mut Value) -> bool {
        let mut changed = self.redact(feedback, "/decision/actor", true);
        for decision in entries(feedback, "decisionHistory") {
            changed |= self.redact(decision, "/actor", true);
        }
        if feedback["review"]["reviewer"]["id"] == self.researcher {
            remove(feedback, "review");
            changed = true;
        } else {
            changed |= self.redact(feedback, "/review/assignedBy", false);
        }
        changed |= keep(feedback, "reviewHistory", |item| {
            item["actor"]["id"] != self.researcher && item["reviewer"]["id"] != self.researcher
        });
        changed |= keep(feedback, "reviewComments", |item| !self.authored(item));
        for path in [
            "/issueSource/resolution/author",
            "/issueSource/proposal/author",
            "/candidateDelivery/approvedBy",
        ] {
            changed |= self.redact(feedback, path, false);
        }
        for key in ["continuation", "reviewContinuation"] {
            changed |= self.forget_continuation(feedback, key);
        }
        if let Some(snapshot) = feedback.pointer_mut("/candidateRevision/parentSnapshot") {
            changed |= self.redact(snapshot, "/decision/actor", true);
            changed |= keep(snapshot, "comments", |comment| !self.authored(comment));
        }
        changed
    }

    fn forget_annotation(&self, annotation: &mut Value) -> bool {
        let mut changed = keep(annotation, "replies", |reply| !self.authored(reply));
        if let Some(resolution) = annotation.get_mut("resolution")
            && self.redact(resolution, "/actor", false)
        {
            remove(resolution, "text");
            changed = true;
        }
        if annotation["lastAction"]["actor"]["id"] == self.researcher {
            remove(annotation, "lastAction");
            changed = true;
        }
        changed
    }

    fn forget_collaboration(&self, state: &mut Value) -> bool {
        let not_participant =
            |item: &Value| !self.authored(item) && item["recipient"]["id"] != self.researcher;
        let mut changed = keep(state, "invitations", not_participant);
        for link in entries(state, "invitationLinks") {
            changed |= self.redact(link, "/acceptedBy", false);
        }
        changed |= keep(state, "handoffs", |item| {
            not_participant(item) && !self.target_removed(item)
        });
        for handoff in entries(state, "handoffs") {
            changed |= self.forget_continuation(handoff, "continuation");
        }
        changed |= keep(state, "issues", |item| {
            !self.authored(item) && !self.target_removed(item)
        });
        for issue in entries(state, "issues") {
            changed |= keep(issue, "replies", |item| !self.authored(item));
            changed |= self.redact(issue, "/resolution/author", false);
            for resolution in entries(issue, "resolutionHistory") {
                changed |= self.redact(resolution, "/author", false);
            }
        }
        changed
    }
}

fn forget_from_project(project: &mut Value, owner: &str, researcher: &str) -> bool {
    let departed = Departed {
        researcher,
        removed_runs: rows(&project["bindings"])
            .iter()
            .filter(|binding| binding["runOwner"] == owner)
            .filter_map(|binding| binding["runId"].as_str().map(str::to_owned))
            .collect(),
        replacement: json!({"id":"deleted-researcher","displayName":"Deleted researcher"}),
        decision_actor: json!({"kind":"human","id":"deleted-researcher","displayName":"Deleted researcher"}),
    };
    let keep_target = |item: &Value| !departed.authored(item) && !departed.target_removed(item);
    let mut changed = false;
    if let Some(summary) = project.get_mut("project") {
        changed |= keep(summary, "members", |member| {
            member["researcherId"] != researcher
        });
    }
    changed |= keep(project, "bindings", |item| item["runOwner"] != owner);
    changed |= keep(project, "feedback", keep_target);
    for feedback in entries(project, "feedback") {
        changed |= departed.forget_feedback(feedback);
    }
    changed |= keep(project, "assignments", keep_target);
    for assignment in entries(project, "assignments") {
        changed |= departed.forget_continuation(assignment, "continuation");
    }
    changed |= keep(project, "annotations", keep_target);
    for annotation in entries(project, "annotations") {
        changed |= departed.forget_annotation(annotation);
    }
    if let Some(collaboration) = project.get_mut("collaboration") {
        changed |= departed.forget_collaboration(collaboration);
    }
    changed |= keep(project, "contributions", |item| {
        !departed.authored(item) && !includes(&departed.removed_runs, &item["runId"])
    });
    changed |= keep(project, "activity", |item| {
        item["actor"]["id"] != researcher && !includes(&departed.removed_runs, &item["runId"])
    });
    for version in entries(project, "versions") {
        changed |= departed.redact(version, "/author", false);
    }
    if changed {
        if project["assignments"].is_null() {
            project["assignments"] = json!([]);
        }
        prune_references(project);
    }
    changed
}

fn prune_references(project: &mut Value) {
    let feedback_ids = ids(&project["feedback"], "id");
    keep(project, "annotations", |item| {
        item["feedbackId"]
            .as_str()
            .is_none_or(|id| id.is_empty() || feedback_ids.contains(id))
    });
    if let Some(collaboration) = project.get_mut("collaboration") {
        for handoff in entries(collaboration, "handoffs") {
            keep(handoff, "feedbackIds", |id| includes(&feedback_ids, id));
        }
        for issue in entries(collaboration, "issues") {
            if issue["sourceFeedbackId"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && !feedback_ids.contains(id))
            {
                remove(issue, "sourceFeedbackId");
            }
            let reply_ids = ids(&issue["replies"], "id");
            for reply in entries(issue, "replies") {
                keep(reply, "feedbackIds", |id| includes(&feedback_ids, id));
                if reply["replyTo"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty() && !reply_ids.contains(id))
                {
                    remove(reply, "replyTo");
                }
            }
            let prune_resolution = |resolution: &mut Value| {
                keep(resolution, "feedbackIds", |id| includes(&feedback_ids, id));
                if !includes(&reply_ids, &resolution["proposalId"]) {
                    remove(resolution, "proposalId");
                }
            };
            for resolution in entries(issue, "resolutionHistory") {
                prune_resolution(resolution);
            }
            if let Some(resolution) = issue.get_mut("resolution") {
                prune_resolution(resolution);
            }
        }
    }
    for feedback in entries(project, "feedback") {
        if let Some(revision) = feedback.get_mut("candidateRevision") {
            let comment_ids = ids(&revision["parentSnapshot"]["comments"], "id");
            keep(revision, "responses", |item| {
                includes(&comment_ids, &item["commentId"])
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_history_only_actor_and_leaves_revision_stable_on_retry() {
        let data = tempfile::tempdir().unwrap();
        let owner = "account:departed";
        let researcher = researcher_id(owner);
        let actor = json!({"id":researcher,"displayName":"Private Name","kind":"human"});
        let file = data.path().join("research/projects/history.json");
        let project = json!({
            "owner":"account:other", "project":{"id":"history","revision":5,"members":[]},
            "bindings":[], "feedback":[{"decisionHistory":[{"actor":actor,"action":"comment"}]}],
            "requests":{"untouched":{"digest":"original-digest"}},
        });
        write_record(&file, &project).unwrap();
        forget_owner(data.path(), owner).unwrap();
        let cleaned = record(&file).unwrap().unwrap();
        assert_eq!(cleaned["project"]["revision"], 6);
        assert_eq!(cleaned["requests"], project["requests"]);
        assert_eq!(
            cleaned["feedback"][0]["decisionHistory"][0],
            json!({
                "action":"comment",
                "actor":{"id":"deleted-researcher","displayName":"Deleted researcher","kind":"human"}
            })
        );
        forget_owner(data.path(), owner).unwrap();
        assert_eq!(record(&file).unwrap().unwrap(), cleaned);
    }

    #[test]
    fn scrubs_collaboration_and_preserves_surviving_evidence() {
        let owner = "account:departed";
        let researcher = researcher_id(owner);
        let author = json!({"id":researcher,"displayName":"Private Name"});
        let mut project = json!({
            "project":{"members":[{"researcherId":researcher},{"researcherId":"retained"}]},
            "bindings":[{"runId":"removed-run","runOwner":owner},{"runId":"retained-run","runOwner":"other"}],
            "versions":[{"id":"version","author":author,"source":"theorem retained : True := by trivial"}],
            "feedback":[
                {"id":"removed-feedback","author":author},
                {"id":"removed-run-feedback","target":{"runId":"removed-run"}},
                {"id":"retained-feedback", "review":{"reviewer":author},
                    "candidateRevision":{"parentSnapshot":{"comments":[{"id":"removed-comment","author":author},{"id":"retained-comment"}]},
                        "responses":[{"commentId":"removed-comment"},{"commentId":"retained-comment"}]},
                    "continuation":{"actor":author,"text":"Private text","runId":"retained-run"}},
            ],
            "annotations":[
                {"id":"orphan-annotation","feedbackId":"removed-feedback"},
                {"id":"retained-annotation","replies":[{"id":"removed-reply","author":author},{"id":"retained-reply"}],
                    "lastAction":{"actor":author},"resolution":{"actor":author,"text":"Private text"}},
            ],
            "collaboration":{
                "invitations":[{"recipient":author}],
                "handoffs":[{"feedbackIds":["removed-feedback","retained-feedback"]}],
                "issues":[{"sourceFeedbackId":"removed-feedback","replies":[
                    {"id":"removed-issue-reply","author":author},
                    {"id":"surviving-issue-reply","replyTo":"removed-issue-reply","feedbackIds":["removed-feedback","retained-feedback"]},
                ],"resolution":{"author":author,"proposalId":"removed-issue-reply","feedbackIds":["removed-feedback","retained-feedback"]}}],
            },
        });
        assert!(forget_from_project(&mut project, owner, &researcher));
        assert!(!project.to_string().contains(&researcher));
        assert!(!project.to_string().contains("Private text"));
        assert!(!project.to_string().contains("removed-feedback"));
        assert!(!project.to_string().contains("removed-issue-reply"));
        assert!(!project.to_string().contains("removed-run"));
        assert_eq!(project["bindings"][0]["runId"], "retained-run");
        assert_eq!(
            project["versions"][0]["source"],
            "theorem retained : True := by trivial"
        );
        assert_eq!(
            project["feedback"][0]["candidateRevision"]["responses"],
            json!([{"commentId":"retained-comment"}])
        );
        assert_eq!(
            project["annotations"][0]["resolution"]["actor"]["id"],
            "deleted-researcher"
        );
        assert_eq!(
            project["collaboration"]["issues"][0]["resolution"]["feedbackIds"],
            json!(["retained-feedback"])
        );
        assert!(!forget_from_project(&mut project, owner, &researcher));
    }
}
