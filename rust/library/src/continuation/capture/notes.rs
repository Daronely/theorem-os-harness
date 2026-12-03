use super::*;
use std::os::unix::fs::MetadataExt;

fn keys(v: &Value, expected: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == expected.len() && expected.iter().all(|k| o.contains_key(*k)))
}
fn read(directory: &Path, r: &Value, state: &Value) -> Result<Option<(String, Value)>, String> {
    let id = s(&r["id"]);
    let file = directory.join(format!("{id}.json"));
    if !keys(r, &["id", "agentId", "taskId", "commit", "path"])
        || !super::super::digest_string(id)
        || file.to_str() != r["path"].as_str()
    {
        return Err("math_agent_team_research_reference_changed".into());
    }
    io::canonical(&file)?;
    let invalid = "math_agent_team_research_artifact_invalid";
    let raw: Value = serde_json::from_str(&io::text(&file, usize::MAX)?).map_err(|_| invalid)?;
    let notes = &raw["notes"];
    if !keys(
        &raw,
        &[
            "schema",
            "id",
            "runId",
            "environmentDigest",
            "problemReceiptDigest",
            "agentId",
            "taskId",
            "commit",
            "summary",
            "status",
            "advisory",
            "originalProblemAcceptance",
            "notes",
        ],
    ) || raw["schema"] != "theorem-os.agent-team-research-artifact.v1"
        || raw["advisory"] != true
        || raw["originalProblemAcceptance"] != "not-assessed"
        || !matches!(s(&raw["commit"]).len(), 40 | 64)
        || !super::super::lower_hex(s(&raw["commit"]))
        || !agent_id(s(&raw["agentId"]))
        || s(&raw["taskId"]).is_empty()
        || s(&raw["runId"]).is_empty()
        || !raw["summary"].is_string()
        || !["id", "environmentDigest", "problemReceiptDigest"]
            .iter()
            .all(|k| super::super::digest_string(s(&raw[k])))
        || !matches!(
            raw["status"].as_str(),
            Some("completed" | "interrupted" | "failed" | "cancelled" | "paused")
        )
        || !notes.is_null()
            && (!keys(notes, &["file", "sha256", "bytes", "text"])
                || notes["file"] != "RESEARCH.md"
                || !notes["text"].is_string()
                || !super::super::digest_string(s(&notes["sha256"]))
                || notes["bytes"].as_u64().is_none())
    {
        return Err(invalid.into());
    }
    if raw.get("runId") != state.get("runId")
        || raw.get("environmentDigest") != state.get("environmentDigest")
        || raw["problemReceiptDigest"] != state["problem"]["receiptDigest"]
    {
        return Err("math_agent_team_research_identity_changed".into());
    }
    let mut identity = raw.clone();
    identity.as_object_mut().unwrap().shift_remove("id");
    if digest(&identity) != raw["id"]
        || !notes.is_null()
            && (sha(s(&notes["text"])) != notes["sha256"]
                || notes["bytes"].as_u64() != Some(s(&notes["text"]).len() as u64))
    {
        return Err("math_agent_team_research_artifact_changed".into());
    }
    if !["id", "agentId", "taskId", "commit"]
        .iter()
        .all(|k| raw.get(k) == r.get(k))
    {
        return Err("math_agent_team_research_reference_changed".into());
    }
    if fs::symlink_metadata(file)
        .map_err(|e| e.to_string())?
        .mode()
        & 0o777
        != 0o400
    {
        return Err("math_agent_team_research_artifact_not_frozen".into());
    }
    let text = s(&notes["text"]);
    if text
        .trim_matches(theoremos_lean::declarations::whitespace)
        .is_empty()
    {
        return Ok(None);
    }
    let mut origin = pick(&raw, &["agentId", "taskId", "commit", "status"]);
    origin["artifactId"] = id.into();
    Ok(Some((text.to_owned(), origin)))
}
pub(super) fn collect(
    docs: &mut Vec<Value>,
    dir: &Path,
    file: &Path,
    state: &Value,
) -> Result<(), String> {
    if state["agentTeam"]["transport"] != "native-agent-control" {
        return Ok(());
    }
    let mut groups = serde_json::Map::new();
    for r in rows(&state["agentTeam"]["researchArtifacts"]) {
        if let Some((text, origin)) = read(&dir.join("agent-team/research"), r, state)? {
            let group = groups
                .entry(sha(&text))
                .or_insert_with(|| json!({"text":text,"origins":{}}));
            let id = s(&origin["artifactId"]).to_owned();
            group["origins"][id] = origin;
        }
    }
    for (sha, group) in groups {
        let origins: Vec<_> = group["origins"].as_object().unwrap().values().collect();
        let mut provenance =
            json!({"source":file,"runId":state["runId"],"evidence":"recorded-not-replayed"});
        if origins.iter().all(|o| o["commit"] == origins[0]["commit"]) {
            provenance["commit"] = origins[0]["commit"].clone()
        }
        let header = canonical_json(
            &json!({"schema":"theorem-os.continuation-member-notes.v1","sourceRunId":state["runId"],"problemReceiptDigest":state["problem"]["receiptDigest"],"environmentDigest":state["environmentDigest"],"advisory":true,"originalProblemAcceptance":"not-assessed","file":"RESEARCH.md","sha256":sha,"origins":origins}),
        );
        docs.push(doc(
            format!("member-notes-{}", docs.len() + 1),
            "research-notes",
            format!("{header}\n{}", s(&group["text"])),
            &provenance,
        ));
    }
    Ok(())
}
