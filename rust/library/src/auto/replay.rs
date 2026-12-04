//! Use ordinary Auto build preparation, pack selection and task bootstrap for the offline preset.
use super::{Result, cli::Flags, inspect::validate_request, pack, prepare, read_pool, s, usage};
use crate::{io, lean_task};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

pub fn prepare_build(
    root: &Path,
    directory: &Path,
    manifest: &Path,
    input: &Value,
    verify: &impl Fn(&Path, &Path) -> Result<Vec<u8>>,
) -> Result<()> {
    let string = |p: &Path| {
        p.to_str()
            .map(str::to_owned)
            .ok_or_else(|| "math_path_invalid".to_owned())
    };
    // The normal prepare command reads the challenge and pack from files. They live only until the request is frozen.
    let temp = tempfile::Builder::new()
        .prefix(".replay-")
        .tempdir_in(directory)
        .map_err(|e| e.to_string())?;
    let challenge = temp.path().join("challenge.lean");
    let base = temp.path().join("base.json");
    let task = temp.path().join("task.md");
    fs::write(
        &challenge,
        input["source"]
            .as_str()
            .ok_or("auto_library_replay_source_missing")?,
    )
    .map_err(|e| e.to_string())?;
    fs::write(
        &task,
        input["task"]
            .as_str()
            .ok_or("auto_library_replay_task_missing")?,
    )
    .map_err(|e| e.to_string())?;
    super::cli::write(&base, &input["base"])?;
    let paths = [
        ("directory", string(&directory.join("build"))?),
        ("pool", string(&directory.join("pool"))?),
        ("profile", string(&directory.join("no-profile"))?),
        ("build-manifest", string(manifest)?),
        ("challenge-file", string(&challenge)?),
        ("task-file", string(&task)?),
        ("base-pack", string(&base)?),
    ];
    let mut flags = Flags::from([
        ("challenge-id", "replay/quadruple"),
        ("environment", "standard"),
        ("model", "preset-replay"),
        ("effort", "none"),
        ("codex", "preset-replay"),
        ("prover-max-run-seconds", "300"),
        ("prover-max-turns", "3"),
        ("prover-max-turn-seconds", "120"),
        ("prepare-timeout-seconds", "600"),
        ("max-modules", "2"),
        ("max-rounds", "4"),
        ("max-run-seconds", "0"),
        ("planner-turn-seconds", "0"),
    ]);
    flags.extend(paths.iter().map(|(key, v)| (*key, v.as_str())));
    prepare::report(root, &flags, verify)?;
    Ok(())
}

pub fn destination(directory: &Path) -> Result<Value> {
    let build = validate_request(&directory.join("build"))?;
    let request = &build.value;
    let selection = pack::select(
        &read_pool(Path::new(s(&request["pool"])))?,
        build.base,
        s(&request["challengeSource"]),
        s(&request["environmentDigest"]),
        None,
    )?;
    let destination = directory.join("destination");
    io::canonical(&destination)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&destination)
        .map_err(|e| e.to_string())?;
    let task = s(&request["task"]);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination.join("task.md"))
        .and_then(|mut f| writeln!(f, "{task}"))
        .map_err(|e| e.to_string())?;
    let mut input = json!({"source": request["challengeSource"], "task": task, "environment": request["environment"]});
    if let Some(pack) = selection.pack {
        input["libraryPack"] = json!(pack);
    }
    lean_task::bootstrap(
        &destination.join("workspace"),
        &input,
        &std::env::vars().collect(),
        None,
    )?;
    Ok(json!(selection.included))
}

pub fn destination_usage(directory: &Path) -> Result<Value> {
    let build = validate_request(&directory.join("build"))?;
    usage::report(
        &read_pool(Path::new(s(&build.value["pool"])))?,
        &directory.join("destination/result.json.runtime/state.json"),
        false,
    )
}
