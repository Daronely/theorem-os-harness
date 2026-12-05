use super::{Value, copy, join, json, rows, string};
use serde_json::Map;

pub(in crate::research_projects) fn task(
    observed: &Value,
    observation: &Value,
    href: impl Fn(&Value) -> String,
) -> Value {
    task_with_checks(observed, observation, rows(&observation["checks"]), href)
}

pub(in crate::research_projects) fn task_with_checks(
    observed: &Value,
    observation: &Value,
    checks: &[Value],
    href: impl Fn(&Value) -> String,
) -> Value {
    let inspection = &observation["inspection"];
    let workers = rows(&inspection["workers"]);
    let proof = &observed["proof"];
    let environment = &inspection["configuration"]["environmentDigest"];
    let mut agents = Vec::new();
    if let Some(owner) = observed["owner"].as_str().filter(|owner| !owner.is_empty()) {
        let mut agent = json!({"id":owner,"basis":"owner"});
        if let Some(worker) = workers.iter().find(|worker| worker["id"] == owner) {
            copy(&mut agent, "role", worker.get("role"));
        }
        agents.push(agent);
    }
    for worker in workers {
        if worker["task"] == observed["id"]
            && !agents.iter().any(|agent| agent["id"] == worker["id"])
        {
            let mut agent = json!({"id":worker["id"],"basis":"assignment"});
            copy(&mut agent, "role", worker.get("role"));
            agents.push(agent);
        }
    }
    let checks = checks
        .iter()
        .filter(|check| {
            check["taskId"] == observed["id"]
                && check["taskVersion"] == observed["version"]
                && check["commit"] == proof["commit"]
                && !string(&proof["commit"]).is_empty()
                && !string(&proof["sourceDigest"]).is_empty()
                && !string(environment).is_empty()
                && check["sourceDigest"] == proof["sourceDigest"]
                && check["environmentDigest"] == *environment
        })
        .map(|check| json!({"id":check["id"],"passed":check["record"]["passed"] == true}))
        .collect::<Vec<_>>();
    let mut value = json!({
        "id":observed["id"],"version":observed["version"],
        "title":observed.get("theorem").filter(|value| !value.is_null()).unwrap_or(&observed["objective"]),
        "kind":observed["kind"],"objective":observed["objective"],
        "dependsOn":rows(&observed["plannedDependencies"]),"premises":rows(&observed["premises"]),
        "status":observed["status"],"proofStatus":proof["status"],"checks":checks,"agents":agents,
    });
    copy(
        &mut value,
        "statement",
        observed
            .get("informalStatement")
            .filter(|value| !value.is_null())
            .or_else(|| observed.get("type")),
    );
    copy(&mut value, "derivation", observed.get("informalProof"));
    copy(&mut value, "finding", observed.get("finding"));
    copy(&mut value, "feedback", observed.get("feedback"));
    copy(&mut value, "commit", proof.get("commit"));
    copy(&mut value, "sourceDigest", proof.get("sourceDigest"));
    copy(
        &mut value,
        "environmentDigest",
        inspection["configuration"].get("environmentDigest"),
    );
    value["href"] = href(&value).into();
    value
}

pub(super) fn task_text(observed: &Value, observation: &Value) -> String {
    let premises = rows(&observed["premises"])
        .iter()
        .map(string)
        .collect::<Vec<_>>()
        .join("\n");
    let checks = rows(&observation["checks"])
        .iter()
        .filter(|check| {
            check["taskId"] == observed["id"] && check["taskVersion"] == observed["version"]
        })
        .map(|check| {
            format!(
                "{}: {}",
                string(&check["id"]),
                if check["record"]["passed"] == true {
                    "passed"
                } else {
                    "failed"
                },
            )
        })
        .collect::<Vec<_>>();
    join(
        ["objective", "statement"]
            .map(|field| string(&observed[field]))
            .into_iter()
            .chain(std::iter::once(premises.as_str()))
            .chain(
                ["derivation", "finding", "feedback", "status", "proofStatus"]
                    .map(|field| string(&observed[field])),
            )
            .chain(checks.iter().map(String::as_str)),
    )
}

