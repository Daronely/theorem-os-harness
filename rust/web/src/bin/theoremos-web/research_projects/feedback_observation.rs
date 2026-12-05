//! Project feedback is refreshed from the run's saved receipts and observation.
use super::{
    ReadError, Value,
    annotations::bump,
    json, rows,
    view::{Project, Viewer},
    write,
};

fn includes(values: &Value, value: &str) -> bool {
    rows(values).iter().any(|saved| saved == value)
}

#[derive(Default)]
struct ResultRefs(Vec<Value>);

impl ResultRefs {
    fn from_saved(saved: &Value) -> Self {
        let mut refs = Self::default();
        for value in rows(saved).iter().filter_map(Value::as_str) {
            refs.add(value.to_owned());
        }
        refs
    }

    fn add(&mut self, value: String) {
        if !self.contains(&value) {
            self.0.push(value.into());
        }
    }

    fn contains(&self, value: &str) -> bool {
        self.0.iter().any(|saved| saved == value)
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn copy_optional(target: &mut Value, source: &Value, keys: &[&str]) {
    for key in keys {
        if let Some(value) = source.get(*key) {
            target[*key] = value.clone();
        }
    }
}

fn task_tag(id: &Value, version: &Value) -> String {
    format!("task:{}@{}", text(id), text(version))
}

fn task_ref(value: &Value) -> Value {
    json!({"id":value["id"],"version":value["version"]})
}

fn agent_decision(record: &mut Value, guidance: &Value) {
    let decision = &guidance["decision"];
    if !decision.is_object()
        || decision["guidanceId"] != record["id"]
        || !matches!(
            record["kind"].as_str(),
            Some("guidance" | "proof-submission")
        )
        || record["decision"]["actor"]["kind"] == "human"
        || (record["decision"]["status"] == "pending"
            && rows(&record["reviewHistory"])
                .iter()
                .any(|item| item["action"] == "resubmit"))
    {
        return;
    }
    let references = rows(&decision["evidenceRefs"])
        .iter()
        .map(|reference| match reference["kind"].as_str() {
            Some("edit") => format!("edit:{}", text(&reference["id"])),
            Some("plan") => format!("plan:{}", text(&reference["version"])),
            _ => task_tag(&reference["id"], &reference["version"]),
        })
        .collect::<Vec<_>>();
    let mut result = json!({
        "status":decision["status"],
        "actor":{"kind":"agent","id":decision["workerId"],"displayName":decision["workerId"]},
        "evidenceRefs":references,
    });
    copy_optional(
        &mut result,
        decision,
        &["reason", "decidedAt", "sourceTaskRef", "sourcePlanVersion"],
    );
    record["decision"] = result;
}

fn project_edit(record: &mut Value, inspection: &Value, edit: &Value) {
    if edit["status"] == "rejected" {
        record["execution"]["status"] = "failed".into();
        return;
    }
    if edit["status"] != "applied" {
        return;
    }
    let previous = &record["execution"];
    let key = format!("edit:{}", text(&edit["id"]));
    let mut refs = ResultRefs::from_saved(&previous["resultRefs"]);
    let tasks = if let Some(tasks) = edit["recheck"]["tasks"].as_array() {
        tasks
            .iter()
            .map(|task| json!({"id":task["taskId"],"version":task["taskDigest"]}))
            .collect()
    } else if refs.contains(&key) {
        rows(&previous["taskRefs"]).to_vec()
    } else if inspection.get("planVersion") == edit.get("planVersion") {
        rows(&edit["affectedTasks"])
            .iter()
            .filter_map(|id| {
                rows(&inspection["tasks"])
                    .iter()
                    .find(|task| task["id"] == *id)
                    .map(task_ref)
            })
            .collect()
    } else {
        vec![]
    };
    refs.add(key);
    let mut execution = json!({"status":"completed","taskRefs":tasks,"resultRefs":refs.0});
    copy_optional(&mut execution, edit, &["planVersion"]);
    record["execution"] = execution;
}

fn parse_task_tag(value: &str) -> Option<(&str, &str)> {
    let (id, version) = value.strip_prefix("task:")?.split_once('@')?;
    (!id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        && !version.is_empty()
        && !version.contains(['\n', '\r', '\u{2028}', '\u{2029}']))
    .then_some((id, version))
}

#[derive(PartialEq)]
enum TaskState {
    Completed,
    Superseded,
    Running,
    Pending,
}

fn task_progress(observation: &Value, id: &str, version: &str, refs: &mut ResultRefs) -> TaskState {
    let key = format!("task:{id}@{version}");
    let task = rows(&observation["history"])
        .iter()
        .chain(rows(&observation["inspection"]["tasks"]))
        .rev()
        .find(|task| task["id"] == id && task["version"] == version);
    let Some(task) = task else {
        return if refs.contains(&key) {
            TaskState::Completed
        } else {
            TaskState::Superseded
        };
    };
    let proof = &task["proof"];
    if task["status"] == "completed" || proof["status"] == "checked" {
        refs.add(key);
        for receipt in rows(&proof["receiptIds"]).iter().filter_map(Value::as_str) {
            refs.add(format!("check:{receipt}"));
        }
        for check in rows(&observation["checks"]) {
            if check["taskId"] == id
                && check["taskVersion"] == version
                && check["record"]["passed"] == true
                && (text(&proof["commit"]).is_empty() || check["commit"] == proof["commit"])
            {
                refs.add(format!("check:{}", text(&check["id"])));
            }
        }
        for delivery in rows(&observation["deliveries"]) {
            if delivery["taskId"] == id
                && delivery["taskDigest"] == version
                && !matches!(delivery["status"].as_str(), Some("superseded" | "rejected"))
            {
                refs.add(format!("delivery:{}", text(&delivery["id"])));
            }
        }
        TaskState::Completed
    } else if matches!(
        task["status"].as_str(),
        Some("running" | "working" | "delivered" | "integrated" | "conditional")
    ) || task["attempts"]
        .as_u64()
        .is_some_and(|attempts| attempts > 0)
    {
        TaskState::Running
    } else {
        TaskState::Pending
    }
}

fn guidance_execution(record: &mut Value, observation: &Value) {
    let decision = &record["decision"];
    let inspection = &observation["inspection"];
    let previous = &record["execution"];
    let evidence = rows(&decision["evidenceRefs"]);
    let tasks = evidence
        .iter()
        .filter_map(|reference| parse_task_tag(text(reference)))
        .collect::<Vec<_>>();
    let mut refs = ResultRefs::from_saved(&previous["resultRefs"]);
    let plan = evidence
        .iter()
        .filter_map(|reference| text(reference).strip_prefix("plan:"))
        .find(|version| {
            decision["sourcePlanVersion"] != *version
                && (inspection["planVersion"] == *version
                    || refs.contains(&format!("plan:{version}"))
                    || (decision["actor"]["kind"] == "agent"
                        && !text(&decision["sourcePlanVersion"]).is_empty()))
        })
        .filter(|version| !version.is_empty());
    if tasks.is_empty() && plan.is_none() {
        return;
    }
    if let Some(version) = plan {
        refs.add(format!("plan:{version}"));
    }
    let states = tasks
        .iter()
        .map(|(id, version)| task_progress(observation, id, version, &mut refs))
        .collect::<Vec<_>>();
    let status = if states.iter().all(|state| *state == TaskState::Completed) {
        "completed"
    } else if states.iter().all(|state| *state == TaskState::Superseded) {
        "superseded"
    } else if plan.is_some()
        || states
            .iter()
            .any(|state| matches!(state, TaskState::Running | TaskState::Completed))
    {
        "running"
    } else {
        "not-started"
    };
    let tasks = if !tasks.is_empty() {
        tasks
            .into_iter()
            .map(|(id, version)| json!({"id":id,"version":version}))
            .collect()
    } else if previous["planVersion"].as_str() == plan {
        rows(&previous["taskRefs"]).to_vec()
    } else if inspection["planVersion"].as_str() == plan {
        rows(&inspection["tasks"]).iter().map(task_ref).collect()
    } else {
        vec![]
    };
    let mut execution = json!({"status":status,"taskRefs":tasks,"resultRefs":refs.0});
    if let Some(version) = plan {
        execution["planVersion"] = version.into();
    }
    record["execution"] = execution;
}

fn candidate_execution(record: &mut Value, observation: &Value) {
    let payload = &record["payload"];
    let reference = &record["target"]["taskRef"];
    let Some(candidate) = payload["source"].as_str() else {
        return;
    };
    if !reference.is_object() || record["delivery"]["status"] != "delivered" {
        return;
    }
    let tasks = rows(&observation["inspection"]["tasks"]);
    let task = tasks
        .iter()
        .chain(rows(&observation["history"]))
        .find(|task| task["id"] == reference["id"] && task["version"] == reference["version"]);
    let Some(task) = task else {
        if tasks
            .iter()
            .any(|task| task["id"] == reference["id"] && task["version"] != reference["version"])
            && record["execution"]["status"] != "completed"
        {
            record["execution"]["status"] = "superseded".into();
        }
        return;
    };
    let proof = &task["proof"];
    if text(&proof["commit"]).is_empty()
        || text(&proof["sourceDigest"]).is_empty()
        || !matches!(proof["status"].as_str(), Some("checked" | "conditional"))
    {
        return;
    }
    let base = &payload["base"];
    let Some(source) = rows(&observation["sources"]).iter().find(|source| {
        source["taskId"] == reference["id"]
            && source["taskVersion"] == reference["version"]
            && source["file"] == base["file"]
            && source["commit"] != base["commit"]
            && source["commit"] == proof["commit"]
            && source["sourceDigest"] == proof["sourceDigest"]
            && source["environmentDigest"] == base["environmentDigest"]
            && source["source"].as_str().is_some_and(|source| {
                source.trim_end_matches('\n') == candidate.trim_end_matches('\n')
            })
    }) else {
        return;
    };
    let checks = rows(&observation["checks"])
        .iter()
        .filter(|check| {
            check["taskId"] == reference["id"]
                && check["taskVersion"] == reference["version"]
                && ["commit", "sourceDigest", "environmentDigest"]
                    .iter()
                    .all(|key| check[*key] == source[*key])
                && check["record"]["passed"] == true
        })
        .collect::<Vec<_>>();
    if checks.is_empty() {
        return;
    }
    let conditional = proof["status"] == "conditional"
        || !rows(&proof["conditions"]).is_empty()
        || checks
            .iter()
            .any(|check| !rows(&check["record"]["conditions"]).is_empty());
    let mut refs = ResultRefs::from_saved(&record["execution"]["resultRefs"]);
    refs.add(task_tag(&reference["id"], &reference["version"]));
    for check in checks {
        refs.add(format!("check:{}", text(&check["id"])));
    }
    record["execution"] = json!({"status":if conditional {"running"} else {"completed"},"taskRefs":[reference],"resultRefs":refs.0});
}

pub(super) fn execution(record: &mut Value, observation: &Value, initial_approval: &Value) {
    let inspection = &observation["inspection"];
    if record["kind"] == "plan-approval" {
        if let Some(approval) = [initial_approval, &inspection["planApproval"]]
            .into_iter()
            .find(|approval| approval.get("approvedId") == record.get("id") && approval.is_object())
        {
            let id = &record["id"];
            let mut refs = ResultRefs::from_saved(&record["execution"]["resultRefs"]);
            refs.add(format!("plan-approval:{}", text(id)));
            let mut execution = json!({"status":"completed","taskRefs":[],"resultRefs":refs.0});
            if let Some(version) = approval.get("approvedVersion") {
                execution["planVersion"] = version.clone();
            }
            record["delivery"] = json!({"status":"delivered","commandId":id});
            record["execution"] = execution;
        }
        return;
    }
    if !observation.is_object() {
        return;
    }
    if record["kind"] == "proof-submission" {
        if record["proofCheck"]["status"] == "checked" {
            candidate_execution(record, observation);
        }
        return;
    }
    let accepted = record["decision"]["status"] == "accepted";
    let decision_refs = &record["decision"]["evidenceRefs"];
    if let Some(edit) = rows(&inspection["edits"]).iter().find(|edit| {
        edit["id"] == record["id"]
            || (accepted
                && (includes(decision_refs, &format!("edit:{}", text(&edit["id"])))
                    || (!text(&edit["planVersion"]).is_empty()
                        && includes(
                            decision_refs,
                            &format!("plan:{}", text(&edit["planVersion"])),
                        ))))
    }) && matches!(edit["status"].as_str(), Some("applied" | "rejected"))
    {
        project_edit(record, inspection, edit);
        return;
    }
    if accepted && record["kind"] == "guidance" {
        guidance_execution(record, observation);
    }
}

fn project_record(record: &mut Value, observation: &Value, initial_approval: &Value) -> bool {
    let before = record.clone();
    if let Some(guidance) = rows(&observation["guidance"])
        .iter()
        .find(|guidance| guidance["id"] == record["id"])
    {
        if !matches!(
            record["delivery"]["status"].as_str(),
            Some("delivered" | "failed")
        ) {
            let mut delivery = json!({"status":guidance["status"],"commandId":record["id"]});
            copy_optional(&mut delivery, guidance, &["reason"]);
            record["delivery"] = delivery;
        }
        agent_decision(record, guidance);
    }
    execution(record, observation, initial_approval);
    *record != before
}

/// The caller resolves the read grant and the saved run. Only the in-memory project is updated.
pub(super) fn refresh(
    project: &mut Project,
    run_owner: &Viewer,
    run: &Value,
) -> Result<bool, ReadError> {
    let observation = &run["observation"];
    let approval = &run["initialPlanApproval"]["receipt"];
    if !observation.is_object() && !approval.is_object() {
        return Ok(false);
    }
    let Some(run_id) = run["id"].as_str() else {
        return Ok(false);
    };
    let mut changed = Vec::new();
    for feedback in write::list_mut(&mut project.0, "feedback")? {
        if feedback["target"]["runId"] == run_id && project_record(feedback, observation, approval)
        {
            bump(feedback, &write::now())?;
            changed.push(feedback["id"].clone());
        }
    }
    for feedback_id in &changed {
        write::add_event(
            &mut project.0,
            run_owner,
            ("feedback-updated", "同步运行反馈证据"),
            None,
            &json!({"feedbackId":feedback_id}),
        )?;
    }
    if !changed.is_empty() {
        bump(&mut project.0["project"], &write::now())?;
    }
    Ok(!changed.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feedback(kind: &str) -> Value {
        json!({
            "id":"review","kind":kind,"target":{"runId":"proof"},"revision":3,
            "delivery":{"status":"queued"}, "decision":{"status":"pending","evidenceRefs":[]},
            "execution":{"status":"not-started","taskRefs":[],"resultRefs":[]},
        })
    }

    #[test]
    fn journals_agent_evidence_once_and_keeps_the_historical_task() {
        let root = tempfile::tempdir().unwrap();
        let owner = Viewer::new(root.path(), "run-owner").unwrap();
        let mut other = feedback("guidance");
        other["target"]["runId"] = "another-proof".into();
        let mut project = Project(json!({
            "project":{"id":"project","revision":8},"feedback":[feedback("guidance"),other],"activity":[],
        }));
        let mut run = json!({"id":"proof","observation":{
            "guidance":[{"id":"review","status":"delivered","decision":{
                "guidanceId":"review","status":"accepted","reason":"Try the lemma","workerId":"lead",
                "sourcePlanVersion":"old-plan","evidenceRefs":[{"kind":"plan","version":"new-plan"},
                    {"kind":"task","id":"lemma","version":"original"}],
            }}],
            "inspection":{"planVersion":"new-plan","tasks":[{"id":"lemma","version":"original","status":"running"}]},
        }});
        assert!(refresh(&mut project, &owner, &run).unwrap());
        assert_eq!(
            project.0["feedback"][0]["delivery"],
            json!({"status":"delivered","commandId":"review"})
        );
        assert_eq!(
            project.0["feedback"][0]["decision"]["actor"]["kind"],
            "agent"
        );
        assert_eq!(project.0["feedback"][0]["execution"]["status"], "running");
        assert!(!refresh(&mut project, &owner, &run).unwrap());
        let observed = &mut run["observation"];
        observed["inspection"] =
            json!({"planVersion":"later-plan","tasks":[{"id":"lemma","version":"later"}]});
        observed["history"] = json!([{"id":"lemma","version":"original","status":"completed","proof":{
            "status":"checked","commit":"valid","receiptIds":["receipt"]}}]);
        observed["checks"] = json!([
            {"id":"receipt","taskId":"lemma","taskVersion":"original","commit":"valid","record":{"passed":true}},
            {"id":"foreign","taskId":"lemma","taskVersion":"original","commit":"stale","record":{"passed":true}},
        ]);
        observed["deliveries"] = json!([
            {"id":"linked","taskId":"lemma","taskDigest":"original","status":"checked"},
            {"id":"bad","taskId":"lemma","taskDigest":"original","status":"rejected"},
        ]);
        assert!(refresh(&mut project, &owner, &run).unwrap());
        assert_eq!(
            project.0["feedback"][0]["execution"],
            json!({
                "status":"completed","planVersion":"new-plan","taskRefs":[{"id":"lemma","version":"original"}],
                "resultRefs":["plan:new-plan","task:lemma@original","check:receipt","delivery:linked"],
            })
        );
        assert_eq!(project.0["feedback"][0]["revision"], 5);
        assert_eq!(project.0["feedback"][1]["revision"], 3);
        assert_eq!(project.0["project"]["revision"], 10);
        assert_eq!(project.0["activity"].as_array().unwrap().len(), 2);
        assert_eq!(project.0["activity"][1]["actor"], owner.author());
        assert!(!refresh(&mut project, &owner, &run).unwrap());
    }

    #[test]
    fn preserves_human_decisions_and_uses_the_exact_edit_recheck_or_frozen_approval() {
        let mut record = feedback("guidance");
        record["decision"] =
            json!({"status":"accepted","actor":{"kind":"human"},"evidenceRefs":["edit:saved"]});
        let mut observed = json!({"guidance":[{"id":"review","status":"delivered","decision":{
            "guidanceId":"review","status":"declined","workerId":"lead","evidenceRefs":[],
        }}],"inspection":{"planVersion":"latest","edits":[{"id":"saved","status":"applied","planVersion":"approved",
            "recheck":{"tasks":[{"taskId":"goal","taskDigest":"version-approved"}]},
        }]}});
        assert!(project_record(&mut record, &observed, &Value::Null));
        assert_eq!(record["decision"]["status"], "accepted");
        assert_eq!(
            record["execution"],
            json!({"status":"completed","planVersion":"approved",
            "taskRefs":[{"id":"goal","version":"version-approved"}],"resultRefs":["edit:saved"]})
        );
        observed["inspection"]["edits"][0]["recheck"] = Value::Null;
        assert!(!project_record(&mut record, &observed, &Value::Null));
        let mut approval = feedback("plan-approval");
        observed["inspection"]["planApproval"] =
            json!({"approvedId":"review","approvedVersion":"later"});
        assert!(project_record(
            &mut approval,
            &observed,
            &json!({"approvedId":"review","approvedVersion":"initial"})
        ));
        assert_eq!(approval["execution"]["planVersion"], "initial");
        assert_eq!(
            approval["execution"]["resultRefs"],
            json!(["plan-approval:review"])
        );
    }

    #[test]
    fn candidate_execution_requires_matching_source_and_checks_and_retains_conditions() {
        let mut record = feedback("proof-submission");
        record["delivery"]["status"] = "delivered".into();
        record["proofCheck"] = json!({"status":"checked"});
        record["target"]["taskRef"] = json!({"id":"goal","version":"original"});
        record["payload"] = json!({"source":"theorem target : True := by\n  trivial", "base":{
            "file":"Submission.lean","commit":"base","environmentDigest":"environment",
        }});
        let mut observed = json!({"inspection":{"tasks":[{"id":"goal","version":"original","proof":{
            "status":"checked","commit":"next","sourceDigest":"candidate"},
        }]},"sources":[{"taskId":"goal","taskVersion":"original","file":"Submission.lean","commit":"next",
            "sourceDigest":"candidate","environmentDigest":"environment","source":"theorem target : True := by\n trivial\n",
        }],"checks":[{"id":"receipt","taskId":"goal","taskVersion":"original","commit":"next","sourceDigest":"candidate",
            "environmentDigest":"wrong","record":{"passed":true,"conditions":["remaining assumption"]},
        }]});
        assert!(!project_record(&mut record, &observed, &Value::Null));
        observed["sources"][0]["source"] = "theorem target : True := by\n  trivial\n\n".into();
        assert!(!project_record(&mut record, &observed, &Value::Null));
        observed["checks"][0]["environmentDigest"] = "environment".into();
        assert!(project_record(&mut record, &observed, &Value::Null));
        assert_eq!(record["execution"]["status"], "running");
        observed["checks"][0]["record"]["conditions"] = json!([]);
        assert!(project_record(&mut record, &observed, &Value::Null));
        assert_eq!(
            record["execution"],
            json!({"status":"completed","taskRefs":[{"id":"goal","version":"original"}],
                "resultRefs":["task:goal@original","check:receipt"],
            })
        );
        assert_eq!(record["decision"]["status"], "pending");
    }
}
