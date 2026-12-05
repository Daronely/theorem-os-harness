//! Recover selected native-team deliveries from their immutable Git archive.
mod contributions;
use super::{artifacts::TeamOrigin, *};
use crate::{
    catalog::digest,
    knowledge::{archive::Locations, schema},
};
pub(crate) use contributions::contribution_report;
use std::path::PathBuf;

struct Deliveries<'a> {
    state: &'a Value,
    root: PathBuf,
    saved: HashMap<String, Value>,
}
impl Deliveries<'_> {
    fn reference(&self, id: &str) -> Result<&Value> {
        arr(&self.state["agentTeam"]["deliveries"])
            .iter()
            .find(|r| r["id"] == id)
            .ok_or_else(|| error("team_delivery_not_found"))
    }
    fn get(&mut self, id: &str) -> Result<Value> {
        if let Some(delivery) = self.saved.get(id) {
            return Ok(delivery.clone());
        }
        let reference = self.reference(id)?;
        let file = self.root.join("deliveries").join(format!("{id}.json"));
        if !digest(id) || reference["path"].as_str() != file.to_str() {
            return Err(error("team_delivery_not_found"));
        }
        io::canonical(&file)?;
        let raw = serde_json::from_str(&io::text(&file, super::super::LIMIT)?)
            .map_err(|_| error("team_delivery_changed"))?;
        let mut delivery =
            schema::parse_root("delivery", &raw).ok_or_else(|| error("team_delivery_changed"))?;
        let artifacts = arr(&delivery["artifacts"])
            .iter()
            .map(|a| super::artifacts::checked(a, self.state))
            .collect::<Result<Vec<_>>>()?;
        delivery["artifacts"] = artifacts.into();
        let mut identity = delivery.clone();
        identity.as_object_mut().unwrap().shift_remove("id");
        if digest_json(&identity) != delivery["id"]
            || !super::artifacts::same(&delivery, self.state)
        {
            return Err("math_agent_team_proof_delivery_identity_changed".into());
        }
        let declarations = arr(&delivery["declarations"]);
        if arr(&delivery["inferredHelperTypes"]).iter().any(|key| {
            !declarations.iter().any(|d| {
                let file = d["file"].as_str().unwrap();
                let name = d["name"].as_str().unwrap();
                key.as_str() == Some(format!("{file}\0{name}").as_str())
                    && !arr(&self.state["problem"]["declarations"][file])
                        .iter()
                        .any(|original| {
                            original["name"] == name
                                || original["name"].as_str() == name.rsplit('.').next()
                        })
            })
        }) {
            return Err("math_agent_team_proof_delivery_evidence_changed".into());
        }
        let artifacts = arr(&delivery["artifacts"]);
        if artifacts.len() != declarations.len()
            || artifacts.iter().zip(declarations).any(|(a, d)| {
                a["proof"]["commit"] != delivery["commit"]
                    || a["proof"]["sourceDigest"] != delivery["sourceDigest"]
                    || a["declaration"] != *d
            })
        {
            return Err("math_agent_team_proof_delivery_evidence_changed".into());
        }
        if delivery["id"] != id
            || delivery["agentId"] != reference["agentId"]
            || delivery["provenance"]
                .get("taskId")
                .is_some_and(|task| task != &reference["taskId"])
        {
            return Err(error("team_delivery_changed"));
        }
        self.saved.insert(id.into(), delivery.clone());
        Ok(delivery)
    }
    fn origins(&mut self, reader: &Reader, delivery: &Value, file: &str, name: &str) -> Vec<Value> {
        let mut origins = vec![];
        let Some(change) = change(delivery, file, name) else {
            return origins;
        };
        let Some(expected) = change["after"].as_str() else {
            return origins;
        };
        let archive = self.root.join("sources.git");
        let Some(archive) = archive.to_str() else {
            return origins;
        };
        let project = self.state["problem"]["projectRelative"]
            .as_str()
            .unwrap_or("");
        let matches = |commit: &str| -> Option<bool> {
            let Ok(files) = reader.committed_files(&[archive], commit, project, &[file]) else {
                return None;
            };
            let source = files[file].as_str()?;
            let locations = Locations::new(source);
            let Ok(loc) = locations.find(name) else {
                return Some(false);
            };
            if loc.qualified_name != name {
                return Some(false);
            }
            let base = loc.name.rsplit('.').next().unwrap();
            let repeated = locations
                .entries
                .iter()
                .filter(|e| e.name.rsplit('.').next() == Some(base))
                .count()
                > 1;
            let key = if repeated {
                &loc.qualified_name
            } else {
                &loc.name
            };
            let start = source[..loc.start].rfind('\n').map_or(0, |at| at + 1);
            Some(
                change["name"] == key.as_str()
                    && source[start..loc.end]
                        .trim_end_matches(theoremos_lean::declarations::whitespace)
                        .to_owned()
                        + "\n"
                        == expected,
            )
        };
        for exposure in arr(&delivery["provenance"]["exposures"]) {
            if exposure["kind"] != "adopted"
                || origins
                    .iter()
                    .any(|o: &Value| o["deliveryId"] == exposure["deliveryId"])
            {
                continue;
            }
            let Some(id) = exposure["deliveryId"].as_str() else {
                continue;
            };
            let Ok(origin) = self.get(id) else { continue };
            let Ok(reference) = self.reference(id) else {
                continue;
            };
            if origin["agentId"] != exposure["agentId"]
                || origin["id"] == delivery["id"]
                || reference["taskId"] != exposure["taskId"]
                || origin["commit"] != exposure["commit"]
                || !arr(&origin["declarations"]).iter().any(|d| {
                    d["file"] == file
                        && d["name"]
                            .as_str()
                            .is_some_and(|s| s.strip_prefix("_root_.").unwrap_or(s) == name)
                })
                || super::team::change(&origin, file, name).is_none_or(|c| c["after"] != expected)
            {
                continue;
            }
            let origin_commit = origin["commit"].as_str().unwrap();
            let target_commit = delivery["commit"].as_str().unwrap();
            if matches(origin_commit) != Some(true) || matches(target_commit) != Some(true) {
                continue;
            }
            for a in arr(&self.state["agentTeam"]["adoptions"]) {
                let (Some(before), Some(after)) =
                    (a["expectedCommit"].as_str(), a["commit"].as_str())
                else {
                    continue;
                };
                if a["deliveryId"] != id
                    || a["targetId"] != delivery["agentId"]
                    || a["status"] != "completed"
                    || before.is_empty()
                    || after.is_empty()
                    || before == after
                {
                    continue;
                }
                if reader
                    .command(
                        archive,
                        vec![
                            "merge-base".into(),
                            "--is-ancestor".into(),
                            after.into(),
                            target_commit.into(),
                        ],
                    )
                    .is_ok()
                    && matches(after) == Some(true)
                    && matches(before) == Some(false)
                {
                    origins.push(json!({"deliveryId":origin["id"],"producerId":origin["agentId"],"taskId":reference["taskId"]}));
                    break;
                }
            }
        }
        origins
    }
}
fn change<'a>(delivery: &'a Value, file: &str, name: &str) -> Option<&'a Value> {
    let mut changes = arr(&delivery["changes"]).iter().filter(|c| {
        c["file"] == file
            && c["before"] != c["after"]
            && c["name"]
                .as_str()
                .is_some_and(|n| n == name || name.ends_with(&format!(".{n}")))
    });
    let first = changes.next()?;
    changes.next().is_none().then_some(first)
}
pub(crate) fn import(input: &str, ids: &[Value], builder: &mut Builder) -> Result<()> {
    let source = io::absolute(Path::new(input))?;
    if source.file_name().and_then(|n| n.to_str()) != Some("state.json")
        || ids.is_empty()
        || ids.iter().any(|v| !v.as_str().is_some_and(digest))
    {
        return Err(error("team_selection_invalid"));
    }
    io::canonical(&source)?;
    let raw =
        serde_json::from_str(&io::text(&source, LIMIT)?).map_err(|_| error("state_invalid"))?;
    let state = theoremos_solver::archive::parse(&raw)?;
    collect(
        &source,
        &state,
        ids.iter().filter_map(Value::as_str),
        &mut Reader::new()?,
        builder,
        false,
    )
}

