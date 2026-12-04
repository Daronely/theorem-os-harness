//! Bind explicit builtin planner and prover profiles to their configuration and executable.
use super::{Result, cli::Flags};
use crate::{catalog::hash, io, terms::re};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::Read,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;

pub(super) fn executable(command: &str) -> Option<PathBuf> {
    let paths: Vec<_> = if command.contains('/') {
        vec![io::absolute(Path::new(command)).ok()?]
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(command))
            .collect()
    };
    paths
        .into_iter()
        .find(|path| {
            let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
                return false;
            };
            path.is_file() && unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 }
        })
        .and_then(|p| p.canonicalize().ok())
}
fn executable_digest(file: &Path) -> Result<String> {
    let mut fd = File::open(file).map_err(|e| e.to_string())?;
    let stat = || -> Result<_> {
        let m = fs::metadata(file).map_err(|e| e.to_string())?;
        Ok((
            m.dev(),
            m.ino(),
            m.len(),
            m.mode(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        ))
    };
    let start = stat()?;
    let handle = fd.metadata().map_err(|e| e.to_string())?;
    if !handle.is_file() || (handle.dev(), handle.ino()) != (start.0, start.1) {
        return Err("math_harness_identity_changed".into());
    }
    let mut sha = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        let n = fd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        sha.update(&buf[..n]);
    }
    if start != stat()? {
        return Err("math_harness_identity_changed".into());
    }
    Ok(format!("{:x}", sha.finalize()))
}

