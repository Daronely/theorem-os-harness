//! Compare the installed environment and frozen modules with the baseline that authorized them.
use super::{Env, Path, Result, Value, digest, history, json};
use crate::{catalog, host_release, io, packing::Git, trim};

fn blob(git: &Git<'_>, commit: &str, file: &str, limit: usize) -> Result<Vec<u8>> {
    git.bytes(
        &["--no-replace-objects", "show", &format!("{commit}:{file}")],
        limit,
        "lean_eval_library_seed_unavailable",
    )
}
fn historical(receipt: &Value, project: &Path, relative: &str, env: &Env) -> Result<()> {
    let root = receipt["verifierProjectRoot"]
        .as_str()
        .ok_or("lean_eval_historical_receipt_invalid")?;
    if receipt["leaderboardSource"] != history::CREDITS {
        return Err("lean_eval_historical_receipt_invalid".into());
    }
    let name = relative
        .strip_prefix("generated/")
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        .ok_or("lean_eval_historical_source_identity_changed")?;
    let git = Git::new(root.into(), env)?;
    let lock = format!("{relative}/lake-manifest.json");
    let conflict = git.read(
        &[
            "--no-replace-objects",
            "ls-tree",
            "--name-only",
            history::COMMIT,
            "--",
            &lock,
            &format!("{relative}/lakefile.lean"),
        ],
        4096,
        "lean_eval_historical_source_identity_changed",
    )?;
    if !trim(&conflict).is_empty() {
        return Err("lean_eval_historical_project_configuration_changed".into());
    }
    let text = |f: &str| -> Result<String> {
        Ok(String::from_utf8_lossy(&blob(&git, history::COMMIT, f, 2 << 20)?).into_owned())
    };
    let lakefile = text(&format!("{relative}/lakefile.toml"))?;
    let toolchain = text(&format!("{relative}/lean-toolchain"))?;
    let manifest = history::manifest(&text("lake-manifest.json")?, &lakefile, &toolchain)?;
    let value: Value = serde_json::from_str(&manifest).map_err(|e| e.to_string())?;
    if value["name"] != name {
        return Err("lean_eval_historical_project_identity_changed".into());
    }
    for (file, expected) in [
        ("lakefile.toml", lakefile),
        ("lean-toolchain", toolchain),
        ("lake-manifest.json", manifest),
    ] {
        let path = project.join(file);
        io::canonical(&path)?;
        if io::bytes(&path, 2 << 20)? != expected.as_bytes() {
            return Err("lean_eval_historical_configuration_changed".into());
        }
    }
    Ok(())
}
pub(super) fn check(receipt: &Value, workspace: &Path, project: &Path, env: &Env) -> Result<()> {
    let relative = project
        .strip_prefix(workspace)
        .map_err(|_| "math_path_invalid")?
        .to_str()
        .ok_or("math_path_invalid")?;
    if receipt.get("benchmarkProfile").is_some() {
        historical(receipt, project, relative, env)?;
    }
    let git = Git::new(
        workspace.to_str().ok_or("math_path_invalid")?.to_owned(),
        env,
    )?;
    let base = git.read(
        &[
            "--no-replace-objects",
            "rev-list",
            "--max-parents=0",
            "HEAD",
        ],
        8 << 20,
        "lean_eval_library_seed_invalid",
    )?;
    let base = trim(&base);
    if base.len() != 40 || !catalog::hex(base) {
        return Err("lean_eval_library_seed_invalid".into());
    }
    let message = git.read(
        &["--no-replace-objects", "show", "-s", "--format=%B", base],
        8 << 20,
        "lean_eval_library_seed_invalid",
    )?;
    let binding = &receipt["libraryBinding"];
    let config = env.get("THEOREMOS_LIBRARY_HOST_CONFIG");
    if let Some(path) = config
        && !Path::new(path).is_absolute()
    {
        return Err("library_host_config_path_invalid".into());
    }
    if let Some(encoded) = trim(&message).strip_prefix("Public Lean-Eval solver baseline\n\n") {
        let mut seed = json!({"problemId":receipt["problemId"],"benchmarkCommit":receipt["benchmarkCommit"],"libraryPack":receipt["libraryPack"],"libraryBinding":binding});
        if let Some(profile) = receipt.get("benchmarkProfile") {
            seed["benchmarkProfile"] = profile.clone();
        }
        if encoded != catalog::canonical(seed) {
            return Err("lean_eval_library_binding_changed".into());
        }
    } else if !binding.is_null() || config.is_some() {
        return Err("lean_eval_library_seed_missing".into());
    }
    if binding.is_null() && config.is_none() {
        return Ok(());
    }
    let frozen =
        |file: &str, limit: usize| blob(&git, base, &format!("{relative}/{file}"), limit + 1);
    let installed = |file: &str, limit: usize| {
        let path = project.join(file);
        io::canonical(&path)?;
        io::bytes(&path, limit)
    };
    let lock = frozen("lake-manifest.json", 2 << 20)?;
    let lock_hash = host_release::lock_digest(&lock)?;
    let pin = frozen("lean-toolchain", 2 << 20)?;
    let pin = String::from_utf8_lossy(&pin);
    let toolchain = trim(&pin);
    if trim(&String::from_utf8_lossy(&installed(
        "lean-toolchain",
        2 << 20,
    )?)) != toolchain
        || host_release::lock_digest(&installed("lake-manifest.json", 2 << 20)?)? != lock_hash
    {
        return Err("library_host_dependency_mismatch".into());
    }
    for name in [
        "lean-toolchain",
        "lake-manifest.json",
        "lakefile.toml",
        "lakefile.lean",
    ] {
        if receipt["trustedFiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == name)
            && installed(name, 2 << 20)? != frozen(name, 2 << 20)?
        {
            return Err("library_knowledge_configuration_changed".into());
        }
    }
    if let Some(config) = config {
        let runtime_digest = digest(catalog::canonical(
            json!({"toolchain":toolchain,"dependencyLockSha256":lock_hash}),
        ));
        let target = host_release::Target {
            toolchain,
            lake_manifest: &lock,
            runtime_digest: &runtime_digest,
        };
        let effective = host_release::resolve_host(
            Path::new(config),
            workspace,
            receipt["problemId"].as_str().unwrap(),
            receipt["benchmarkCommit"].as_str(),
            target,
        )?;
        if *binding != effective["binding"] {
            return Err("library_host_binding_changed".into());
        }
    } else if binding.get("hostConfiguration").is_some() {
        return Err("library_host_binding_changed".into());
    }
    if binding["effectivePackDigest"]
        != receipt["libraryPack"]["digest"]
            .as_str()
            .unwrap_or(&digest("null"))
    {
        return Err("lean_eval_library_binding_changed".into());
    }
    let mut files: Vec<_> = receipt["libraryPack"]["files"]
        .as_object()
        .into_iter()
        .flat_map(|v| v.iter())
        .collect();
    files.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let modules:Vec<_>=files.iter().map(|(file,hash)|json!({"file":file,"module":crate::author::pack::import_name(file),"sha256":hash})).collect();
    if binding["moduleSetSha256"] != digest(catalog::canonical(json!(modules))) {
        return Err("lean_eval_library_module_set_changed".into());
    }
    let mut owned: Vec<_> = receipt["solverOwnedFiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| catalog::module_file(s))
        .collect();
    owned.sort_unstable();
    if owned.iter().copied().ne(files.iter().map(|v| v.0.as_str())) {
        return Err("lean_eval_library_binding_changed".into());
    }
    for (name, hash) in files {
        if *hash != digest(frozen(name, 4 << 20)?) || *hash != digest(installed(name, 4 << 20)?) {
            return Err("lean_eval_library_binding_changed".into());
        }
    }
    Ok(())
}
