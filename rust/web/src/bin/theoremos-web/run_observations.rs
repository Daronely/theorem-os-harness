//! Hydrate stored observation sources and present historical check receipts just as the
//! workbench displayed them when a user downloaded the run.
use super::{
    community::ReadError,
    record_file::{page, read_record},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use theoremos_lean::configuration::canonical_json;

pub fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn task_check(check: &Value) -> bool {
    let version = &check["taskVersion"];
    check["record"]["statementHash"] == *version && check["record"]["leanStatementHash"] == *version
}
fn original_checks(frame: &Value, checks: Vec<Value>) -> Vec<Value> {
    let inspection = &frame["inspection"];
    let targets = items(&inspection["problem"], "targets");
    if targets.len() < 2 || checks.len() < 2 {
        return checks;
    }
    let by_name: HashMap<_, _> = targets
        .iter()
        .filter_map(|t| Some((t["theoremName"].as_str()?, t)))
        .collect();
    let mut assigned = HashMap::new();
    for task in items(inspection, "tasks")
        .iter()
        .filter(|t| t["kind"] == "goal")
    {
        if let Some(target) = task["theorem"].as_str().and_then(|name| by_name.get(name)) {
            assigned.insert((task["id"].as_str(), task["version"].as_str()), *target);
        }
    }
    let target = |check: &Value| {
        assigned
            .get(&(check["taskId"].as_str(), check["taskVersion"].as_str()))
            .copied()
    };
    let key = |check: &Value| {
        ["id", "commit", "sourceDigest", "environmentDigest"]
            .map(|k| check[k].as_str().unwrap_or_default().to_owned())
    };
    let copied: HashSet<_> = checks
        .iter()
        .filter_map(|check| {
            let expected = target(check)?;
            let stored = &check["record"];
            let name = stored["theoremName"].as_str()?;
            (expected["theoremName"] != name
                && by_name
                    .get(name)
                    .is_some_and(|t| t["proofPath"] == stored["proofPath"]))
            .then(|| key(check))
        })
        .collect();
    if copied.is_empty() {
        return checks;
    }
    checks
        .into_iter()
        .filter_map(|mut check| {
            if let Some(target) = target(&check)
                && copied.contains(&key(&check))
            {
                let commit = check["commit"].clone();
                let stored = &mut check["record"];
                if stored["theoremName"] != target["theoremName"]
                    || stored["proofPath"] != target["proofPath"]
                {
                    return None;
                }
                if let Some(batch) = stored["passed"].as_bool() {
                    let verified = stored["status"] == "kernel_verified"
                        && stored["claim"] == "statement"
                        && stored["targetCommit"] == commit
                        && target["declarationHash"]
                            .as_str()
                            .is_some_and(|hash| !hash.is_empty())
                        && stored["sourceDeclarationHash"] == target["declarationHash"];
                    stored["originalProblemPassed"] = batch.into();
                    stored["passed"] = (batch || verified).into();
                }
            }
            Some(check)
        })
        .collect()
}
pub fn project(frame: &mut Value) -> Result<(), ReadError> {
    let Some(checks) = frame.get_mut("checks").and_then(Value::as_array_mut) else {
        return Err(ReadError::Invalid("invalid observation checks".into()));
    };
    let checks = std::mem::take(checks);
    let mut checks = original_checks(frame, checks);
    if checks
        .iter()
        .any(|c| task_check(c) && c["record"]["originalProblemPassed"].is_boolean())
    {
        let mut seen = HashSet::new();
        checks.retain_mut(|check| {
            if !task_check(check) {
                return true;
            }
            if let Some(passed) = check["record"]["originalProblemPassed"].as_bool() {
                let rec = check["record"].as_object_mut().unwrap();
                rec.shift_remove("originalProblemPassed");
                rec.insert("passed".into(), passed.into());
            }
            seen.insert(canonical_json(check))
        });
    }
    frame["checks"] = checks.into();
    Ok(())
}
pub fn map_sources(
    frame: &mut Value,
    mut map: impl FnMut(&mut Value) -> Result<(), ReadError>,
) -> Result<(), ReadError> {
    let sources = frame["sources"]
        .as_array_mut()
        .ok_or_else(|| ReadError::Invalid("invalid observation sources".into()))?;
    for source in sources {
        map(&mut source["source"])?;
        if let Some(deps) = source
            .get_mut("dependencySources")
            .and_then(Value::as_array_mut)
        {
            for dep in deps {
                map(&mut dep["source"])?;
            }
        }
    }
    Ok(())
}
pub fn observations(dir: &Path, sample: Option<&Value>) -> Result<Vec<Value>, ReadError> {
    if let Some(sample) = sample {
        return Ok(items(sample, "observations").to_vec());
    }
    hydrate(dir, page(&dir.join("observations"), 0, usize::MAX)?.0)
}
pub fn task_source<'a>(
    frames: &'a [Value],
    task: &str,
    version: Option<&str>,
    commit: Option<&str>,
) -> Option<&'a Value> {
    frames
        .iter()
        .rev()
        .flat_map(|frame| items(frame, "sources"))
        .find(|source| {
            source["taskId"] == task
                && version.is_none_or(|version| source["taskVersion"] == version)
                && commit.is_none_or(|commit| source["commit"] == commit)
        })
}

pub fn hydrate(dir: &Path, mut frames: Vec<Value>) -> Result<Vec<Value>, ReadError> {
    let mut cache = HashMap::new();
    for frame in &mut frames {
        map_sources(frame, |source| {
            if source.is_string() {
                return Ok(());
            }
            let hash = source["sha256"]
                .as_str()
                .filter(|h| h.len() == 64 && h.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')))
                .ok_or_else(|| ReadError::Invalid("invalid observation source reference".into()))?;
            if !cache.contains_key(hash) {
                let blob = read_record(&dir.join("source-blobs").join(format!("{hash}.json")))?
                    .filter(Value::is_string)
                    .ok_or_else(|| ReadError::Invalid("missing observation source blob".into()))?;
                cache.insert(hash.to_owned(), blob);
            }
            *source = cache[hash].clone();
            Ok(())
        })?;
        project(frame)?;
    }
    Ok(frames)
}
