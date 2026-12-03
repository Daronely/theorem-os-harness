//! Discover an installed pin without starting an elan shim or downloading Lean.
use crate::{knowledge::Result, terms::re};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
use theoremos_lean::environment::{self, Env};

pub(super) fn resolve(source: Env) -> Result<Env> {
    let home = std::env::home_dir()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let default = Path::new(&home).join(".config/deepscientist-math/math.env");
    let file = source
        .get("DEEPSCIENTIST_MATH_ENV_FILE")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default.to_str().unwrap_or(""))
        .to_owned();
    environment::resolve(source, &file, &[home])
}
pub(super) async fn tools(
    project: &Path,
    toolchain: &Value,
    env: &Env,
) -> Result<Option<(Env, Value)>> {
    let Some(pin) = toolchain.as_str().filter(|pin| {
        re!(r"^(?:leanprover/lean4:)?v?[0-9]+\.[0-9]+\.[0-9]+(?:-rc[0-9]+)?$").is_match(pin)
    }) else {
        return Ok(None);
    };
    let pin = if pin.starts_with("leanprover/") {
        pin.to_owned()
    } else {
        format!("leanprover/lean4:v{}", pin.trim_start_matches('v'))
    };
    let elan = env
        .get("ELAN_HOME")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::home_dir().unwrap_or_default().join(".elan"));
    let pinned = elan
        .join("toolchains")
        .join(pin.replace('/', "--").replace(':', "---"))
        .join("bin");
    let mut candidates = Vec::new();
    if pinned.join("lean").exists() && pinned.join("lake").exists() {
        candidates.push(pinned)
    }
    let path = env.get("PATH").and_then(Value::as_str).unwrap_or("");
    let path = std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .collect::<Vec<_>>();
    for dir in &path {
        for command in ["lean", "lake"] {
            let Ok(real) = fs::canonicalize(dir.join(command)) else {
                continue;
            };
            let Some(bin) = real.parent() else { continue };
            if real.file_name().is_some_and(|f| f == command)
                && bin.parent().is_some_and(|p| p.join("lib/lean").exists())
                && bin.join("lean").exists()
                && bin.join("lake").exists()
            {
                candidates.push(bin.to_owned())
            }
        }
    }
    let mut seen = HashSet::new();
    for bin in candidates {
        if !seen.insert(bin.clone()) {
            continue;
        }
        let mut runtime = env.clone();
        runtime.insert("ELAN_HOME".into(), json!(bin.parent()));
        runtime.insert(
            "DEEPSCIENTIST_MATH_ENV_FILE".into(),
            json!(project.join(".lake/nonexistent-knowledge-environment.env")),
        );
        runtime.insert(
            "PATH".into(),
            json!(
                std::env::join_paths(
                    std::iter::once(&bin).chain(path.iter().filter(|d| **d != bin))
                )
                .map_err(|e| e.to_string())?
                .to_string_lossy()
            ),
        );
        let runtime = resolve(runtime)?;
        let readiness = theoremos_lean::readiness_async(
            project.to_str().ok_or("math_path_invalid")?,
            &Value::Object(runtime.clone()),
            None,
        )
        .await
        .map_err(|e| e.to_string())?;
        if readiness["status"] != "ready" {
            continue;
        }
        let mut tools = Vec::new();
        for (command, key) in [("lean", "leanPath"), ("lake", "lakePath")] {
            let Some(file) = readiness[key].as_str() else {
                continue;
            };
            let file = fs::canonicalize(file).map_err(|e| e.to_string())?;
            let digest = format!(
                "{:x}",
                Sha256::digest(fs::read(&file).map_err(|e| e.to_string())?)
            );
            tools.push(json!({"command":command,"file":file,"digest":digest}));
        }
        if tools.len() == 2 {
            return Ok(Some((runtime, json!(tools))));
        }
    }
    Ok(None)
}