fn refs(decision: &mut Value) -> &mut Vec<Value> {
    decision
        .as_object_mut()
        .unwrap()
        .entry("taskRefs")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .unwrap()
}

fn add_ref(decision: &mut Value, id: &Value, version: &Value, relation: &str) {
    let item = json!({"id":id,"version":version,"relation":relation});
    let refs = refs(decision);
    if !refs.contains(&item) {
        refs.push(item);
    }
}

fn add_task_ref(decision: &mut Value, reference: &Value, relation: &str) {
    if reference.is_object() {
        add_ref(decision, &reference["id"], &reference["version"], relation);
    }
}

fn snapshot(observation: &Value, ids: &[Value], href: impl Fn(&Value) -> String) -> Value {
    let tasks = rows(&observation["inspection"]["tasks"])
        .iter()
        .filter(|observed| ids.iter().any(|id| *id == observed["id"]))
        .map(|observed| task(observed, observation, &href))
        .collect::<Vec<_>>();
    let mut result = json!({
        "sequence":observation["sequence"],"stateDigest":observation["snapshot"]["stateDigest"],"tasks":tasks,
    });
    copy(
        &mut result,
        "planVersion",
        observation["inspection"].get("planVersion"),
    );
    result
}

fn ref_ids(item: &mut Value) -> Vec<Value> {
    refs(item)
        .iter()
        .map(|reference| reference["id"].clone())
        .collect()
}

fn unique<'a>(items: impl IntoIterator<Item = &'a Value>, key: &str) -> Vec<(&'a str, &'a Value)> {
    let mut result = Vec::<(&str, &Value)>::new();
    for item in items {
        if let Some(id) = item[key].as_str() {
            if let Some(saved) = result.iter_mut().find(|(key, _)| *key == id) {
                saved.1 = item;
            } else {
                result.push((id, item));
            }
        }
    }
    result
}

pub(super) fn decisions(
    observation: &Value,
    href: impl Fn(&Value) -> String,
) -> Map<String, Value> {
    brief_decisions(
        &[observation],
        &[],
        &Value::Null,
        &observation["webRunId"],
        href,
    )
}

