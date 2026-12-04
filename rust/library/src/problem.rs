//! Select the matching authenticated reader for an active problem or a held-out bootstrap report.
use serde_json::Value;
use std::{collections::HashMap, path::Path};
pub fn read(workspace: &Path, file: &Path, env: &HashMap<String, String>) -> Result<Value, String> {
    let workspace = std::fs::canonicalize(workspace).map_err(|e| e.to_string())?;
    let file = crate::io::absolute(file)?;
    let raw: Value = serde_json::from_str(&crate::io::text(&file, usize::MAX - 1)?)
        .map_err(|e| e.to_string())?;
    let value = if raw["schema"] == "deepscientist.mathematics.lean-eval-held-out-bootstrap.v1" {
        &raw["receipt"]
    } else {
        &raw
    };
    match value["schema"].as_str() {
        Some("theorem-os.local-example.v1") => crate::tutorial::problem(&workspace, &file, env),
        Some("theorem-os.lean-task.v1") => crate::lean_task::problem(&workspace, &file, env),
        Some("deepscientist.mathematics.imo2026-bootstrap-receipt.v1") => {
            crate::imo::problem(&workspace, &file, env)
        }
        _ => crate::lean_eval::problem(
            &workspace,
            Path::new(
                value["activeProblemPath"]
                    .as_str()
                    .ok_or("math_problem_receipt_invalid")?,
            ),
            env,
        ),
    }
}
