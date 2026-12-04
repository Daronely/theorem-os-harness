use super::*;
use theoremos_solver::projection::assignment::task_version;

pub(super) fn collect(
    source: &Source<'_>,
    file: &Path,
    provenance: &Value,
    documents: &mut Vec<Value>,
) -> Result<(), String> {
    let state = source.state;
    let archive = &state["cooperation"];
    let mut origin = pick(state, &["runId", "environmentDigest"]);
    origin["stateFile"] = json!(file);
    origin["problemReceiptDigest"] = state["problem"]["receiptDigest"].clone();
    origin["sourcePolicyDigest"] = seed::source_policy(&state["problem"]).into();
    for (i, (id, snapshot)) in archive["researchDrafts"]
        .as_object()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let node = rows(&archive["tasks"])
            .iter()
            .find(|n| n["task"]["id"] == *id)
            .unwrap_or(&Value::Null);
        let now = !node.is_null() && task_version(&node["task"]) == snapshot["taskDigest"];
        let task = if now {
            node.get("task")
        } else {
            rows(&archive["history"])
                .iter()
                .find(|n| {
                    n["task"]["id"] == *id && task_version(&n["task"]) == snapshot["taskDigest"]
                })
                .and_then(|n| n.get("task"))
        };
        let a = &node["assignment"];
        let cp = &archive["researchCheckpoints"][id];
        let t = &node["task"];
        let artifact = &snapshot["artifacts"];
        let paused = matches!(t["kind"].as_str(), Some("research" | "sketch"))
            && t.get("reviewScope").is_none()
            && t["id"] != "independent_candidate_review"
            && node.get("capacityExploration").is_none()
            && node.get("nextCheckId").is_none()
            && cp["paused"] == true
            && cp["taskDigest"] == task_version(t)
            && node["status"] == "blocked"
            && s(&node["feedback"]).starts_with("math_research_checkpoint_unchanged")
            && cp.get("outputDigest") == snapshot.get("outputDigest");
        let commit = s(&snapshot["commit"]);
        let sources = source.sources(commit)?;
        let notes_blob = source.notes_blob(commit)?;
        let hashes: Vec<_> = rows(&state["problem"]["ownedFiles"])
            .iter()
            .map(|file| json!([file, sha(s(&sources[s(file)]))]))
            .collect();
        let output = digest(&json!({"sourceDigest":digest(&json!(hashes)),"notesBlob":notes_blob}));
        let current = now
            && (matches!(node["status"].as_str(), Some("pending" | "running")) || paused)
            && [
                "taskDigest",
                "workerId",
                "assignmentId",
                "seedCommit",
                "canonicalCommit",
            ]
            .iter()
            .all(|k| a.get(k) == snapshot.get(k))
            && snapshot["outputDigest"] == output
            && artifact["problemReceiptDigest"] == state["problem"]["receiptDigest"]
            && artifact["taskId"] == *id
            && ["taskDigest", "seedCommit", "commit"]
                .iter()
                .all(|k| artifact.get(k) == snapshot.get(k));
        let mut row = pick(
            snapshot,
            &[
                "taskDigest",
                "workerId",
                "assignmentId",
                "seedCommit",
                "canonicalCommit",
                "commit",
                "outputDigest",
                "handoffNotesDigest",
                "feasibilityInputDigest",
                "suspended",
            ],
        );
        row["taskId"] = id.clone().into();
        if let Some(t) = task {
            row["task"] = t.clone()
        }
        if !current {
            row["archived"] = true.into()
        }
        row["sources"] = sources;
        row["notes"] = if notes_blob.is_empty() {
            Value::Null
        } else {
            source.read(commit, "RESEARCH.md")?.into()
        };
        row["source"] = origin.clone();
        let mut p = provenance.clone();
        p["commit"] = commit.into();
        documents.push(doc(
            format!("seed-task-draft-{}", i + 1),
            "proof-source",
            canonical_json(&row),
            &p,
        ));
    }
    Ok(())
}