pub(in crate::research_projects) fn brief_decisions(
    observations: &[&Value],
    commands: &[Value],
    project: &Value,
    run_id: &Value,
    href: impl Fn(&Value) -> String,
) -> Map<String, Value> {
    let mut decisions = Map::new();
    let guidance = unique(
        observations
            .iter()
            .flat_map(|frame| rows(&frame["guidance"])),
        "id",
    );
    for (id, item) in guidance {
        let verdict = &item["decision"];
        let evidence = rows(&verdict["evidenceRefs"]);
        let evidence_refs = evidence
            .iter()
            .map(|reference| match string(&reference["kind"]) {
                "plan" => format!("plan:{}", string(&reference["version"])),
                "task" => format!(
                    "task:{}@{}",
                    string(&reference["id"]),
                    string(&reference["version"])
                ),
                _ => format!("edit:{}", string(&reference["id"])),
            })
            .collect::<Vec<_>>();
        let mut decision = json!({
            "id":id,"text":item["text"],"delivery":item["status"],
            "decision":verdict.get("status").filter(|status| !status.is_null()).cloned().unwrap_or_else(|| json!("not-recorded")),
            "evidenceRefs":evidence_refs,
        });
        copy(&mut decision, "reason", verdict.get("reason"));
        add_task_ref(&mut decision, &item["taskRef"], "target");
        add_task_ref(&mut decision, &verdict["sourceTaskRef"], "reference");
        for reference in evidence
            .iter()
            .filter(|reference| reference["kind"] == "task")
        {
            add_task_ref(&mut decision, reference, "reference");
        }
        let ids = ref_ids(&mut decision);
        if let Some(frame) = by_ref(observations, &item["observationRef"]) {
            decision["before"] = snapshot(frame, &ids, &href);
        }
        decisions.insert(id.to_owned(), decision);
    }

    for feedback in rows(&project["feedback"])
        .iter()
        .filter(|item| item["target"]["runId"] == *run_id)
    {
        project_decision(&mut decisions, feedback, observations, &href);
    }

    let approvals = unique(
        observations
            .iter()
            .map(|frame| &frame["inspection"]["planApproval"]),
        "approvedId",
    );
    for (id, approval) in approvals.into_iter().filter(|(id, _)| !id.is_empty()) {
        let decision = decisions.entry(id.to_owned()).or_insert_with(|| {
            json!({
                "id":id,"text":"Plan approval","kind":"plan-approval","delivery":"recorded",
                "decision":approval["status"],"evidenceRefs":[],
            })
        });
        copy(decision, "planVersion", approval.get("approvedVersion"));
        let approved = approval["approvedVersion"]
            .as_str()
            .filter(|version| !version.is_empty())
            .and_then(|version| {
                observations
                    .iter()
                    .find(|frame| {
                        frame["inspection"]["planVersion"] == version
                            && frame["inspection"]["planApproval"]["approvedId"] == id
                    })
                    .copied()
            });
        if let Some(frame) = approved {
            for observed in rows(&frame["inspection"]["tasks"]) {
                add_task_ref(decision, observed, "plan");
            }
        }
        let ids = ref_ids(decision);
        copy(
            decision,
            "after",
            approved.map(|frame| snapshot(frame, &ids, &href)).as_ref(),
        );
    }

    let ordered_edits = unique(
        observations
            .iter()
            .flat_map(|frame| rows(&frame["inspection"]["edits"])),
        "id",
    );
    for (id, edit) in ordered_edits {
        let plan = edit["planVersion"]
            .as_str()
            .filter(|plan| !plan.is_empty())
            .map(|plan| format!("plan:{plan}"));
        decisions.entry(id.to_owned()).or_insert_with(|| {
            let mut decision = json!({
                "id":id,"text":"Plan edit","kind":"plan-edit","delivery":"recorded",
                "decision":edit["status"],"evidenceRefs":plan.as_ref().into_iter().collect::<Vec<_>>(),
            });
            copy(&mut decision, "reason", edit.get("reason"));
            decision
        });
        let edit_ref = format!("edit:{id}");
        for decision in decisions.values_mut() {
            let evidence = rows(&decision["evidenceRefs"]);
            if decision["id"] != id
                && !evidence.iter().any(|item| item == &edit_ref)
                && !plan
                    .as_ref()
                    .is_some_and(|plan| evidence.iter().any(|item| item == plan))
            {
                continue;
            }
            let rechecked = rows(&edit["recheck"]["tasks"]);
            let command = commands
                .iter()
                .find(|command| command["id"] == id)
                .unwrap_or(&Value::Null);
            let affected_ids = rows(&edit["affectedTasks"])
                .iter()
                .cloned()
                .chain(rows(&command["affectedTaskIds"]).iter().cloned())
                .chain(
                    rows(&command["changes"])
                        .iter()
                        .map(|item| item["taskId"].clone()),
                )
                .chain(rechecked.iter().map(|task| task["taskId"].clone()))
                .collect::<Vec<_>>();
            let mut ids = ref_ids(decision);
            ids.extend(affected_ids.iter().cloned());
            let before = edit["baseVersion"]
                .as_str()
                .filter(|version| !version.is_empty())
                .and_then(|version| {
                    observations
                        .iter()
                        .rfind(|frame| frame["inspection"]["planVersion"] == version)
                        .copied()
                });
            let after = if edit["status"] != "applied" || plan.is_none() {
                None
            } else if command["observation"]["webRunId"] == *run_id
                && command["observation"]["inspection"]["planVersion"] == edit["planVersion"]
            {
                Some(&command["observation"])
            } else {
                observations
                    .iter()
                    .find(|frame| {
                        frame["inspection"]["planVersion"] == edit["planVersion"]
                            && rows(&frame["inspection"]["edits"])
                                .iter()
                                .any(|item| item["id"] == id && item["status"] == "applied")
                    })
                    .copied()
            };
            copy(decision, "beforePlanVersion", edit.get("baseVersion"));
            copy(decision, "planVersion", edit.get("planVersion"));
            if let Some(frame) = before {
                decision["before"] = snapshot(frame, &ids, &href);
            }
            if let Some(frame) = after {
                decision["after"] = snapshot(frame, &ids, &href);
            }
            let relation = if decision["id"] == id || decision["decision"] == "accepted" {
                "execution"
            } else {
                "reference"
            };
            for task in rechecked {
                add_ref(decision, &task["taskId"], &task["taskDigest"], relation);
            }
            if let Some(frame) = after {
                for observed in rows(&frame["inspection"]["tasks"])
                    .iter()
                    .filter(|task| affected_ids.contains(&task["id"]))
                {
                    add_task_ref(decision, observed, relation);
                }
            }
        }
    }
    decisions
}

