use super::*;
use regex::Regex;
use std::{collections::HashSet, sync::LazyLock};
const REPOSITORY: &str = "https://github.com/trishullab/PutnamBench.git";
const REVISION: &str = "13d042960189f55d748048317c24064a0e2215ea";
const INVALID: &str = "putnam_sample_manifest_invalid";
const MISMATCH: &str = "putnam_sample_identity_mismatch";
static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^putnam_[0-9]{4}_[ab][1-6]$").unwrap());

fn keys(value: &Value, required: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == required.len() && required.iter().all(|key| object.contains_key(*key))
    })
}
fn hash(value: &Value, length: usize) -> bool {
    value.as_str().is_some_and(|text| {
        text.len() == length
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    })
}
fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.fract() == 0. && *n >= 0.)
}
fn valid(sample: &Value) -> bool {
    if !keys(
        &obj_without(sample, &["knowledge"]),
        &[
            "schema",
            "repositoryUrl",
            "sourceCommit",
            "selection",
            "environment",
            "excludedCounts",
            "configuration",
            "buildDigest",
            "runtimeEnvironmentDigest",
            "moduleExperimentDigest",
            "problems",
        ],
    ) {
        return false;
    }
    let selection = &sample["selection"];
    let environment = &sample["environment"];
    sample["schema"] == "theorem-os.putnambench-sample.v1"
        && sample["repositoryUrl"] == REPOSITORY
        && sample["sourceCommit"] == REVISION
        && keys(
            selection,
            &["algorithm", "seed", "count", "poolDigest", "eligibleCount"],
        )
        && selection["algorithm"] == "sha256-seed-nul-id-v1"
        && selection["seed"]
            .as_str()
            .is_some_and(|s| (1..=128).contains(&s.encode_utf16().count()))
        && number(&selection["count"]).is_some_and(|n| (1.0..=20.).contains(&n))
        && number(&selection["eligibleCount"]).is_some_and(|n| n > 0.)
        && hash(&selection["poolDigest"], 64)
        && keys(environment, &["toolchain", "mathlibRevision", "digest"])
        && environment["toolchain"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        && hash(&environment["mathlibRevision"], 40)
        && hash(&environment["digest"], 64)
        && sample["excludedCounts"]
            .as_object()
            .is_some_and(|m| m.values().all(|v| number(v).is_some()))
        && sample["configuration"].is_object()
        && [
            "buildDigest",
            "runtimeEnvironmentDigest",
            "moduleExperimentDigest",
        ]
        .iter()
        .all(|k| hash(&sample[*k], 64))
        && sample["problems"].as_array().is_some_and(|problems| {
            (1..=20).contains(&problems.len())
                && problems.iter().all(|p| {
                    keys(
                        p,
                        &[
                            "id",
                            "sourceRelativePath",
                            "sourceSha256",
                            "theoremNames",
                            "comparisonDirectory",
                            "comparisonDigest",
                        ],
                    ) && p["id"].as_str().is_some_and(|id| ID.is_match(id))
                        && p["sourceRelativePath"].is_string()
                        && hash(&p["sourceSha256"], 64)
                        && p["theoremNames"].as_array().is_some_and(|a| {
                            a.len() == 1 && a[0].as_str().is_some_and(|id| ID.is_match(id))
                        })
                        && p["comparisonDirectory"].is_string()
                        && hash(&p["comparisonDigest"], 64)
                })
        })
}
pub fn load(directory: &Path) -> Result<Value> {
    let sample = read(&directory.join("sample.json"))?;
    if !valid(&sample) {
        return Err(INVALID.into());
    }
    knowledge::check(directory, sample.get("knowledge"), None, &[])?;
    let problems = rows(&sample["problems"]);
    let selection = &sample["selection"];
    if number(&selection["count"]) != Some(problems.len() as f64)
        || number(&selection["eligibleCount"]) < number(&selection["count"])
    {
        return Err(MISMATCH.into());
    }
    let mut seen = HashSet::new();
    let mut observations = Vec::new();
    for p in problems {
        let id = p["id"].as_str().unwrap();
        let dir = directory.join(id);
        if !seen.insert(id)
            || p["comparisonDirectory"] != json!(dir)
            || p["sourceRelativePath"] != format!("lean4/src/{id}.lean")
            || p["theoremNames"][0] != id
        {
            return Err(MISMATCH.into());
        }
        let plan_file = dir.join("comparison.json");
        io::canonical(&plan_file)?;
        let source = io::text(&plan_file, usize::MAX)?;
        if sha(&source) != p["comparisonDigest"] {
            return Err("putnam_sample_plan_changed".into());
        }
        let plan: Value = serde_json::from_str(&source).map_err(err)?;
        let env = &sample["environment"];
        let frozen = &plan["sourceProblem"];
        if plan["dataset"] != "putnambench"
            || plan["problem"] != id
            || plan["sourceCommit"] != sample["sourceCommit"]
            || frozen["sourceSha256"] != p["sourceSha256"]
            || frozen["toolchain"] != env["toolchain"]
            || frozen["mathlibRevision"] != env["mathlibRevision"]
            || frozen["environmentDigest"] != env["digest"]
            || canonical_json(&plan["configuration"]) != canonical_json(&sample["configuration"])
            || plan["buildDigest"] != sample["buildDigest"]
            || plan["environmentDigest"] != sample["runtimeEnvironmentDigest"]
            || ["digest", "format", "mode"]
                .iter()
                .any(|k| plan["knowledge"].get(k) != sample["knowledge"].get(k))
            || plan.get("moduleExperiment").is_none()
            || digest(&plan["moduleExperiment"]) != sample["moduleExperimentDigest"]
        {
            return Err(MISMATCH.into());
        }
        observations.push(json!({"problem":id,"reportFile":dir.join("report.json"),"comparisonDirectory":dir,"plan":plan}));
    }
    Ok(json!({"sample":sample,"observations":observations}))
}
