//! Verify that a new attempt uses the statement of a readable project run.
use super::{
    ReadError, formalization_reads,
    identity::{digest, record},
};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;
use theoremos_library::module_plan::ascii_id;

const PROJECT_MISSING: ReadError = ReadError::Http(404, "研究不存在。");
const BINDING_MISSING: ReadError = ReadError::Http(404, "运行关联不存在。");
const CHANGED: ReadError = ReadError::Http(409, "运行的原题或环境与陈述版本不一致。");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Selection {
    project_id: String,
    run_id: String,
    source: String,
    environment: String,
}

pub(super) fn check(root: &Path, viewer: &str, selection: Selection) -> Result<Value, ReadError> {
    if !ascii_id(&selection.project_id, 128, false) {
        return Err(PROJECT_MISSING);
    }
    let project_file = root
        .join("research/projects")
        .join(format!("{}.json", selection.project_id));
    let stored = record(&project_file)?.ok_or(PROJECT_MISSING)?;
    let project = &stored["project"];
    let own_project = stored["owner"] == viewer;
    let researcher = format!(
        "researcher-{}",
        &digest(&format!("theoremos.research:{viewer}"))[..32]
    );
    let member = own_project
        || project["members"].as_array().is_some_and(|members| {
            members.iter().any(|member| {
                member["researcherId"] == researcher
                    && member["role"].as_str().is_some_and(|role| !role.is_empty())
            })
        });
    if !own_project
        && project["visibility"] != "public"
        && !(project["visibility"] == "members" && member)
    {
        return Err(PROJECT_MISSING);
    }
    if !formalization_reads::id(&selection.run_id) {
        return Err(BINDING_MISSING);
    }
    let binding = stored["bindings"]
        .as_array()
        .and_then(|bindings| {
            bindings
                .iter()
                .find(|binding| binding["runId"] == selection.run_id)
        })
        .ok_or(BINDING_MISSING)?;
    let run_owner = binding["runOwner"].as_str().ok_or(BINDING_MISSING)?;
    if run_owner != viewer && !member && binding["exposure"] != "public" {
        return Err(BINDING_MISSING);
    }
    let run = super::proof_explanations::owned_run(root, &digest(run_owner), &selection.run_id)
        .map_err(|error| match error {
            ReadError::Http(404, _) => BINDING_MISSING,
            error => error,
        })?;
    if run["run"]["source"] != selection.source
        || run["run"]["environment"] != selection.environment
    {
        return Err(CHANGED);
    }
    Ok(true.into())
}