fn by_ref<'a>(observations: &[&'a Value], reference: &Value) -> Option<&'a Value> {
    observations.iter().copied().find(|frame| {
        frame["sequence"] == reference["sequence"]
            && frame["snapshot"]["stateDigest"] == reference["stateDigest"]
    })
}

fn project_decision(
    decisions: &mut Map<String, Value>,
    feedback: &Value,
    observations: &[&Value],
    href: impl Fn(&Value) -> String,
) {
    let feedback_id = string(&feedback["id"]);
    let alias = string(&feedback["requestId"]);
    let id = if decisions.contains_key(feedback_id) || !decisions.contains_key(alias) {
        feedback_id
    } else {
        alias
    };
    let decision = decisions.entry(id.to_owned()).or_insert_with(|| json!({}));
    decision["id"] = id.into();
    decision["text"] = feedback["text"].clone();
    let kind = feedback
        .get("kind")
        .filter(|kind| *kind == "plan-edit" || *kind == "plan-approval");
    copy(decision, "kind", kind);
    decision["delivery"] = feedback["delivery"]["status"].clone();
    decision["decision"] = feedback["decision"]["status"].clone();
    copy(decision, "reason", feedback["decision"].get("reason"));
    let mut evidence = rows(&decision["evidenceRefs"]).to_vec();
    for reference in rows(&feedback["decision"]["evidenceRefs"]) {
        if !evidence.contains(reference) {
            evidence.push(reference.clone());
        }
    }
    decision["evidenceRefs"] = json!(evidence);
    decision["execution"] = feedback["execution"]["status"].clone();
    copy(
        decision,
        "planVersion",
        feedback["execution"].get("planVersion"),
    );
    copy(
        decision,
        "resultRefs",
        feedback["execution"].get("resultRefs"),
    );
    add_task_ref(decision, &feedback["target"]["taskRef"], "target");
    add_task_ref(
        decision,
        &feedback["decision"]["sourceTaskRef"],
        "reference",
    );
    let execution_refs = rows(&feedback["execution"]["taskRefs"]);
    for reference in execution_refs {
        add_task_ref(decision, reference, "execution");
    }
    for reference in rows(&feedback["decision"]["evidenceRefs"]) {
        if let Some((task_id, version)) = string(reference)
            .strip_prefix("task:")
            .and_then(|value| value.rsplit_once('@'))
            .filter(|(task_id, version)| !task_id.is_empty() && !version.is_empty())
        {
            add_ref(decision, &json!(task_id), &json!(version), "reference");
        }
    }
    let ids = ref_ids(decision);
    if let Some(frame) = by_ref(observations, &feedback["target"]["observationRef"]) {
        decision["before"] = snapshot(frame, &ids, &href);
    }
    let result_checks = rows(&feedback["execution"]["resultRefs"])
        .iter()
        .filter_map(|item| string(item).strip_prefix("check:"))
        .collect::<Vec<_>>();
    let plan = string(&feedback["execution"]["planVersion"]);
    let result = observations.iter().copied().find(|frame| {
        (if plan.is_empty() {
            !result_checks.is_empty()
        } else {
            frame["inspection"]["planVersion"] == plan
        }) && execution_refs.iter().all(|reference| {
            rows(&frame["inspection"]["tasks"]).iter().any(|task| {
                task["id"] == reference["id"] && task["version"] == reference["version"]
            })
        }) && result_checks.iter().all(|id| {
            rows(&frame["checks"])
                .iter()
                .any(|check| check["id"] == *id)
        })
    });
    copy(
        decision,
        "after",
        result.map(|frame| snapshot(frame, &ids, &href)).as_ref(),
    );
}