pub(super) fn binding(id: &str, command: &str, profile: &Path, model: &str) -> Result<Value> {
    let exe =
        executable(command).ok_or_else(|| format!("math_harness_executable_unavailable:{id}"))?;
    io::canonical(profile)?;
    if !profile.is_dir() {
        return Err("math_harness_profile_invalid".into());
    }
    let cli = (id == "cli")
        .then(|| super::cli_profile::config(profile))
        .transpose()?;
    let filename = match id {
        "codex" => "config.toml",
        "claude-code" => "settings.json",
        "opencode" => "opencode.json",
        "cli" => "cli.json",
        _ => return Err("invalid --harness".into()),
    };
    let mut configuration = Vec::new();
    let mut primary = None;
    for name in std::iter::once(filename).chain(cli.iter().flat_map(|cfg| {
        crate::knowledge::archive::arr(&cfg["configurationFiles"])
            .iter()
            .map(super::s)
    })) {
        let file = io::absolute(&profile.join(name))?;
        io::canonical(&file)?;
        let bytes = file
            .exists()
            .then(|| fs::read(&file).map_err(|e| e.to_string()))
            .transpose()?;
        configuration.push(json!({"name":name,"sha256":bytes.as_deref().map(|b|format!("{:x}",Sha256::digest(b)))}));
        if name == "opencode.json" {
            primary = bytes;
        }
    }
    let mut names = BTreeSet::<&str>::new();
    let text;
    if matches!(id, "opencode" | "claude-code") {
        names.insert("ANTHROPIC_BASE_URL");
    }
    if id == "opencode" {
        names.insert("OPENAI_BASE_URL");
        let data: Value = serde_json::from_slice(primary.as_deref().unwrap_or_default())
            .map_err(|e| e.to_string())?;
        let provider = &data["provider"];
        let selected = provider.get(model.split('/').next().unwrap());
        text = if model.is_empty() {
            provider.to_string()
        } else {
            selected.map(Value::to_string).unwrap_or_default()
        };
        if re!(r"\{file:[^}]*\}").is_match(&text) {
            return Err("math_opencode_file_configuration_unsupported".into());
        }
        for key in re!(r"\{env:([A-Za-z_][A-Za-z0-9_]*)\}").captures_iter(&text) {
            let key = key.get(1).unwrap().as_str();
            if re!(r"^(?:TMPDIR|TMP|TEMP|XDG_.+|OPENCODE_.+|CLAUDE_.+)$").is_match(key) {
                return Err("math_harness_runtime_environment_reference_unsupported".into());
            }
            if !re!(r"(?i)API[_-]?KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL|PRIVATE[_-]?KEY")
                .is_match(key)
            {
                names.insert(key);
            }
        }
    }
    if let Some(cli) = &cli {
        for key in crate::knowledge::archive::arr(&cli["inheritEnvironment"])
            .iter()
            .map(super::s)
        {
            if key != super::s(&cli["sealedRole"]["provider"]["apiKeyEnvironment"])
                && !re!(r"(?i)API[_-]?KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL|PRIVATE[_-]?KEY")
                    .is_match(key)
            {
                names.insert(key);
            }
        }
    }
    let endpoints = Value::Object(
        names
            .into_iter()
            .map(|name| (name.into(), json!(std::env::var(name).ok())))
            .collect(),
    );
    let mut identity = json!({"configuration":configuration,"endpoints":endpoints});
    if let Some(runtime) = cli.as_ref().and_then(|c| c["sealedRole"].get("runtime")) {
        identity["sealedRuntime"] = super::cli_profile::runtime(&exe, runtime)?;
    }
    Ok(
        json!({"id":id,"executable":exe,"executableDigest":executable_digest(&exe)?,"profile":profile,"configurationDigest":hash(&canonical_json(&identity))}),
    )
}
pub(super) fn configure(
    flags: &Flags<'_>,
    prefix: &str,
    config: &mut Value,
    profile: &Path,
) -> Result<()> {
    let get = |name: &str| flags.get(format!("{prefix}{name}").as_str()).copied();
    if ["harness", "harness-executable", "harness-profile"]
        .iter()
        .all(|k| get(k).is_none())
    {
        return Ok(());
    }
    let id = get("harness").unwrap_or("codex");
    if !matches!(id, "codex" | "claude-code" | "opencode" | "cli") {
        return Err("invalid --harness".into());
    }
    let codex = prefix
        .is_empty()
        .then(|| flags.get("codex").copied())
        .flatten()
        .filter(|v| !v.is_empty());
    let selected = get("harness-executable");
    if codex.is_some() && id != "codex" {
        return Err("--codex requires --harness codex".into());
    }
    if codex
        .zip(selected)
        .is_some_and(|(a, b)| !b.is_empty() && a != b)
    {
        return Err("conflicting --codex and --harness-executable".into());
    }
    if id != "codex" && !flags.contains_key("model") && get("model").is_none() {
        return Err(format!("--model is required for --harness {id}"));
    }
    let explicit = get("harness-profile").or_else(|| {
        prefix
            .is_empty()
            .then(|| flags.get("profile").copied())
            .flatten()
    });
    if id != "codex" && explicit.is_none_or(str::is_empty) {
        return Err(format!("--harness-profile is required for --harness {id}"));
    }
    let profile = io::absolute(explicit.map(Path::new).unwrap_or(profile))?;
    let cli = (id == "cli")
        .then(|| super::cli_profile::config(&profile))
        .transpose()?;
    if prefix.is_empty() && cli.as_ref().is_some_and(|c| c.get("sealedRole").is_none()) {
        return Err("math_cli_sealed_role_configuration_required".into());
    }
    let command = selected.unwrap_or(match id {
        "cli" => super::s(&cli.as_ref().unwrap()["executable"]),
        "claude-code" => "claude",
        "opencode" => "opencode",
        _ => config["executable"].as_str().unwrap_or(""),
    });
    let bound = binding(
        id,
        command,
        &profile,
        config["model"].as_str().unwrap_or_default(),
    )?;
    config["executable"] = bound["executable"].clone();
    if prefix.is_empty() {
        config["profile"] = bound["profile"].clone();
    }
    config["agentHarness"] = bound;
    Ok(())
}

pub(super) fn current(request: &Value) -> Result<()> {
    for role in ["planner", "prover"] {
        let config = &request[role];
        let Some(expected) = config.get("agentHarness") else {
            continue;
        };
        let profile = Path::new(
            expected["profile"]
                .as_str()
                .ok_or("math_workflow_harness_binding_mismatch")?,
        );
        if config["executable"] != expected["executable"]
            || role == "planner" && config["profile"] != expected["profile"]
        {
            return Err("math_workflow_harness_binding_mismatch".into());
        }
        let actual = binding(
            expected["id"].as_str().unwrap_or(""),
            expected["executable"].as_str().unwrap_or(""),
            profile,
            config["model"].as_str().unwrap_or(""),
        )?;
        if actual != *expected {
            return Err("math_harness_identity_changed".into());
        }
    }
    Ok(())
}
