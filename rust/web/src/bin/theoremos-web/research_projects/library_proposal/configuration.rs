use crate::{ReadError, identity::digest, research_assets, research_configuration};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path};
use theoremos_lean::{
    configuration::canonical_json,
    declarations::{Mode, qualified_names, scan},
    header::header,
};
use theoremos_library::author::{LibraryPack, validate_pack};

type Result<T> = std::result::Result<T, ReadError>;
const INVALID: ReadError = ReadError::Http(409, "提案的固定研究配置无效。");
const DEPENDENCIES: ReadError = ReadError::Http(
    409,
    "原任务的固定依赖无法由选定成果完整复原，尚不能准备这个新尝试。",
);

fn declarations(source: &str) -> HashSet<(&'static str, String, String)> {
    let regions = scan(source, Mode::Named);
    let names = qualified_names(source, &regions);
    regions
        .into_iter()
        .zip(names)
        .map(|(item, name)| (item.kind, name, item.declaration_type))
        .collect()
}

fn modules(pack: &Value) -> impl Iterator<Item = (&str, &str)> {
    pack["modules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|module| Some((module["file"].as_str()?, module["source"].as_str()?)))
}

fn check_source(run: &Value, source: &str, attachment: &Value) -> Result<()> {
    if !declarations(run["source"].as_str().ok_or(INVALID)?).is_subset(&declarations(source)) {
        return Err(ReadError::Http(
            409,
            "这份候选只包含辅助文件，尚未包含原题的全部声明；请先整合为完整源码再准备新尝试。",
        ));
    }
    let frozen: HashSet<_> = modules(&attachment["libraryPack"]).collect();
    let other: HashSet<_> = attachment["dependencySources"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|item| {
            Ok((
                item["file"].as_str().ok_or(INVALID)?,
                item["source"].as_str().ok_or(INVALID)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|dependency| !frozen.contains(dependency))
        .map(|(file, _)| file.trim_end_matches(".lean").replace('/', "."))
        .collect();
    if header(source)
        .map_err(ReadError::Invalid)?
        .imports
        .iter()
        .any(|import| other.contains(&import.name))
    {
        return Err(ReadError::Http(
            409,
            "这份候选仍依赖尚未发布的多文件源码，请先将必要依赖保存为固定数学库。",
        ));
    }
    Ok(())
}

fn selection(prior: &Value, trial: &Value, native_team: bool) -> Result<(Value, Vec<Value>)> {
    let experts = &prior["personalExpertSelection"];
    let published = |key: &str| {
        prior[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| item["ref"].clone())
            .collect::<Vec<_>>()
    };
    let mut libraries = published("libraries");
    let release = &trial["release"];
    if !release.is_object() {
        return Err(INVALID);
    }
    if let Some(entry) = libraries.iter().find(|entry| {
        entry["assetId"] == release["assetId"] && entry["version"] == release["version"]
    }) {
        if *entry != *release {
            return Err(DEPENDENCIES);
        }
    } else {
        libraries.push(release.clone());
    }
    let skills = if native_team {
        experts["skills"].as_array().cloned().unwrap_or_default()
    } else {
        published("skills")
    };
    let agent = if native_team {
        &experts["agent"]
    } else {
        &prior["agent"]["ref"]
    };
    let mut refs = Vec::new();
    let mut selection = json!({"skills":skills,"libraries":libraries});
    if !agent.is_null() {
        selection["agent"] = agent.clone();
        refs.push(agent.clone());
    }
    refs.extend(skills);
    refs.extend(libraries);
    Ok((selection, refs))
}

fn classic_plan(run: &Value, prior: &Value) -> Result<Option<Value>> {
    if !prior["agent"].is_null() || !run["nativeTeamCapacity"].is_null() {
        return Ok(None);
    }
    let value = run.get("modulePlan").or_else(|| {
        if run["researchMode"] == "skill" {
            None
        } else {
            prior.get("modulePlan")
        }
    });
    let Some(mut plan) = value.cloned() else {
        return Ok(None);
    };
    let custom = plan["custom"].as_array_mut().ok_or(INVALID)?;
    let mut generated = HashSet::new();
    for skill in prior["skills"].as_array().into_iter().flatten() {
        let asset = skill["ref"]["assetId"].as_str().ok_or(INVALID)?;
        let version = skill["ref"]["version"].as_str().ok_or(INVALID)?;
        for slot in skill["content"]["slots"].as_array().into_iter().flatten() {
            let slot = slot.as_str().ok_or(INVALID)?;
            let identity = digest(&format!("{asset}\0{version}\0{slot}"));
            generated.insert(format!("skill_{}", &identity[..24]));
        }
    }
    custom.retain(|item| item["id"].as_str().is_none_or(|id| !generated.contains(id)));
    Ok(Some(plan))
}

pub(in crate::research_projects) fn prepare(
    data: &Path,
    owner: &str,
    run: &Value,
    attachment: &Value,
    source: &str,
) -> Result<Value> {
    check_source(run, source, attachment)?;
    let trial = &attachment["trial"];
    let prior = &run["researchConfiguration"];
    let native_team = run["nativeTeamCapacity"].is_u64();
    let (selection, refs) = selection(prior, trial, native_team)?;
    let base_plan = classic_plan(run, prior)?;
    let task = run["task"].as_str().ok_or(INVALID)?;
    let environment = run["environment"].as_str().ok_or(INVALID)?;
    let configuration = research_assets::freeze_with_plan(
        data,
        owner,
        &selection,
        environment,
        native_team,
        base_plan.as_ref(),
    )?;
    if !prior.is_null()
        && (configuration["modulePlan"] != prior["modulePlan"]
            || configuration["personalExperts"] != prior["personalExperts"])
    {
        return Err(ReadError::Http(
            409,
            "原任务的固定 Agent 和 Skill 方案无法完整复原，请先核对研究配置。",
        ));
    }
    let configuration =
        research_configuration::with_source(configuration, environment, source, task)?;
    let pack = &configuration["libraryPack"];
    let installed: HashSet<_> = modules(pack).collect();
    let fixed: LibraryPack =
        serde_json::from_value(attachment["libraryPack"].clone()).map_err(|_| DEPENDENCIES)?;
    validate_pack(&fixed).map_err(|_| DEPENDENCIES)?;
    if fixed
        .modules
        .iter()
        .any(|module| !installed.contains(&(module.file.as_str(), module.source.as_str())))
    {
        return Err(DEPENDENCIES);
    }
    let mut result = json!({
        "source":source,
        "task":task,
        "environment":environment,
        "selection":selection,
        "refs":refs,
        "configurationDigest":configuration["digest"],
        "libraryPackDigest":digest(&canonical_json(pack)),
        "target":trial["target"]["ref"],
        "trialDigest":trial["digest"],
    });
    if let Some(plan) = base_plan {
        result["modulePlan"] = plan;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_changed_goals_and_unpublished_proof_sources() {
        let run = json!({"source":"namespace Sample\ntheorem goal (n : Nat) : n = n := by sorry\nend Sample\n"});
        let candidate = "namespace Sample\nlemma goal (n : Nat) : n = n := by rfl\nend Sample\n";
        let unpublished = json!({
            "dependencySources":[{"file":"Helper.lean","source":"theorem helper : True := by trivial"}]
        });
        assert!(check_source(&run, candidate, &unpublished).is_ok());
        assert!(matches!(
            check_source(&run, &candidate.replace("n = n", "True"), &unpublished),
            Err(ReadError::Http(409, reason)) if reason.contains("原题")
        ));
        assert!(matches!(
            check_source(&run, &format!("import Helper\n{candidate}"), &unpublished),
            Err(ReadError::Http(409, reason)) if reason.contains("尚未发布")
        ));
    }
}
