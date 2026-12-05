//! Freeze a new default Codex library build from its challenge, budget, and verified build manifest.
use super::{
    Result,
    cli::{Flags, external, required, write},
    pack::Host,
};
use crate::{
    author::pack,
    catalog::{self, hash},
    host_release::{self, Target},
    io,
    knowledge::schema::parse_root,
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use theoremos_lean::declarations::{self, Mode};

pub(super) const FLAGS: &[&str] = &[
    "phase",
    "directory",
    "challenge-file",
    "task-file",
    "challenge-id",
    "environment",
    "pool",
    "base-pack",
    "build-manifest",
    "model",
    "effort",
    "profile",
    "codex",
    "harness",
    "harness-profile",
    "harness-executable",
    "prover-harness",
    "prover-harness-profile",
    "prover-harness-executable",
    "prover-model",
    "prover-effort",
    "prover-agent-team",
    "workers",
    "coordination",
    "max-modules",
    "max-rounds",
    "max-run-seconds",
    "max-total-tokens",
    "planner-turn-seconds",
    "prover-max-run-seconds",
    "prover-max-turns",
    "prover-max-turn-seconds",
    "prover-max-total-tokens",
    "prepare-timeout-seconds",
    "demand-file",
    "definition-targets",
];
fn integer(flags: &Flags<'_>, key: &str, fallback: u64) -> Result<u64> {
    if !flags.contains_key(key) {
        return Ok(fallback);
    }
    let text = required(flags, key)?;
    text.parse::<u64>()
        .ok()
        .filter(|n| *n <= 9_007_199_254_740_991 && n.to_string() == text)
        .ok_or_else(|| format!("--{key} must be an integer"))
}
fn file(flags: &Flags<'_>, key: &str) -> Result<PathBuf> {
    io::resolve(Path::new(required(flags, key)?))
}
pub(super) fn report(
    root: &Path,
    flags: &Flags<'_>,
    verify: &impl Fn(&Path, &Path) -> Result<Vec<u8>>,
) -> Result<Value> {
    let directory = external(root, required(flags, "directory")?)?;
    let workers = integer(flags, "workers", 1)?;
    let coordination = flags.get("coordination").copied().unwrap_or("independent");
    if workers != 1 || coordination == "cooperative" {
        return Err("Use --prover-agent-team N for a Rust proof team. Legacy worker scheduling requires its pinned historical revision.".into());
    }
    let team = if flags.contains_key("prover-agent-team") {
        let capacity = integer(flags, "prover-agent-team", 0)?;
        if !(2..=8).contains(&capacity) {
            return Err("--prover-agent-team must be between 2 and 8, including the Lead".into());
        }
        Some(capacity)
    } else {
        None
    };
    let manifest_file = file(flags, "build-manifest")?;
    let manifest = verify(&manifest_file, root)?;
    if manifest.len() > 8_000_000 {
        return Err("math_runtime_file_too_large".into());
    }
    let manifest = std::str::from_utf8(&manifest)
        .map_err(|e| e.to_string())?
        .trim_start_matches('\u{feff}');
    let environment = flags.get("environment").copied().unwrap_or("mathlib");
    let (_, version, digest) = catalog::ENVS
        .iter()
        .find(|(id, _, _)| *id == environment)
        .ok_or("lean_task_environment_unavailable")?;
    if coordination != "independent" {
        return Err("--coordination must be cooperative or independent".into());
    }
    let model = flags.get("model").copied().unwrap_or("deepseek-flash");
    let effort = flags.get("effort").copied().unwrap_or("high");
    let codex = flags
        .get("codex")
        .map(|v| v.to_string())
        .or_else(|| std::env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE").ok())
        .unwrap_or_else(|| "codex".into());
    let profile = flags
        .get("profile")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("CODEX_HOME")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| std::env::home_dir().map(|p| p.join(".config/deepscientist/math-sol-codex")))
        .ok_or("Missing profile home")?;
    let challenge_id = required(flags, "challenge-id")?;
    let source = io::text(&file(flags, "challenge-file")?, 2 << 20)?;
    let task = if flags.contains_key("task-file") {
        io::text(&file(flags, "task-file")?, 64 << 10)?
    } else {
        String::new()
    };
    let pool = external(root, required(flags, "pool")?)?;
    let mut request = json!({"schema":"theorem-os.auto-library-build.v1","buildId":fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|e|e.to_string())?.trim(),
        "challengeId":challenge_id,"challengeSource":source,"task":crate::trim(&task),"environment":environment,"environmentDigest":digest,"pool":pool,"buildManifestRef":manifest_file,"buildDigest":hash(manifest),
        "planner":{"model":model,"effort":effort,"profile":io::absolute(&profile)?,"executable":codex},
        "prover":{"model":flags.get("prover-model").copied().unwrap_or(model),"effort":flags.get("prover-effort").copied().unwrap_or(effort),"executable":codex,"workers":workers,"coordination":coordination,
        "maxRunSeconds":integer(flags,"prover-max-run-seconds",3600)?,"maxTurns":integer(flags,"prover-max-turns",200)?,"maxTurnSeconds":integer(flags,"prover-max-turn-seconds",180)?,"maxTotalTokens":integer(flags,"prover-max-total-tokens",0)?,"prepareTimeoutSeconds":integer(flags,"prepare-timeout-seconds",1800)?},
        "maxModules":integer(flags,"max-modules",1)?,"maxRounds":integer(flags,"max-rounds",3)?,"maxRunSeconds":integer(flags,"max-run-seconds",7200)?,"maxTotalTokens":integer(flags,"max-total-tokens",0)?,"plannerTurnSeconds":integer(flags,"planner-turn-seconds",1800)?});
    super::harness::configure(flags, "", &mut request["planner"], &profile)?;
    let planner_profile = PathBuf::from(request["planner"]["profile"].as_str().unwrap());
    super::harness::configure(flags, "prover-", &mut request["prover"], &planner_profile)?;
    let native_manifest = serde_json::from_str::<Value>(manifest)
        .is_ok_and(|m| m["schema"] == "theorem-os.native-build-manifest.v1");
    let cli_planner = native_manifest && super::supports_sealed_responses_cli(&request["planner"]);
    if let Some(capacity) = team {
        let codex = |role: &Value| role.get("agentHarness").is_none_or(|h| h["id"] == "codex");
        if !(codex(&request["planner"]) || cli_planner) || !codex(&request["prover"]) {
            return Err(
                "--prover-agent-team requires a Codex prover and a supported native planner".into(),
            );
        }
        if !matches!(environment, "standard" | "mathlib") || !native_manifest {
            return Err("--prover-agent-team requires a manifest from theorem-os build --native-only and a standard or Mathlib 4.36 task".into());
        }
        request["prover"]["agentTeam"] = capacity.into();
    }
    super::harness::current(&request)?;
    let mut base = flags
        .contains_key("base-pack")
        .then(|| required(flags, "base-pack").and_then(pack::read))
        .transpose()?;
    if flags.contains_key("demand-file") {
        let raw = io::text(&file(flags, "demand-file")?, 4 << 20)?;
        request["demand"] = parse_root(
            "autoDemand",
            &serde_json::from_str(&raw).map_err(|e| e.to_string())?,
        )
        .ok_or("auto_library_demand_invalid")?;
    }
    if let Some(names) = flags.get("definition-targets") {
        request["definitionTargets"] = names.split(',').map(crate::trim).collect::<Vec<_>>().into();
    }
    if directory.exists() {
        return Err("auto_library_directory_exists: use a new directory".into());
    }
    if directory.starts_with(&pool) || pool.starts_with(&directory) {
        return Err("auto_library_pool_must_be_separate".into());
    }
    let config = std::env::var_os("THEOREMOS_LIBRARY_HOST_CONFIG").map(PathBuf::from);
    if let Some(config) = &config {
        if !config.is_absolute() {
            return Err("library_host_config_path_invalid".into());
        }
        if base.is_some() {
            return Err("library_host_sources_conflict".into());
        }
        let host = Host {
            config,
            workspace: &directory,
            challenge_id,
            version,
            environment,
        };
        let manifest = host.lake_manifest();
        let target = Target {
            toolchain: &format!("leanprover/lean4:v{version}"),
            lake_manifest: manifest.as_bytes(),
            runtime_digest: digest,
        };
        let effective = host_release::resolve_host(config, &directory, challenge_id, None, target)?;
        base = serde_json::from_value(effective["pack"].clone()).map_err(|e| e.to_string())?;
        request["libraryBinding"] = effective["binding"].clone();
    }
    request["basePackDigest"] = json!(base.as_ref().map(pack::Pack::digest));
    let request = parse_root("autoRequest", &request).ok_or("auto_library_request_invalid")?;
    if let Some(names) = request["definitionTargets"].as_array() {
        let regions = declarations::scan(&source, Mode::Named);
        let definitions = declarations::qualified_names(&source, &regions)
            .into_iter()
            .zip(&regions)
            .filter(|(_, r)| r.kind != "theorem")
            .map(|(n, _)| n)
            .collect::<HashSet<_>>();
        let mut seen = HashSet::new();
        if names
            .iter()
            .filter_map(Value::as_str)
            .any(|n| !seen.insert(n) || !definitions.contains(n))
        {
            return Err("auto_library_definition_target_invalid".into());
        }
    }
    if let Some(demand) = request.get("demand")
        && demand["challengeDigest"] != hash(&source)
    {
        return Err("auto_library_demand_challenge_changed".into());
    }
    if let Some(config) = config {
        host_release::registry::evidence(
            &config,
            &directory,
            "builds",
            directory.to_str().ok_or("math_path_invalid")?,
            &theoremos_lean::configuration::canonical_library_json(&request),
            true,
        )?;
    }
    let mkdir = |d: &Path, recursive| {
        fs::DirBuilder::new()
            .recursive(recursive)
            .mode(0o700)
            .create(d)
            .map_err(|e| e.to_string())
    };
    mkdir(directory.parent().ok_or("math_path_invalid")?, true)?;
    mkdir(&directory, false)?;
    if let Some(pack) = base {
        write(&directory.join("base-pack.json"), &json!(pack))?;
    }
    write(&directory.join("request.json"), &request)?;
    Ok(
        json!({"directory":directory,"buildId":request["buildId"],"challengeId":challenge_id,"environment":environment,"pool":pool,"basePackDigest":request["basePackDigest"]}),
    )
}
