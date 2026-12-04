use super::{Checks, Options, access, executable, probe};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub(super) async fn checks(
    checks: &mut Checks,
    options: &Options,
    lean: Option<&Path>,
    cwd: &Path,
    env: &Value,
) {
    let trusted = env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
        .as_str()
        .unwrap_or("");
    for (i, root) in trusted.split(':').filter(|s| !s.is_empty()).enumerate() {
        let path = Path::new(root);
        checks.outcome(&format!("cache-{i}"),access(path,libc::R_OK|libc::X_OK) && path.is_dir(),
            &format!("Configured dependency cache is accessible: {root}"),&format!("Configured dependency cache is unavailable: {root}"),"Correct DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS. The startup preflight checks package versions.");
    }
    let Some(project) = &options.project else {
        if options.prepare {
            checks.add(
                "project-image",
                "fail",
                "--prepare requires --project DIR.",
                None,
            );
        }
        checks.add("project-toolchain","warn","No project selected; the required Lean version and dependencies have not been checked.",Some("Run doctor --project /absolute/path/to/lean-project, then the problem startup preflight."));
        return;
    };
    if inspect(checks, Path::new(project), lean, cwd, env, trusted, options)
        .await
        .is_err()
    {
        checks.add(
            "project-toolchain",
            "fail",
            "The Lean project or its lean-toolchain file is unavailable.",
            Some("Pass --project with the Lean project directory containing lean-toolchain."),
        );
    }
}
async fn inspect(
    checks: &mut Checks,
    project: &Path,
    lean: Option<&Path>,
    cwd: &Path,
    env: &Value,
    trusted: &str,
    options: &Options,
) -> Result<(), ()> {
    let project = project.canonicalize().map_err(|_| ())?;
    let pin = fs::read_to_string(project.join("lean-toolchain")).map_err(|_| ())?;
    let elan = executable("elan", env);
    let shim = lean
        .and_then(|lean| lean.canonicalize().ok())
        .is_some_and(|lean| {
            lean.file_name().is_some_and(|n| n == "elan")
                || elan.as_ref().and_then(|e| e.canonicalize().ok()).as_ref() == Some(&lean)
        });
    let installed = if let Some(elan) = elan {
        probe(&elan, &["toolchain", "list"], cwd, env, 5).await
    } else {
        Value::Null
    };
    if shim
        && !(installed["exitCode"] == 0
            && installed["stdout"]
                .as_str()
                .unwrap_or("")
                .lines()
                .any(|l| l.split(char::is_whitespace).next() == Some(pin.trim())))
    {
        checks.add(
            "project-toolchain",
            "fail",
            "The project toolchain is not confirmed as installed.",
            Some(&format!(
                "Install the toolchain named in {} before checking it.",
                project.join("lean-toolchain").display()
            )),
        );
    } else if lean.is_some() {
        let readiness =
            theoremos_lean::readiness_async(project.to_str().ok_or(())?, env, Some(5000))
                .await
                .map_err(|_| ())?;
        checks.outcome("project-toolchain",readiness["status"]=="ready",&format!("Pinned Lean compiler is available: {}",readiness["toolchain"].as_str().unwrap_or("")),"The pinned Lean compiler is unavailable or has the wrong version.","Check lean-toolchain, PATH and ELAN_HOME. Run the problem startup preflight for full diagnostics.");
    }
    let manifest = project.join("lake-manifest.json");
    let manifest: Value = if manifest.exists() {
        serde_json::from_slice(&fs::read(manifest).map_err(|_| ())?).map_err(|_| ())?
    } else {
        json!({})
    };
    let required = manifest["packages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if let Some(packages) = theoremos_lean::packages::verified_cache(&project, &project, trusted) {
        checks.add(
            "project-dependencies",
            "pass",
            format!("Pinned package revisions match: {}", packages.display()),
            None,
        );
        if options.prepare && lean.is_some() && !checks.0.iter().any(|c| c["status"] == "fail") {
            let default = format!("/var/tmp/theoremos-proof-environments-{}", unsafe {
                libc::getuid()
            });
            let cache = options
                .cache_dir
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&default);
            match theoremos_lean::image::warm(&project, &packages, Path::new(cache), env).await {
                Ok(stats) => checks.add(
                    "project-image",
                    "pass",
                    format!(
                        "Immutable dependency image verified: {} files, {} bytes.",
                        stats["files"], stats["bytes"]
                    ),
                    None,
                ),
                Err(reason) => checks.add(
                    "project-image",
                    "fail",
                    reason,
                    Some("Check FUSE permissions, squashfs tools and disk capacity."),
                ),
            }
        }
    } else if required.is_empty() {
        checks.add(
            "project-dependencies",
            "pass",
            "No external packages required.",
            None,
        );
    } else {
        let pins = required
            .iter()
            .map(|p| {
                format!(
                    "{}@{}",
                    p["name"].as_str().unwrap_or("undefined"),
                    p["rev"].as_str().unwrap_or("path")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        checks.add(
            "project-dependencies",
            "fail",
            "No dependency cache matches every package in the project manifest.",
            Some(&format!(
                "Prepare the complete pinned cache, including: {pins}."
            )),
        );
    }
    Ok(())
}
