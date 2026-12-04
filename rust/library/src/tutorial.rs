//! Verify the public addition tutorial against its frozen source and contract.
use serde_json::{Value, json};
use std::{collections::HashMap, path::Path, sync::LazyLock};
use theoremos_lean::configuration::canonical;

static TUTORIAL: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../cli/src/startup/tutorial.json")).unwrap()
});
pub fn problem(
    workspace: &Path,
    file: &Path,
    env: &HashMap<String, String>,
) -> Result<Value, String> {
    canonical(workspace)?;
    canonical(file)?;
    let mut expected = TUTORIAL["receipt"].clone();
    let project = workspace.join("generated/addition");
    expected["workspaceRoot"] = json!(workspace);
    expected["projectRoot"] = json!(project);
    expected["activeProblemPath"] = json!(workspace.join("active-problem.json"));
    let raw: Value =
        serde_json::from_str(&crate::io::text(file, 32_000_000)?).map_err(|e| e.to_string())?;
    if raw != expected || file != workspace.join("active-problem.json") {
        return Err("Local example identity changed; prepare a new case.".into());
    }
    for entry in expected["trustedFiles"].as_array().unwrap() {
        let name = entry.as_str().unwrap();
        let target = project.join(name);
        canonical(&target)?;
        if std::fs::read(target).map_err(|e| e.to_string())?
            != TUTORIAL["sources"][name].as_str().unwrap().as_bytes()
        {
            return Err(format!("Local example protected file changed: {name}"));
        }
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(theoremos_solver::problem::from_authenticated_receipt(
            workspace, &expected, env,
        ))
}