pub(super) fn capture(
    source: &Path,
    state: &Value,
    reader: &mut Reader,
    builder: &mut Builder,
) -> Result<()> {
    let ids = arr(&state["agentTeam"]["deliveries"])
        .iter()
        .filter_map(|reference| reference["id"].as_str());
    collect(source, state, ids, reader, builder, true)
}

fn collect<'a>(
    source: &Path,
    state: &Value,
    ids: impl Iterator<Item = &'a str>,
    reader: &mut Reader,
    builder: &mut Builder,
    allow_partial: bool,
) -> Result<()> {
    if state["agentTeam"]["transport"] != "native-agent-control" {
        return Err(error("native_team_required"));
    }
    let root = source.parent().unwrap().join("agent-team/proofs");
    let archive = root.join("sources.git");
    let mut deliveries = Deliveries {
        state,
        root,
        saved: HashMap::new(),
    };
    let mut seen = HashSet::new();
    for id in ids.filter(|id| seen.insert(*id)) {
        let imported = (|| -> Result<()> {
            let delivery = deliveries.get(id)?;
            let reference = deliveries.reference(id)?.clone();
            let digest = digest_json(&delivery);
            let file = Path::new(reference["path"].as_str().unwrap());
            for artifact in arr(&delivery["artifacts"]) {
                let declaration = &artifact["declaration"];
                let name = text(declaration, "name")?;
                let forwarded = deliveries.origins(
                    reader,
                    &delivery,
                    text(declaration, "file")?,
                    name.strip_prefix("_root_.").unwrap_or(name),
                );
                let inputs=arr(&delivery["provenance"]["exposures"]).iter().filter(|e|e["kind"]=="adopted").map(|e|json!({"deliveryId":e["deliveryId"],"producerId":e["agentId"],"taskId":e["taskId"]})).collect::<Vec<_>>();
                let mut provenance =
                    json!({"id":id,"producerId":reference["agentId"],"adoptedInputs":inputs});
                if !forwarded.is_empty() {
                    provenance["forwardedFrom"] = forwarded.into();
                }
                if let Some(revision) = delivery["provenance"].get("objectiveRevision") {
                    provenance["objectiveRevision"] = revision.clone();
                }
                let origin = TeamOrigin {
                    archive: archive.to_str().unwrap(),
                    task_id: &reference["taskId"],
                    provenance,
                };
                super::artifacts::candidate(
                    reader,
                    state,
                    artifact,
                    file,
                    &digest,
                    builder,
                    Some(origin),
                )?;
            }
            Ok(())
        })();
        if let Err(reason) = imported {
            if !allow_partial {
                return Err(reason);
            }
            builder
                .skipped
                .push(json!({"source":source,"deliveryId":id,"reason":reason}));
        }
    }
    Ok(())
}
