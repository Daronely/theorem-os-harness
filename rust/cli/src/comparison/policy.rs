use super::*;
use regex::Regex;
use std::{collections::HashSet, fs, path::PathBuf, sync::LazyLock};
use theoremos_library::lean_task::current_environment;

static PROVIDERS: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("providers.json")).unwrap());
static PUTNAM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^putnam_[0-9]{4}_[ab][1-6]$").unwrap());
pub const PUTNAM_PIN: &str = "13d042960189f55d748048317c24064a0e2215ea";
pub const PUTNAM_REPO: &str = "https://github.com/trishullab/PutnamBench.git";
pub fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
pub fn hash(v: &Value) -> bool {
    s(v).len() == 64
        && s(v)
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
pub fn dataset(plan: &Value, directory: &Path) -> Result<()> {
    let id = s(&plan["problem"]);
    let pin = &plan["sourceCommit"];
    let source = &plan["sourceProblem"];
    let lean = &plan["leanTask"];
    match plan.get("dataset").map(s) {
        None if !source.is_null()
            || !lean.is_null()
            || !plan["sourceCommitKind"].is_null()
            || pin == PUTNAM_PIN
            || id.starts_with("putnam_") =>
        {
            return Err("comparison_dataset_invalid".into());
        }
        None => (),
        Some("imo2026") => {
            if !(1..=6).any(|n| id == format!("imo2026_q{n}"))
                || pin != "834c01f2ecac89b648759b1c95bc6180b0ede149"
                || plan.get("sourceProblem").is_some()
                || !lean.is_null()
                || !plan["sourceCommitKind"].is_null()
            {
                return Err("comparison_imo_source_identity_mismatch".into());
            }
        }
        Some("lean-task") => {
            let env = current_environment("standard").unwrap();
            if !source.is_null()
                || plan["sourceCommitKind"] != "input-sha256"
                || lean["sourceRelativePath"] != "source.lean"
                || !hash(&lean["sourceSha256"])
                || *pin != lean["sourceSha256"]
                || lean["environment"] != "standard"
                || lean["toolchain"] != env["toolchain"]
                || lean["environmentDigest"] != env["dependencyDigest"]
            {
                return Err("comparison_lean_task_source_identity_mismatch".into());
            }
            if sha(io::text(&directory.join("source.lean"), 2 << 20)?) != lean["sourceSha256"] {
                return Err("comparison_lean_task_source_changed".into());
            }
        }
        Some("putnambench") => {
            let env = current_environment("mathlib").unwrap();
            if !lean.is_null()
                || !plan["sourceCommitKind"].is_null()
                || !PUTNAM.is_match(id)
                || pin != PUTNAM_PIN
                || source["repositoryUrl"] != PUTNAM_REPO
                || source["sourceRelativePath"] != format!("lean4/src/{id}.lean")
                || !hash(&source["sourceSha256"])
                || source["toolchain"] != env["toolchain"]
                || source["mathlibRevision"] != env["mathlibRevision"]
                || source["environmentDigest"] != env["dependencyDigest"]
            {
                return Err("comparison_putnam_source_identity_mismatch".into());
            }
        }
        _ => return Err("comparison_dataset_invalid".into()),
    }
    Ok(())
}
pub fn ordered(jobs: &[Value], names: &[Value], repetitions: usize) -> bool {
    repetitions.checked_mul(names.len()) == Some(jobs.len())
        && jobs.iter().enumerate().all(|(i, j)| {
            let rep = i / names.len();
            j["repetition"].as_f64() == Some((rep + 1) as f64)
                && j["arm"] == names[(i % names.len() + rep) % names.len()]
        })
}
pub fn positive(v: &Value) -> Option<usize> {
    v.as_f64()
        .filter(|n| n.fract() == 0. && (1.0..=9_007_199_254_740_991.).contains(n))
        .map(|n| n as usize)
}
pub fn strategy(plan: &Value) -> Result<()> {
    let jobs = rows(&plan["jobs"]);
    let skill = &plan["skillBaseline"];
    let common = &plan["commonResearchSkill"];
    let harness = &plan["agentHarness"];
    let provider = &plan["configuration"]["provider"];
    if !common.is_null() && common != skill
        || jobs.iter().any(|j| j["commonResearchSkill"] != *common)
    {
        return Err("comparison_common_guidance_identity_mismatch".into());
    }
    if !common.is_null()
        && provider.is_null()
        && plan["commonProviderProfile"].is_null()
        && harness.is_null()
    {
        return Err("comparison_common_provider_identity_missing".into());
    }
    if !plan["commonProviderProfile"].is_null() && (common.is_null() || !provider.is_null()) {
        return Err("comparison_common_provider_identity_mismatch".into());
    }
    if !skill.is_null() {
        if !plan["moduleExperiment"].is_null()
            || plan["configuration"]["method"] != "direct"
            || plan["configuration"]["scheduler"] != "plan"
            || skill["name"] != "theoremos-research"
            || !hash(&skill["digest"])
            || !matches!(s(&skill["loading"]), "native" | "file")
        {
            return Err("comparison_skill_configuration_mismatch".into());
        }
        let reps = positive(&plan["configuration"]["repetitions"])
            .ok_or("comparison_skill_repetitions_missing")?;
        if !ordered(
            jobs,
            &[json!("skill"), json!("independent"), json!("cooperative")],
            reps,
        ) || jobs.iter().any(|j| {
            &j["researchSkill"]
                != if j["arm"] == "skill" {
                    skill
                } else {
                    &Value::Null
                }
        }) {
            return Err("comparison_skill_plan_identity_mismatch".into());
        }
    } else if jobs.iter().any(|j| !j["researchSkill"].is_null()) {
        return Err("comparison_skill_identity_mismatch".into());
    }
    if harness.is_null() {
        if jobs.iter().any(|j| !j["agentHarness"].is_null()) {
            return Err("comparison_harness_identity_mismatch".into());
        }
    } else {
        if !provider.is_null() || !plan["commonProviderProfile"].is_null() {
            return Err("comparison_harness_provider_conflict".into());
        }
        for j in jobs {
            let h = &j["agentHarness"];
            if !h.is_object() {
                return Err("comparison_harness_identity_mismatch".into());
            }
            let mut expected = h.clone();
            expected["profile"] = harness["profile"].clone();
            if &expected != harness || h["profile"] != json!(sibling(j, "harness")) {
                return Err("comparison_harness_identity_mismatch".into());
            }
        }
    }
    Ok(())
}
pub fn metadata(plan: &Value) -> Option<&'static Value> {
    PROVIDERS
        .get(s(&plan["configuration"]["provider"]))
        .map(|p| &p["metadata"])
}
fn sibling(job: &Value, name: &str) -> PathBuf {
    Path::new(s(&job["launch"]))
        .parent()
        .unwrap_or(Path::new("."))
        .join(name)
}
fn expected_profile(profile: &Path, provider: &str, model: &str, effort: &str) -> Result<String> {
    let recipe = PROVIDERS
        .get(provider)
        .ok_or("comparison_provider_invalid")?;
    let display = match provider {
        "deepseek" => "DeepSeek",
        "westlake" => "Westlake",
        _ => "Sub2API",
    };
    if model != "deepseek-flash" && !(provider == "deepseek" && model == "deepseek-v4-pro") {
        return Err(format!(
            "{display} requires --model {}",
            if provider == "deepseek" {
                "deepseek-v4-pro or deepseek-flash"
            } else {
                "deepseek-flash"
            }
        ));
    }
    if !matches!(effort, "low" | "high" | "max") {
        return Err(format!("{display} requires --effort low, high or max"));
    }
    let catalog = serde_json::to_string(&profile.join("models.json"))
        .map_err(err)?
        .replace('\u{7f}', r"\u007f");
    let config = s(&recipe["config"])
        .replace("@MODEL@", &json!(model).to_string())
        .replace("@EFFORT@", &json!(effort).to_string())
        .replace("@CATALOG@", &catalog);
    Ok(digest(
        &json!({"config.toml":config,"models.json":recipe["models"]}),
    ))
}
fn content(profile: &Path) -> Result<Value> {
    let mut files = json!({});
    for name in ["config.toml", "models.json"] {
        let file = profile.join(name);
        if !file.exists() {
            return Err(format!(
                "ENOENT: no such file or directory, open '{}'",
                file.display()
            ));
        }
        files[name] = io::text(&file, usize::MAX)?.into();
    }
    Ok(files)
}
pub fn providers(plan: &Value) -> Result<()> {
    let cfg = &plan["configuration"];
    let Some(provider) = cfg.get("provider").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    if metadata(plan).is_none() {
        return Err("comparison_provider_invalid".into());
    }
    for j in rows(&plan["jobs"]) {
        let profile = sibling(j, "codex");
        if j["codexProfile"] != json!(profile)
            || j["codexProfileDigest"].as_str().is_none_or(str::is_empty)
            || j["codexProfileDigest"]
                != expected_profile(&profile, s(provider), s(&cfg["model"]), s(&cfg["effort"]))?
        {
            return Err("comparison_provider_profile_identity_mismatch".into());
        }
    }
    Ok(())
}
pub fn provider_input(plan: &Value, job: &Value) -> Result<()> {
    if !plan["configuration"]["provider"].is_null()
        && digest(&content(Path::new(s(&job["codexProfile"])))?) != job["codexProfileDigest"]
    {
        return Err("comparison_provider_profile_changed".into());
    }
    if let Some(common) = plan.get("commonProviderProfile").filter(|v| !v.is_null()) {
        let path = Path::new(s(&common["profile"]));
        if !path.join("config.toml").exists() {
            return Err("comparison_common_provider_unverified".into());
        }
        let files = content(path)?;
        let parsed: toml::Value = toml::from_str(s(&files["config.toml"])).map_err(err)?;
        if parsed
            .get("model_provider")
            .and_then(toml::Value::as_str)
            .is_none_or(|k| PROVIDERS.get(k).is_none())
        {
            return Err("comparison_common_provider_unverified".into());
        }
        if json!({"profile":fs::canonicalize(path).map_err(err)?,"digest":digest(&files)})
            != *common
        {
            return Err("comparison_common_provider_changed".into());
        }
    }
    Ok(())
}
pub fn state_identity(plan: &Value, job: &Value, state: &Value) -> Result<()> {
    provider_input(plan, job)?;
    for (dataset, key, reason) in [
        (
            "putnambench",
            "sourceProblem",
            "comparison_putnam_source_identity_mismatch",
        ),
        (
            "lean-task",
            "leanTask",
            "comparison_lean_task_source_identity_mismatch",
        ),
    ] {
        if plan["dataset"] == dataset
            && (state["problem"]["kind"] != "lean-task"
                || state["problem"]["contract"]["formalStatement"]
                    .as_str()
                    .map(sha)
                    .as_deref()
                    != plan[key]["sourceSha256"].as_str())
        {
            return Err(reason.into());
        }
    }
    if !plan["configuration"]["provider"].is_null()
        && (state["providerProfile"]
            != json!(fs::canonicalize(s(&job["codexProfile"])).map_err(err)?)
            || state["providerProfileDigest"] != job["codexProfileDigest"])
    {
        return Err("comparison_provider_identity_mismatch".into());
    }
    let common = &plan["commonProviderProfile"];
    if !common.is_null()
        && (state["providerProfile"] != common["profile"]
            || state["providerProfileDigest"] != common["digest"])
    {
        return Err("comparison_common_provider_identity_mismatch".into());
    }
    Ok(())
}
pub fn shape(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
pub fn unique<'a>(a: impl Iterator<Item = &'a str>) -> bool {
    let mut set = HashSet::new();
    a.into_iter().all(|v| set.insert(v))
}
