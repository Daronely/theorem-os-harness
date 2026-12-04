//! Attribute each exact delivered declaration version to its observed adoption and target receipts.
use super::*;
use serde_json::Value;
use theoremos_lean::configuration::canonical_json;

fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| Some((k.to_string(), v.get(*k)?.clone())))
            .collect(),
    )
}
fn final_commit<'a>(state: &Value, evaluation: &'a Value) -> Option<&'a str> {
    let check = &evaluation["verification"];
    (evaluation["status"] == "passed"
        && check["passed"] == true
        && check.get("commit") == state["check"].get("commit")
        && check.get("sourceDigest") == state["check"].get("sourceDigest")
        && check["verification"]["status"] == "kernel_verified"
        && check["verification"].get("targetCommit") == check.get("commit"))
    .then(|| check["commit"].as_str())
    .flatten()
}
fn advisory_mail(team: &Value) -> Vec<Value> {
    let workers = arr(&team["workers"]);
    let path = |actor: &Value| {
        if actor == "lead" {
            Value::from("/root")
        } else {
            workers
                .iter()
                .find(|w| w["id"] == *actor)
                .map(|w| w["native"]["agentPath"].clone())
                .unwrap_or(Value::Null)
        }
    };
    let notices: HashSet<_> = arr(&team["events"])
        .iter()
        .map(|e| {
            json!([
                path(&e["from"]),
                path(&e["to"]),
                format!(
                    "Mathematical host update (advisory):\n{}",
                    canonical_json(e)
                )
            ])
            .to_string()
        })
        .collect();
    arr(&team["nativeControl"]["mailbox"])
        .iter()
        .filter_map(|mail| {
            let msg = &mail["message"];
            if !workers
                .iter()
                .any(|w| w["native"].get("agentPath") == mail.get("author"))
                || !msg.is_object()
                || notices
                    .contains(&json!([mail["author"], mail["recipient"], msg["text"]]).to_string())
            {
                return None;
            }
            let mut row = pick(mail, &["id", "status"]);
            row["from"] = mail["author"].clone();
            row["to"] = mail["recipient"].clone();
            row["encoding"] = msg["kind"].as_str().unwrap_or("undefined").into();
            if msg["text"].is_string() {
                row["text"] = msg["text"].clone()
            }
            Some(row)
        })
        .collect()
}
struct SourceVersions<'a> {
    reader: &'a Reader,
    workspace: &'a str,
    project: &'a str,
    sources: HashMap<(String, String), String>,
}
impl SourceVersions<'_> {
    fn version(
        &mut self,
        commit: &str,
        file: &str,
        name: &str,
    ) -> Result<Option<(String, String)>> {
        let key = (commit.to_owned(), file.to_owned());
        if !self.sources.contains_key(&key) {
            let path = Path::new(self.project).join(file);
            let bytes = self.reader.git.block_on(theoremos_solver::git::run(
                self.workspace,
                &["show".into(), format!("{commit}:{}", path.display())],
                &self.reader.env,
                &[],
                16 << 20,
                Duration::from_secs(30),
            ));
            if bytes.error.is_some() || !bytes.status.is_some_and(|s| s.success()) {
                return Err(error("source_unavailable"));
            }
            self.sources.insert(
                key.clone(),
                String::from_utf8_lossy(&bytes.stdout).into_owned(),
            );
        }
        let source = &self.sources[&key];
        let locations = Locations::new(source);
        let Ok(loc) = locations.find(name) else {
            return Ok(None);
        };
        if loc.qualified_name != name {
            return Ok(None);
        }
        let leaf = loc.name.rsplit('.').next();
        let key = if locations
            .entries
            .iter()
            .filter(|r| r.name.rsplit('.').next() == leaf)
            .count()
            > 1
        {
            &loc.qualified_name
        } else {
            &loc.name
        };
        let start = source[..loc.start].rfind('\n').map_or(0, |i| i + 1);
        let body = source[start..loc.end]
            .trim_end_matches(theoremos_lean::declarations::whitespace)
            .to_owned()
            + "\n";
        Ok(Some((hash(&body), key.clone())))
    }
}
fn report_rows(
    state: &Value,
    commit: Option<&str>,
    evaluation: &Value,
    reader: &Reader,
) -> (Vec<Value>, Vec<Value>) {
    let team = &state["agentTeam"];
    let mut store = Deliveries {
        state,
        root: Path::new(state["worktree"].as_str().unwrap_or(""))
            .parent()
            .unwrap_or(Path::new("."))
            .join("agent-team/proofs"),
        saved: HashMap::new(),
    };
    let mut versions = SourceVersions {
        reader,
        workspace: state["problem"]["workspace"].as_str().unwrap_or(""),
        project: state["problem"]["projectRelative"].as_str().unwrap_or(""),
        sources: HashMap::new(),
    };
    let mut records = vec![];
    let mut unresolved = vec![];
    let mut unavailable = vec![];
    for r in arr(&team["deliveries"]) {
        let Ok(d) = store.get(r["id"].as_str().unwrap_or("")) else {
            unavailable.push(r["id"].clone());
            continue;
        };
        for target in arr(&d["declarations"]) {
            let file = target["file"].as_str().unwrap_or("");
            let name = target["name"]
                .as_str()
                .unwrap_or("")
                .trim_start_matches("_root_.");
            let mut row = json!({
                "deliveryId": r["id"],
                "agentId": r["agentId"],
                "taskId": r["taskId"],
                "sourceCommit": d["commit"],
                "file": file,
                "name": name,
                "adoptionIds": [],
                "forwardedFrom": [],
                "targets": [],
            });
            if let Some(v) = d["provenance"].get("objectiveRevision") {
                row["objectiveRevision"] = v.clone()
            }
            if let Some(v) = target.get("kind") {
                row["kind"] = v.clone()
            }
            let reason = if let Some(c) = change(&d, file, name) {
                row["forwardedFrom"] = store
                    .origins(reader, &d, file, name)
                    .into_iter()
                    .map(|o| o["deliveryId"].clone())
                    .collect();
                let digest = hash(c["after"].as_str().unwrap_or(""));
                row["declarationDigest"] = digest.clone().into();
                match commit {
                    None => Some("no-accepted-final-receipt"),
                    Some(commit) => match versions.version(commit, file, name) {
                        Ok(Some((v, k))) if v == digest && c["name"] == k => None,
                        Ok(_) => Some("final-source-version-differs"),
                        Err(_) => Some("source-unavailable"),
                    },
                }
            } else {
                Some("no-unique-changed-declaration")
            };
            records.push(row);
            unresolved.push(reason);
        }
    }
    for i in 0..records.len() {
        let row = &records[i];
        let file = row["file"].as_str().unwrap();
        let name = row["name"].as_str().unwrap();
        let mut destinations = vec![row["deliveryId"].clone()];
        let mut index = 0;
        while index < destinations.len() {
            let id = destinations[index].clone();
            index += 1;
            for r in &records {
                if r["file"] == file
                    && r["name"] == name
                    && r.get("declarationDigest") == row.get("declarationDigest")
                    && arr(&r["forwardedFrom"]).contains(&id)
                    && !destinations.contains(&r["deliveryId"])
                {
                    destinations.push(r["deliveryId"].clone())
                }
            }
        }
        let mut adoptions = vec![];
        if let (Some(commit), Some(digest)) = (commit, row["declarationDigest"].as_str()) {
            for a in arr(&team["adoptions"]).iter().filter(|a| {
                a["status"] == "completed"
                    && a["targetId"] == "lead"
                    && destinations.contains(&a["deliveryId"])
            }) {
                let (Some(before), Some(after)) =
                    (a["expectedCommit"].as_str(), a["commit"].as_str())
                else {
                    continue;
                };
                if before == after || before.is_empty() || after.is_empty() {
                    continue;
                }
                if reader
                    .command(
                        versions.workspace,
                        vec![
                            "merge-base".into(),
                            "--is-ancestor".into(),
                            after.into(),
                            commit.into(),
                        ],
                    )
                    .is_ok()
                    && versions
                        .version(after, file, name)
                        .is_ok_and(|v| v.is_some_and(|(v, _)| v == digest))
                    && versions
                        .version(before, file, name)
                        .is_ok_and(|v| v.is_none_or(|(v, _)| v != digest))
                {
                    adoptions.push(a["id"].clone())
                }
            }
        }
        let mut targets = vec![];
        for t in arr(&state["problem"]["targets"]) {
            let mut obs =
                json!({"file":t["proofPath"],"name":t["theoremName"],"relation":"unknown"});
            let receipt = commit.and_then(|commit| {
                arr(&evaluation["verification"]["verification"]["results"])
                    .iter()
                    .find(|r| {
                        r["status"] == "kernel_verified"
                            && r["targetCommit"] == commit
                            && r.get("proofPath") == t.get("proofPath")
                            && r.get("theoremName") == t.get("theoremName")
                            && r.get("sourceDeclarationHash") == t.get("declarationHash")
                    })
            });
            if let Some(r) = receipt.and_then(|r| r.get("receiptId")) {
                obs["receiptId"] = r.clone()
            }
            if let Some(reason) = unresolved[i].or_else(|| {
                if adoptions.is_empty() {
                    Some("no-observed-transfer-to-lead")
                } else if receipt.is_none() {
                    Some("no-matching-final-receipt")
                } else {
                    None
                }
            }) {
                obs["reason"] = reason.into()
            } else if let Some(r) = receipt {
                let same = |v: &Value| v["file"] == file && v["name"] == name;
                if row.get("kind").is_none() && t["proofPath"] == file && t["theoremName"] == name {
                    obs["relation"] = "target-proof".into()
                } else if !r["declarationReferences"].is_object() {
                    obs["reason"] = "proof-references-unavailable".into()
                } else {
                    obs["relation"] = if !arr(&r["declarationReferences"]["proof"]).iter().any(same)
                    {
                        "not-referenced"
                    } else if !r["directProofReferences"].is_array() {
                        "referenced"
                    } else if arr(&r["directProofReferences"]).iter().any(same) {
                        "direct"
                    } else {
                        "indirect"
                    }
                    .into()
                }
            }
            targets.push(obs)
        }
        records[i]["adoptionIds"] = adoptions.into();
        records[i]["targets"] = targets.into();
    }
    (records, unavailable)
}
pub(crate) fn contribution_report(state: &Value, evaluation: &Value) -> Value {
    let team = &state["agentTeam"];
    let commit = final_commit(state, evaluation);
    let mut report = json!({
        "schema": "theorem-os.team-contributions.v1",
        "runId": state["runId"],
        "evidence": "recorded-source-and-kernel-references",
        "advisoryMessages": advisory_mail(team),
        "adoptions": arr(&team["adoptions"]).iter().map(|a|pick(a,&["id","deliveryId","targetId","status","commit"])).collect::<Vec<_>>(),
    });
    if let Some(commit) = commit {
        report["finalCommit"] = commit.into()
    }
    let (records, unavailable) = if arr(&team["deliveries"]).is_empty() {
        (vec![], vec![])
    } else if let Ok(reader) = Reader::new() {
        report_rows(state, commit, evaluation, &reader)
    } else {
        (
            vec![],
            arr(&team["deliveries"])
                .iter()
                .map(|r| r["id"].clone())
                .collect(),
        )
    };
    report["declarations"] = records.into();
    report["unavailableDeliveries"] = unavailable.into();
    report
}
