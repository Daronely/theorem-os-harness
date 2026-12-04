//! Authenticate the original knowledge snapshot and classify same-problem material.
use super::{
    policy::{hash, s, shape},
    *,
};
use std::{collections::HashSet, os::unix::fs::MetadataExt};
use theoremos_lean::declarations::{Mode, qualified_names, scan};
use theoremos_library::knowledge::archive::Archive;

pub fn check(
    directory: &Path,
    record: Option<&Value>,
    problem: Option<&str>,
    targets: &[Value],
) -> Result<Option<Value>> {
    let Some(binding) = record else {
        return Ok(None);
    };
    let file = directory.join("knowledge/catalog.json");
    if !shape(binding, &["file", "digest", "format", "mode"])
        || binding["file"] != json!(file)
        || !hash(&binding["digest"])
        || !matches!(s(&binding["format"]), "v1" | "v2")
        || !matches!(s(&binding["mode"]), "transfer" | "recovery")
    {
        return Err("comparison_knowledge_identity_mismatch".into());
    }
    let catalog = Archive::open(s(&binding["file"]), binding["digest"].as_str())?;
    if catalog.format != binding["format"] || fs::metadata(&file).map_err(err)?.mode() & 0o222 != 0
    {
        return Err("comparison_knowledge_identity_mismatch".into());
    }
    let base = catalog.materialize()?;
    let entries = rows(&base["entries"])
        .iter()
        .filter(|e| {
            problem.is_some_and(|id| {
                rows(&e["provenance"]).iter().any(|p| p["problemId"] == id)
                    || targets.contains(&e["name"])
            })
        })
        .count();
    let findings = rows(&base["routeFindings"])
        .iter()
        .filter(|f| problem.is_some_and(|id| f["scope"]["problemId"] == id))
        .count();
    let mut duplicates = HashSet::new();
    if !targets.is_empty() {
        for (hash, source) in base["sources"]
            .as_object()
            .ok_or("math_knowledge_schema_invalid")?
        {
            let source = s(source);
            for name in qualified_names(source, &scan(source, Mode::Named)) {
                if targets.iter().any(|target| target == &name) {
                    duplicates.insert((hash, name));
                }
            }
        }
    }
    if binding["mode"] == "transfer" && (entries > 0 || findings > 0 || !duplicates.is_empty()) {
        return Err("comparison_transfer_contains_target_knowledge; use --knowledge-mode recovery for same-problem material".into());
    }
    let mut observation = binding.clone();
    observation["sameProblemEntries"] = entries.into();
    observation["sameProblemFindings"] = findings.into();
    observation["sameTargetSourceDeclarations"] = duplicates.len().into();
    observation["scopeCheck"] = "recorded-problem-target-and-source-declaration-identities".into();
    Ok(Some(observation))
}
