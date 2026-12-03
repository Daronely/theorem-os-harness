//! Recover public advisory findings separately from checked declarations.
use super::{
    admission::{advisory, group},
    *,
};
use crate::knowledge::archive::COLLATOR;
use theoremos_lean::configuration::canonical_json;

fn public(task: &Value, state: &Value) -> bool {
    task["sharing"] == "problem"
        || task.get("sharing").is_none() && arr(&state["cooperation"]["groups"]).len() <= 1
}
fn contract(task: &Value, state: &Value) -> Result<Value> {
    let (kind, statement) = if advisory(task) {
        ("research-objective", &task["objective"])
    } else if task["kind"] == "lemma"
        && task["type"]
            .as_str()
            .is_some_and(|s| !crate::trim(s).is_empty())
    {
        ("closed-task-type", &task["type"])
    } else if task["kind"] == "goal" {
        let name = task["theoremName"].as_str().unwrap_or("");
        let headers =
            arr(&state["problem"]["declarations"][task["proofPath"].as_str().unwrap_or("")]);
        let mut found: Vec<_> = headers.iter().filter(|h| h["name"] == name).collect();
        if found.is_empty() {
            found = headers
                .iter()
                .filter(|h| {
                    h["name"].as_str().and_then(|n| n.rsplit('.').next()) == name.rsplit('.').next()
                })
                .collect();
        }
        if found.len() != 1 {
            return Err(error("finding_contract_missing"));
        }
        ("source-header", &found[0]["header"])
    } else {
        return Err(error("finding_contract_missing"));
    };
    Ok(
        json!({"kind":task["kind"],"statementKind":kind,"statement":statement,"premises":arr(&task["premises"])}),
    )
}
struct FindingRun<'a> {
    reader: &'a Reader,
    state: &'a Value,
    records: Vec<&'a Value>,
    file: &'a Path,
    digest: &'a str,
}
impl FindingRun<'_> {
    fn collect(
        &self,
        node: &Value,
        delivery: &Value,
        finding: &str,
        builder: &mut Builder,
    ) -> Result<()> {
        let task = &node["task"];
        let state = self.state;
        let records = &self.records;
        if !public(task, state) {
            return Err(error("finding_private"));
        }
        let version = task_version(task);
        if advisory(task) && node.get("status").is_some_and(|s| s != "completed")
            || delivery["kind"] != "research"
            || !matches!(
                delivery["status"].as_str(),
                Some("advisory" | "conditional")
            )
            || delivery["taskId"] != task["id"]
            || delivery["taskDigest"] != version
            || !oid(&delivery["commit"])
            || delivery["findingDigest"] != hash(finding)
        {
            return Err(error("finding_delivery_mismatch"));
        }
        let value: Value = serde_json::from_str(finding).map_err(|_| error("finding_invalid"))?;
        if value["taskId"] != task["id"]
            || !matches!(
                value["conclusion"].as_str(),
                Some("supporting" | "refuted" | "inconclusive")
            )
            || value["summary"]
                .as_str()
                .is_none_or(|s| crate::trim(s).is_empty())
        {
            return Err(error("finding_invalid"));
        }
        let problem = &state["problem"];
        let gap = &delivery["mathematicalGap"];
        let gap_scope = &delivery["mathematicalGapScope"];
        let record = &delivery["researchRecord"];
        if truthy(record)
            && (record["taskId"] != task["id"]
                || record["taskDigest"] != version
                || record["commit"] != delivery["commit"]
                || record["findingDigest"] != delivery["findingDigest"]
                || record["basis"]["problemReceiptDigest"] != problem["receiptDigest"]
                || truthy(gap_scope)
                    && record["basis"]["environmentDigest"] != gap_scope["environmentDigest"])
        {
            return Err(error("finding_record_mismatch"));
        }
        let environment = gap_scope
            .get("environmentDigest")
            .or_else(|| record["basis"].get("environmentDigest"))
            .unwrap_or(&state["environmentDigest"]);
        if truthy(gap) || truthy(gap_scope) || value.get("mathematicalGap").is_some() {
            let consumer = &gap_scope["consumer"];
            if !truthy(gap)
                || !truthy(gap_scope)
                || value["mathematicalGap"] != *gap
                || gap_scope["problemReceiptDigest"] != problem["receiptDigest"]
                || gap_scope["source"]["id"] != task["id"]
                || task_version(&gap_scope["source"]) != version
                || consumer["kind"] != "goal"
                || gap["consumer"]["taskId"] != consumer["id"]
                || gap["consumer"]["taskDigest"] != task_version(consumer)
                || !records.iter().any(|r| {
                    r["task"]["id"] == consumer["id"]
                        && task_version(&r["task"]) == gap["consumer"]["taskDigest"]
                })
            {
                return Err(error("finding_gap_scope_invalid"));
            }
            if !public(consumer, state)
                || arr(&state["cooperation"]["tasks"])
                    .iter()
                    .any(|r| r["task"]["id"] == consumer["id"] && !public(&r["task"], state))
            {
                return Err(error("finding_private"));
            }
        }
        let mut dependencies = Vec::new();
        for input in arr(&delivery["dependencies"]) {
            let found = records
                .iter()
                .map(|r| &r["task"])
                .find(|t| t["id"] == input["taskId"] && task_version(t) == input["taskDigest"])
                .ok_or_else(|| error("finding_dependency_missing"))?;
            if !public(found, state) {
                return Err(error("finding_private"));
            }
            dependencies.push(found);
        }
        let roots = super::roots(state);
        let notes = self.reader.committed_files(
            &roots,
            delivery["commit"].as_str().unwrap(),
            "",
            &["RESEARCH.md"],
        )?;
        let notes = notes["RESEARCH.md"].as_str().unwrap();
        // Admission sees the historical versions named by the immutable dependency and consumer references.
        let mut nodes: Vec<_> = dependencies
            .iter()
            .map(|task| json!({"task":task,"status":"completed","attempts":0}))
            .collect();
        if truthy(gap_scope) {
            nodes.push(json!({"task":gap_scope["consumer"],"status":"completed","attempts":0}));
        }
        let admission_nodes: Vec<_> = records
            .iter()
            .copied()
            .chain(nodes.iter())
            .chain([node])
            .collect();
        if !super::admission::same(notes, &value, task, &admission_nodes, state) {
            return Err(error("finding_source_mismatch"));
        }
        let blockers: Vec<_> = arr(&state["cooperation"]["blockers"])
            .iter()
            .filter(|b| b["taskId"] == task["id"] && b["taskDigest"] == delivery["taskDigest"])
            .collect();
        let mut reconsider = Vec::new();
        let mut seen = HashSet::new();
        for condition in blockers.iter().flat_map(|b| arr(&b["reopenOn"])) {
            let reason = match condition["kind"].as_str() {
                Some("contract-changed") => {
                    "The challenged mathematical contract changes.".to_owned()
                }
                Some("environment-changed") => "The pinned Lean environment changes.".to_owned(),
                _ => {
                    if let Some(dep) = dependencies.iter().find(|t| t["id"] == condition["taskId"])
                    {
                        format!(
                            "Fresh evidence for the dependency: {}",
                            contract(dep, state)?["statement"].as_str().unwrap_or("")
                        )
                    } else {
                        "New checked evidence for a recorded dependency is available.".to_owned()
                    }
                }
            };
            if seen.insert(reason.clone()) {
                reconsider.push(reason);
            }
        }
        for when in arr(&gap["reconsiderWhen"]).iter().filter_map(Value::as_str) {
            if seen.insert(when.into()) {
                reconsider.push(when.into());
            }
        }
        let mut contracts = dependencies
            .into_iter()
            .map(|t| contract(t, state))
            .collect::<Result<Vec<_>>>()?;
        contracts.sort_by(|a, b| COLLATOR.compare(&canonical_json(a), &canonical_json(b)));
        let mut scope = json!({"problemId":problem["contract"]["problemId"],"problemReceiptDigest":problem["receiptDigest"],"environmentDigest":environment,"source":contract(task,state)?,"dependencies":contracts});
        if truthy(gap_scope) {
            scope["originalConsumer"] = contract(&gap_scope["consumer"], state)?;
        }
        let mut finding = json!({"evidence":"recorded-advisory-not-replayed","acceptance":"not-assessed","conclusion":value["conclusion"],"summary":value["summary"],
            "finding":finding,"notes":notes,"scope":scope,"evidenceRefs":delivery["evidenceRefs"],
            "obstructions":blockers.iter().map(|b|json!({"mechanism":b["mechanism"],"scope":b["scope"],"evidenceRefs":b["evidenceRefs"]})).collect::<Vec<_>>(),
            "remainingObligations":delivery["remainingObligations"],"reconsiderWhen":reconsider});
        if truthy(gap) {
            finding["mathematicalGap"] = gap.clone();
        }
        let origin = json!({"source":self.file,"sourceDigest":self.digest,"runId":state["runId"],"taskId":task["id"],"taskDigest":version,
            "groupId":group(task),"deliveryId":delivery["id"],"sourceCommit":delivery["commit"],"findingDigest":delivery["findingDigest"],"notesDigest":hash(notes)});
        builder.finding(finding, origin)
    }
}
pub(super) fn import(
    reader: &Reader,
    state: &Value,
    file: &Path,
    digest: &str,
    builder: &mut Builder,
) {
    let cooperation = &state["cooperation"];
    let records = arr(&cooperation["tasks"])
        .iter()
        .chain(arr(&cooperation["history"]))
        .collect();
    let run = FindingRun {
        reader,
        state,
        records,
        file,
        digest,
    };
    let deliveries = arr(&cooperation["deliveries"]);
    let skip = |builder: &mut Builder, name: &Value, reason: String| {
        builder
            .skipped
            .push(json!({"source":file,"name":name,"reason":reason}))
    };
    for record in &run.records {
        let task = &record["task"];
        let Some(finding) = record["finding"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        if !advisory(task) {
            continue;
        }
        let version = task_version(task);
        let digest = hash(finding);
        let picked = deliveries.iter().rev().find(|d| {
            d["kind"] == "research"
                && d["taskId"] == task["id"]
                && d["taskDigest"] == version
                && d["findingDigest"] == digest
        });
        let result = picked
            .ok_or_else(|| error("finding_delivery_missing"))
            .and_then(|d| run.collect(record, d, finding, builder));
        if let Err(reason) = result {
            skip(builder, &task["id"], reason);
        }
    }
    for d in deliveries.iter().filter(|d| d["kind"] == "research") {
        let record = run.records.iter().copied().find(|r| {
            r["task"]["id"] == d["taskId"] && task_version(&r["task"]) == d["taskDigest"]
        });
        if record.is_some_and(|r| !matches!(r["task"]["kind"].as_str(), Some("lemma" | "goal")))
            || record.is_none() && d.get("finding").is_none()
        {
            continue;
        }
        let result = record
            .ok_or_else(|| error("finding_task_missing"))
            .and_then(|node| {
                let finding = d["finding"]
                    .as_str()
                    .filter(|s| hash(s) == d["findingDigest"])
                    .ok_or_else(|| error("finding_delivery_mismatch"))?;
                run.collect(node, d, finding, builder)
            });
        if let Err(reason) = result {
            skip(builder, &d["taskId"], reason);
        }
    }
}
