//! Run and replay automatic library builds.
mod replay;
mod workflow;
use crate::{build, edit};
use serde_json::{Value, json};
use std::path::Path;
use theoremos_library::auto;

fn pool_operation(op: &str, directory: &Path, input: &Value) -> Result<Value, String> {
    let pool = auto::pool::Pool::for_build(directory, input)?;
    if op == "taken" {
        return Ok(json!(pool.taken()?));
    }
    pool.ensure()?;
    for attempt in 0..=200 {
        let lease = match edit::Lease::acquire(&pool.directory, "pool.lock") {
            Ok(lease) => lease,
            Err(e) if e.to_string() == "math_runtime_lease_busy" && attempt < 200 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        let result = if op == "reserve" {
            json!(pool.reserve(input["name"].as_str().ok_or("auto_library_name_invalid")?)?)
        } else {
            pool.publish(directory, input)?;
            Value::Null
        };
        lease.held().map_err(|e| e.to_string())?;
        return Ok(result);
    }
    Err("math_runtime_lease_busy".into())
}

fn prepare_replay(directory: &Path, input: &Value) -> Result<Value, String> {
    use std::os::unix::fs::DirBuilderExt;
    let root = build::root(input["root"].as_str()).map_err(|e| e.to_string())?;
    let directory = build::resolve(directory).map_err(|e| e.to_string())?;
    build::canonical(&directory).map_err(|e| e.to_string())?;
    if directory.starts_with(&root) || root.starts_with(&directory) {
        return Err("Keep auto-library directories outside the source repository.".into());
    }
    let mkdir = |path: &Path, parents| {
        std::fs::DirBuilder::new()
            .recursive(parents)
            .mode(0o700)
            .create(path)
    };
    mkdir(directory.parent().ok_or("math_path_invalid")?, true).map_err(|e| e.to_string())?;
    mkdir(&directory, false).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "Replay directory already exists; use a new directory.".to_owned()
        } else {
            e.to_string()
        }
    })?;
    let manifest = build::build(&[
        "--native-only".into(),
        "--root".into(),
        root.to_str().ok_or("math_path_invalid")?.into(),
        "--state-root".into(),
        directory
            .join("builds")
            .to_str()
            .ok_or("math_path_invalid")?
            .into(),
    ])
    .map_err(|e| e.to_string())?;
    let file = manifest["buildManifestRef"]
        .as_str()
        .ok_or("math_build_manifest_invalid")?;
    auto::replay::prepare_build(&root, &directory, Path::new(file), input, &|file, root| {
        build::verify_solver_manifest(file, root).map_err(|e| e.to_string())
    })?;
    Ok(json!(file))
}

pub fn operation(args: &[String]) -> Result<(), String> {
    let [operation, directory] = args else {
        return Err("Invalid Auto library operation".into());
    };
    let input = serde_json::from_reader(std::io::stdin().lock()).map_err(|e| e.to_string())?;
    let result = match operation.as_str() {
        "replay-plan" => replay::plan(&input)?,
        "replay-round" => replay::round(Path::new(directory), &input)?,
        "extract" => {
            theoremos_library::packing::build("extract", input, &std::env::vars().collect())?
        }
        "bootstrap-task" => {
            let workspace = input["workspace"].as_str().ok_or("math_path_invalid")?;
            theoremos_library::lean_task::bootstrap(
                Path::new(workspace),
                &input["task"],
                &std::env::vars().collect(),
                None,
            )?
        }
        "taken" | "reserve" | "publish" => pool_operation(operation, Path::new(directory), &input)?,
        _ => auto::build::operation(operation, Path::new(directory), input)?,
    };
    serde_json::to_writer(std::io::stdout().lock(), &result).map_err(|e| e.to_string())?;
    Ok(())
}

fn supports_runtime(request: &Value) -> bool {
    let environment = request["environment"].as_str();
    let manifest = request["buildManifestRef"].as_str().map(Path::new);
    let native_manifest = manifest.is_some_and(build::is_native_manifest);
    let prover = &request["prover"];
    let planner = &request["planner"];
    (crate::role_host::supports(planner, native_manifest)
        || (native_manifest && crate::role_host::cli_harness::supports(planner)))
        && prover["workers"] == 1
        && prover["coordination"] == "independent"
        && (prover.get("agentTeam").is_none() || native_manifest)
        && prover
            .get("agentHarness")
            .is_none_or(|harness| harness["id"] == "codex")
        && (environment == Some("standard") || environment == Some("mathlib") && native_manifest)
}

/// Keep unsupported historical role and proof configurations on their existing packaged host.
pub fn supports(args: &[String]) -> bool {
    let Ok(root) = build::native_root() else {
        return true;
    };
    let Ok(Some(directory)) = auto::cli::session_directory(args, &root) else {
        return true;
    };
    if auto::build::state(&directory).is_ok_and(|state| {
        state.is_some_and(|state| {
            matches!(
                state["status"].as_str(),
                Some("built" | "none" | "exhausted")
            )
        })
    }) {
        return true;
    }
    let Ok(bytes) = edit::read(&directory.join("request.json"), 8 << 20) else {
        return true;
    };
    serde_json::from_slice::<Value>(&bytes).is_ok_and(|request| {
        request["prover"].get("agentTeam").is_some() || supports_runtime(&request)
    })
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let root = build::native_root().map_err(|e| e.to_string())?;
    if let Some(directory) = auto::cli::replay_directory(args, &root)? {
        return replay::run(&root, &directory);
    }
    let directory =
        auto::cli::session_directory(args, &root)?.ok_or("auto_library_directory_required")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let summary = runtime.block_on(workflow::run(&root, &directory, None))?;
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    Ok(match summary["status"].as_str() {
        Some("exhausted") => 2,
        Some("stopped") => 1,
        _ => 0,
    })
}
