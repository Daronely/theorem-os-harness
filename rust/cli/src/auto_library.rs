//! Run native Auto build transitions and hand active sessions to the package's Bun host.
mod replay;
use crate::{build, edit};
use serde_json::{Value, json};
use std::{os::unix::process::CommandExt, path::Path, process::Command};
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
        build::verify_manifest(file, root).map_err(|e| e.to_string())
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

pub fn run(args: &[String]) -> Result<u8, String> {
    let root = build::root(None).map_err(|e| e.to_string())?;
    if let Some(directory) = auto::cli::replay_directory(args, &root)? {
        return replay::run(&root, &directory);
    }
    if let Some(directory) = auto::cli::session_directory(args, &root)?
        && directory
            .join("state.json")
            .try_exists()
            .map_err(|e| e.to_string())?
    {
        let lock = edit::Lease::acquire(&directory, "run.lock").map_err(|e| e.to_string())?;
        if let Some(summary) = auto::build::terminal(&directory, &|file| {
            build::verify_manifest(file, &root).map_err(|e| e.to_string())
        })? {
            lock.held().map_err(|e| e.to_string())?;
            println!("{}", serde_json::to_string_pretty(&summary).unwrap());
            return Ok(if summary["status"] == "exhausted" {
                2
            } else {
                0
            });
        }
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = Command::new("bun");
    if std::env::var_os("CODEX_HOME").is_none_or(|p| p.is_empty())
        && let Some(home) = std::env::home_dir()
    {
        cmd.env(
            "CODEX_HOME",
            home.join(".config/deepscientist/math-sol-codex"),
        );
    }
    let error = cmd
        .arg(root.join("scripts/mathematics/autoLibrary.ts"))
        .arg("__native")
        .arg(exe)
        .args(args)
        .exec();
    Err(format!("Cannot start Auto library session host: {error}"))
}
