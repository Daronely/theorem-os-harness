//! Reconstruct retained catalog observations, including the consumer and proof that each use names.
use super::*;
use policy::s;
use std::collections::{HashMap, HashSet};
use theoremos_library::knowledge::{closed_goals, task_version};
use theoremos_solver::receipts::matches_problem;

struct Goal<'a> {
    target: &'a Value,
    task: Value,
    version: String,
    source: &'static str,
    proof: Option<&'a Value>,
}
fn originals_for<'a>(state: &'a Value, nodes: &'a [Value]) -> Vec<Goal<'a>> {
    let check = &state["check"];
    let problem = &state["problem"];
    let whole = check["passed"] == true && matches_problem(problem, check);
    let closures = closed_goals(state);
    rows(&problem["targets"])
        .iter()
        .enumerate()
        .map(|(index, target)| {
            let node = nodes.iter().find(|n| {
                n["task"]["kind"] == "goal"
                    && n["task"]["proofPath"] == target["proofPath"]
                    && n["task"]["theoremName"] == target["theoremName"]
            });
            let task = node.map_or_else(
                || {
                    let mut t = json!({
                        "id": format!("original_goal_{}",index+1),
                        "kind": "goal",
                        "objective": format!("Prove {}",s(&target["theoremName"])),
                        "revision": 0,
                        "dependsOn": [],
                    });
                    if let Some(m) = target.as_object() {
                        t.as_object_mut().unwrap().extend(m.clone());
                    }
                    t
                },
                |n| n["task"].clone(),
            );
            let (source, proof) = if whole {
                ("whole-original-check", Some(check))
            } else if let Some(proof) = node
                .filter(|_| closures.contains(s(&task["id"])))
                .and_then(|n| n.get("integratedCheck").or_else(|| n.get("proof")))
            {
                ("integrated-original-task", Some(proof))
            } else {
                ("not-recorded", None)
            };
            let version = task_version(&task);
            Goal {
                target,
                source,
                proof,
                version,
                task,
            }
        })
        .collect()
}
fn dedup<'a>(items: impl Iterator<Item = &'a Value>) -> Vec<&'a Value> {
    let mut found = HashSet::new();
    items.filter(|v| found.insert(canonical_json(v))).collect()
}
fn field<'a>(items: &[&'a Value], key: &str) -> Vec<&'a Value> {
    items.iter().flat_map(|v| rows(&v[key])).collect()
}
fn distinct(a: &[&Value]) -> usize {
    a.iter()
        .filter_map(|v| v.as_str())
        .collect::<HashSet<_>>()
        .len()
}
fn available(t: &Value, p: &Value) -> bool {
    let r = &p["references"];
    if p["passed"] != true {
        return false;
    }
    if !r.is_null()
        && r["scope"] != "statement"
        && r["sourceCommit"] == p["commit"]
        && r["root"]["name"] == t["theoremName"]
        && r["root"]["file"] == t["proofPath"]
    {
        return true;
    }
    let mut receipts = rows(&p["verification"]["results"]).iter().filter(|r| {
        r["theoremName"] == t["theoremName"]
            && r["proofPath"] == t["proofPath"]
            && r["targetCommit"] == p["commit"]
            && r["status"] == "kernel_verified"
    });
    receipts
        .next()
        .is_some_and(|r| r.get("declarationReferences").is_some())
        && receipts.next().is_none()
}
fn coverage<'a>(nodes: &'a [Value], goals: &'a [Goal]) -> (usize, usize) {
    let mut consumers = HashMap::new();
    for (task, proof) in nodes
        .iter()
        .filter_map(|n| {
            n.get("integratedCheck")
                .filter(|p| p["passed"] == true)
                .or_else(|| n.get("proof").filter(|p| p["passed"] == true))
                .map(|p| (&n["task"], p))
        })
        .chain(goals.iter().filter_map(|g| g.proof.map(|p| (&g.task, p))))
    {
        let id = canonical_json(&json!([
            task["id"],
            task_version(task),
            proof["commit"],
            proof["sourceDigest"]
        ]));
        consumers.insert(id, available(task, proof));
    }
    (consumers.len(), consumers.values().filter(|v| **v).count())
}
fn original_use<'a, 'b>(goals: &'a [Goal<'b>], u: &Value) -> Option<&'a Goal<'b>> {
    let c = &u["consumer"];
    goals
        .iter()
        .find(|g| g.task["id"] == c["taskId"] && c["taskDigest"] == g.version)
}
fn referenced_at_closure(goals: &[Goal], u: &Value) -> bool {
    let Some(g) = original_use(goals, u) else {
        return false;
    };
    let Some(p) = g.proof else {
        return false;
    };
    if u["status"] != "checked-reference"
        || u["checkedCommit"] != p["commit"]
        || u["checkedSourceDigest"] != p["sourceDigest"]
    {
        return false;
    }
    let refs = if g.source == "integrated-original-task" {
        &p["references"]["proof"]
    } else {
        let Some(r) = rows(&p["verification"]["results"]).iter().find(|r| {
            r["proofPath"] == g.target["proofPath"] && r["theoremName"] == g.target["theoremName"]
        }) else {
            return false;
        };
        &r["declarationReferences"]["proof"]
    };
    rows(refs).iter().any(|r| {
        !s(&r["name"]).is_empty()
            && !s(&r["file"]).is_empty()
            && r["name"] == u["declaration"]["name"]
            && r["file"] == u["declaration"]["file"]
    })
}
pub fn report(state: &Value, mode: &Value) -> Value {
    let catalog = &state["knowledgeDigest"];
    let ledger = &state["knowledgeRetrievals"];
    let all_retrievals = rows(&ledger["observations"]);
    let observed: Vec<_> = all_retrievals
        .iter()
        .filter(|r| r["catalogDigest"] == *catalog)
        .collect();
    let retrievals = dedup(observed.iter().copied());
    let included: Vec<_> = retrievals
        .iter()
        .copied()
        .filter(|r| r["included"] == true)
        .collect();
    let detailed: Vec<_> = retrievals
        .iter()
        .copied()
        .filter(|r| r.get("searchCandidateIds").is_some())
        .collect();
    let requests = field(&retrievals, "residualSearches");
    let residual_hits = field(&requests, "candidateIds");
    let returned = field(&detailed, "searchCandidateIds");
    let packet = field(&retrievals, "candidateIds");
    let exposed = field(&included, "candidateIds");
    let nodes = rows(&state["cooperation"]["tasks"]);
    let goals = originals_for(state, nodes);
    let authored: Vec<_> = rows(&state["knowledgeUses"])
        .iter()
        .map(|u| obj_without(u, &["workerId", "commit"]))
        .collect();
    let all_uses: Vec<_> = authored
        .iter()
        .chain(
            rows(&state["cooperation"]["deliveries"])
                .iter()
                .flat_map(|d| rows(&d["knowledgeUses"])),
        )
        .collect();
    let kept: Vec<_> = all_uses
        .iter()
        .copied()
        .filter(|u| u["catalogDigest"] == *catalog)
        .collect();
    let uses = dedup(kept.iter().copied());
    let uses_where = |f: &dyn Fn(&Value) -> bool| uses.iter().filter(|u| f(u)).count();
    let linked = uses_where(&|u| {
        included.iter().any(|r| {
            if !rows(&r["candidateIds"]).contains(&u["id"]) {
                return false;
            }
            let c = &r["consumer"];
            let k = &u["consumer"];
            if c.get("taskId").is_some() || c.get("taskDigest").is_some() {
                return c.get("taskId") == k.get("taskId")
                    && c.get("taskDigest") == k.get("taskDigest");
            }
            original_use(&goals, u).is_some_and(|g| {
                g.target["theoremName"] == c["theoremName"]
                    && g.target["proofPath"] == c["proofPath"]
            })
        })
    });
    let current = uses_where(&|u| {
        nodes.iter().any(|n| {
            n["task"]["id"] == u["consumer"]["taskId"]
                && task_version(&n["task"]) == u["consumer"]["taskDigest"]
        }) || original_use(&goals, u).is_some()
    });
    let applications: Vec<_> = uses.iter().filter_map(|u| u.get("application")).collect();
    let checks: Vec<_> = applications.iter().filter_map(|a| a.get("check")).collect();
    let curr = checks
        .iter()
        .filter(|c| c["environmentDigest"] == state["environmentDigest"])
        .count();
    let checked = |u: &Value| u["status"] == "checked-reference";
    let (consumers, with_refs) = coverage(nodes, &goals);
    let coverage = json!({
        "retrievalLedger": if ledger.is_null(){"not-recorded"}else{"recorded"},
        "droppedRetrievalObservations": ledger.get("dropped").cloned().unwrap_or(0.into()),
        "useHistory": "retained-records-only; earlier-drops-not-counted",
        "contextSelectionLink": "same-catalog-candidate-and-consumer; ordering-and-causality-not-assessed",
        "rawSearchHits": if detailed.is_empty(){"not-recorded"}else if detailed.len()<retrievals.len(){"partially-recorded"}else{"recorded"},
        "searchHitScope": "returned-hit-unions-per-observation-before-packet-limits; search-api-limits-still-apply",
        "residualReaderOmissions": "retained-omission-records-only; earlier-reader-drops-not-counted",
        "applicationScope": "recorded-elaboration; current-source-bytes-not-rechecked",
        "checkedReferenceConsumers": consumers,
        "consumersWithReferenceCoverage": with_refs,
        "consumersWithoutReferenceCoverage": consumers-with_refs,
        "referenceCoverage": if with_refs==0{"unknown"}else if with_refs==consumers{"available"}else{"partial"},
        "referenceScope": "available-checked-project-declaration-references; exact-catalog-name-and-file",
        "missingEvidence": "absence-from-retained-records-does-not-establish-non-use",
        "catalogMismatchRetrievals": all_retrievals.len()-observed.len(),
        "catalogMismatchUses": all_uses.len()-kept.len(),
    });
    let retrieval = json!({
        "observations": retrievals.len(),
        "duplicateObservations": observed.len()-retrievals.len(),
        "residualRequests": requests.len(),
        "searchedResidualRequests": requests.iter().filter(|r|r["searched"]==true).count(),
        "omittedResidualRequests": requests.iter().filter(|r|r["searched"]!=true).count(),
        "recordedOmittedResidualDiagnosticsAtReader": field(&retrievals,"residualOmissions").iter().filter_map(|r|r["count"].as_f64()).sum::<f64>(),
        "returnedResidualHitOccurrences": residual_hits.len(),
        "distinctReturnedResidualCandidates": distinct(&residual_hits),
        "observationsWithRawHitDetails": detailed.len(),
        "observationsWithoutRawHitDetails": retrievals.len()-detailed.len(),
        "returnedCandidateOccurrences": (!detailed.is_empty()).then_some(returned.len()),
        "distinctReturnedCandidates": (!detailed.is_empty()).then(||distinct(&returned)),
        "packetCandidateOccurrences": packet.len(),
        "distinctPacketCandidates": distinct(&packet),
    });
    let context = json!({
        "includedSections": included.len(),
        "omittedSections": retrievals.len()-included.len(),
        "includedCandidateExposures": exposed.len(),
        "distinctIncludedCandidates": distinct(&exposed),
    });
    let selection = json!({
        "recordedUses": uses.len(),
        "distinctCandidates": uses.iter().filter_map(|u|u["id"].as_str()).filter(|s|!s.is_empty()).collect::<HashSet<_>>().len(),
        "duplicateRecords": kept.len()-uses.len(),
        "reportedAttempts": uses_where(&|u|u["status"]=="reported-attempt"),
        "modelReportedUses": uses_where(&|u|u["attribution"]=="model-reported-origin"),
        "hostDiscoveredReferences": uses_where(&|u|u["attribution"]=="host-observed-reference"),
        "exactCatalogReferences": uses_where(&|u|checked(u)&&u["catalogDeclarationMatch"]==true),
        "modelReportedAdaptationReferences": uses_where(&|u|checked(u)&&u["catalogDeclarationMatch"]==false),
        "referencesWithoutCatalogMatchObservation": uses_where(&|u|checked(u)&&u.get("catalogDeclarationMatch").is_none()),
        "checkedReferences": uses_where(&checked),
        "withRetainedIncludedContext": linked,
        "withoutRetainedIncludedContext": uses.len()-linked,
        "currentConsumerContracts": current,
        "historicalOrMissingConsumerContracts": uses.len()-current,
    });
    let application = json!({
        "reports": applications.len(),
        "checks": checks.len(),
        "reportsWithoutCheck": applications.len()-checks.len(),
        "elaborated": checks.iter().filter(|c|c["status"]=="elaborated").count(),
        "elaboratedUsingSelectedDeclaration": checks.iter().filter(|c|c["status"]=="elaborated"&&c["selectedDeclarationUsed"]==true).count(),
        "failed": checks.iter().filter(|c|c["status"]=="failed").count(),
        "unavailable": checks.iter().filter(|c|c["status"]=="unavailable").count(),
        "reused": checks.iter().filter(|c|c["reused"]==true).count(),
        "matchingRecordedEnvironment": curr,
        "otherRecordedEnvironment": checks.len()-curr,
    });
    let closure = json!({
        "originalGoals": goals.len(),
        "recordedClosedOriginalGoals": goals.iter().filter(|g|g.proof.is_some()).count(),
        "usesWithClosedOriginalConsumer": uses_where(&|u|original_use(&goals,u).is_some_and(|g|g.proof.is_some())),
        "checkedReferencesAtClosedOriginalReceipt": uses_where(&|u|referenced_at_closure(&goals,u)),
        "goals": goals.iter().map(|g|json!({"theoremName":g.target["theoremName"],"proofPath":g.target["proofPath"],"taskId":g.task["id"],"taskDigest":g.version,"closed":g.proof.is_some(),"source":g.source})).collect::<Vec<_>>(),
    });
    json!({
        "schema": "theorem-os.knowledge-funnel.v1",
        "evidence": "recorded-not-replayed",
        "attribution": "observed-not-causal",
        "acceptance": "not-assessed",
        "scope": "retained-observations",
        "mode": mode.as_str().unwrap_or("unspecified"),
        "catalogDigest": catalog,
        "coverage": coverage,
        "retrieval": retrieval,
        "context": context,
        "selection": selection,
        "application": application,
        "consumerClosure": closure,
    })
}
