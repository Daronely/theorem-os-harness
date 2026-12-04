//! Public addition tutorial: freeze a new case, run it, or replay the two published candidates.
use crate::{
    build,
    edit::{self, Lease},
    research_owner, run, startup,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, DirBuilder, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TUTORIAL: &str = include_str!("startup/tutorial.json");
const TASK: &str = "Prove both original natural-number addition targets in generated/addition/Submission.lean. Preserve their declarations and all protected files. Use Lean feedback to repair your proofs.\n";
const HELP: &str = "theorem-os example prepare|check|solve|resume|replay --dir DIR [--model MODEL] [--effort LEVEL] [--codex FILE]\nprepare freezes a new tutorial. Add --agent-team N to prepare a native Codex team (2 to 8 agents, including the Lead). The saved --max-turns, --max-total-tokens and --no-explanations settings apply to later runs. Installed packages use a native build automatically. In a source checkout, use --native-only for the default Sub2API or a simple Responses profile, with explanations disabled.\ncheck preflights the prepared case. solve starts it. resume continues an existing run, including a preceding check.\nreplay checks a published failing candidate and its repair with the Lean kernel in a new directory, without a provider.";
fn durable(path: &Path, v: &Value) -> Result<()> {
    build::canonical(path)?;
    let parent = path.parent().ok_or("math_path_invalid")?;
    let mut f = tempfile::NamedTempFile::new_in(parent)?;
    let mut sorted = v.clone();
    sorted.sort_all_objects();
    f.write_all(&serde_json::to_vec(&sorted)?)?;
    f.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
fn json_file(path: &Path) -> Result<Value> {
    build::canonical(path)?;
    Ok(serde_json::from_slice(&edit::read(path, u64::MAX)?)?)
}
fn create(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}
struct Request {
    action: String,
    options: HashMap<String, String>,
}
impl Request {
    fn parse(args: &[String]) -> Result<Self> {
        let mut action = None;
        let mut options = HashMap::new();
        let mut tokens = args.iter();
        while let Some(arg) = tokens.next() {
            if let Some(raw) = arg.strip_prefix("--") {
                let (key, inline) = raw
                    .split_once('=')
                    .map_or((raw, None), |(k, v)| (k, Some(v)));
                let value = match key {
                    "native-only" | "no-explanations" if inline.is_none() => "true",
                    "dir" | "model" | "effort" | "codex" | "component" | "workers"
                    | "agent-team" | "max-turns" | "max-total-tokens" => inline
                        .or_else(|| tokens.next().map(String::as_str))
                        .filter(|v| !v.starts_with("--"))
                        .ok_or_else(|| format!("--{key} requires a value"))?,
                    _ => return Err(format!("Unknown example option: --{key}").into()),
                };
                options.insert(key.to_owned(), value.to_owned());
            } else if action.replace(arg.clone()).is_some() {
                return Err(HELP.into());
            }
        }
        let action = action
            .filter(|a| {
                matches!(
                    a.as_str(),
                    "prepare" | "check" | "solve" | "resume" | "replay"
                )
            })
            .ok_or(HELP)?;
        if options.get("dir").is_none_or(|s| s.trim().is_empty()) {
            return Err(HELP.into());
        }
        for key in [
            "agent-team",
            "native-only",
            "max-turns",
            "max-total-tokens",
            "no-explanations",
        ] {
            if action != "prepare" && options.contains_key(key) {
                return Err(format!("Set --{key} on example prepare.").into());
            }
        }
        Ok(Self { action, options })
    }
}
async fn git(workspace: &Path, args: &[&str]) -> Result<()> {
    let env = std::env::vars().collect();
    let arguments = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let out = theoremos_solver::git::run(
        workspace.to_str().ok_or("math_path_invalid")?,
        &arguments,
        &env,
        &[],
        8000,
        Duration::from_secs(30),
    )
    .await;
    if !out.status.is_some_and(|s| s.success()) || out.error.is_some() {
        return Err(format!(
            "Example Git failed: {}",
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(())
}
fn bootstrap(dir: &Path) -> Result<()> {
    let reference: Value = serde_json::from_str(TUTORIAL)?;
    let workspace = dir.join("workspace");
    let project = workspace.join(reference["problem"]["projectRelative"].as_str().unwrap());
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&project)?;
    for (name, source) in reference["sources"].as_object().unwrap() {
        create(&project.join(name), source.as_str().unwrap().as_bytes())?
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            git(&workspace, &["init", "--quiet"]).await?;
            git(&workspace, &["add", "--", "generated"]).await?;
            git(
                &workspace,
                &[
                    "-c",
                    "user.name=TheoremOS",
                    "-c",
                    "user.email=theoremos@localhost",
                    "commit",
                    "--no-gpg-sign",
                    "--quiet",
                    "-m",
                    "Prepare the addition tutorial",
                ],
            )
            .await
        })?;
    OpenOptions::new()
        .append(true)
        .open(workspace.join(".git/info/exclude"))?
        .write_all(b"\n/active-problem.json\n**/.lake/\n")?;
    let mut receipt = reference["receipt"].clone();
    let receipt_file = workspace.join("active-problem.json");
    receipt["workspaceRoot"] = json!(workspace);
    receipt["projectRoot"] = json!(project);
    receipt["activeProblemPath"] = json!(receipt_file);
    durable(&receipt_file, &receipt)?;
    create(&dir.join("task.md"), TASK.as_bytes())?;
    Ok(())
}
fn limit(value: &str, key: &str) -> Result<u64> {
    let error = || format!("invalid --{key}: use a nonnegative integer");
    let n = value.trim().parse::<f64>().map_err(|_| error())?;
    if !(0.0..=9_007_199_254_740_991.).contains(&n) || n.fract() != 0. {
        return Err(error().into());
    }
    Ok(n as u64)
}
fn prepare(dir: &Path, req: &Request, root: &Path, native: bool) -> Result<()> {
    let replay = req.action == "replay";
    let opt = &req.options;
    let mut config = json!({"schema":"theorem-os.example-case.v1","mode":if replay {"replay"} else {"model"},"workers":1,
        "model":opt.get("model").map(String::as_str).filter(|s|!s.is_empty()).unwrap_or("deepseek-flash"),
        "effort":opt.get("effort").map(String::as_str).filter(|s|!s.is_empty()).unwrap_or("high")});
    if opt.contains_key("component")
        || opt
            .get("workers")
            .is_some_and(|s| limit(s, "workers").ok() != Some(1))
    {
        return Err("Prepare cooperative or custom-component examples from their pinned historical TheoremOS revision.".into());
    }
    if replay
        && ["model", "effort", "codex"]
            .iter()
            .any(|k| opt.contains_key(*k))
    {
        return Err("Replay uses preset candidates with one worker; prepare a separate case for model runs.".into());
    }
    if let Some(value) = opt.get("agent-team") {
        let size = limit(value, "agent-team")?;
        if !(2..=8).contains(&size) {
            return Err(
                "invalid --agent-team: use a team size from 2 to 8 including the Lead".into(),
            );
        }
        config["agentTeam"] = size.into();
    }
    for (key, field) in [
        ("max-turns", "maxTurns"),
        ("max-total-tokens", "maxTotalTokens"),
    ] {
        if let Some(value) = opt.get(key) {
            config[field] = limit(value, key)?.into()
        }
    }
    if let Some(exe) = opt.get("codex") {
        config["codex"] = exe.clone().into()
    }
    if opt.contains_key("no-explanations") || (native && !replay) {
        config["noExplanations"] = true.into()
    }
    if dir.try_exists()? {
        return Err("Example directory already exists; use a new directory.".into());
    }
    if let Some(parent) = dir.parent() {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?
    }
    DirBuilder::new().mode(0o700).create(dir)?;
    let mut args = vec![
        "--root".into(),
        root.to_string_lossy().into_owned(),
        "--state-root".into(),
        dir.join("builds").to_string_lossy().into_owned(),
    ];
    if native {
        args.push("--native-only".into());
    }
    let response = build::build(&args)?;
    config["buildManifestRef"] = response["buildManifestRef"].clone();
    bootstrap(dir)?;
    durable(&dir.join("case.json"), &config)?;
    println!(
        "Prepared: {}\nLean project: {}",
        dir.display(),
        dir.join("workspace/generated/addition").display()
    );
    Ok(())
}
fn execute(args: &[String]) -> Result<u8> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{HELP}");
        return Ok(0);
    }
    let req = Request::parse(args)?;
    let dir = build::resolve(Path::new(&req.options["dir"]))?;
    build::canonical(&dir)?;
    let create = matches!(req.action.as_str(), "prepare" | "replay");
    let root = if create
        || json_file(&dir.join("case.json")).is_ok_and(|config| {
            config["buildManifestRef"]
                .as_str()
                .is_some_and(|manifest| build::is_native_manifest(Path::new(manifest)))
        }) {
        build::native_root()?
    } else {
        build::root(None)?
    };
    let checkout = build::is_checkout(&root);
    if checkout && dir.starts_with(&root) {
        return Err("Keep example cases outside the source checkout.".into());
    }
    if create {
        let native = !checkout
            || req.action == "replay"
            || req.options.contains_key("native-only")
            || req.options.contains_key("agent-team");
        prepare(&dir, &req, &root, native)?
    }
    if req.action == "prepare" {
        return Ok(0);
    }
    let _case_lock = Lease::acquire(&dir, "example.lock")?;
    let config = json_file(&dir.join("case.json"))?;
    let replay = config["mode"] == "replay";
    if config["schema"] != "theorem-os.example-case.v1"
        || !matches!(config["mode"].as_str(), Some("model" | "replay"))
        || ["model", "effort", "buildManifestRef"]
            .iter()
            .any(|k| config[k].as_str().is_none_or(str::is_empty))
        || config["workers"] != 1
        || config.get("component").is_some()
        || config.get("agentTeam").is_some_and(|team| {
            replay
                || team.as_u64().is_none_or(|size| !(2..=8).contains(&size))
                || !build::is_native_manifest(Path::new(
                    config["buildManifestRef"].as_str().unwrap(),
                ))
        })
        || ["maxTurns", "maxTotalTokens"].iter().any(|k| {
            config
                .get(k)
                .is_some_and(|v| v.as_u64().is_none_or(|n| n > 9_007_199_254_740_991))
        })
        || config
            .get("noExplanations")
            .is_some_and(|v| !v.is_boolean())
    {
        return Err("Invalid or historical example case.".into());
    }
    for key in ["model", "effort", "codex", "component", "workers"] {
        if let Some(value) = req.options.get(key)
            && value
                != config[key]
                    .as_str()
                    .unwrap_or_else(|| if key == "workers" { "1" } else { "" })
        {
            return Err(format!("--{key} differs from the prepared case; use its saved configuration or prepare a new case.").into());
        }
    }
    if replay && req.action != "replay" {
        return Err("Replay uses preset candidates in a new case; use a separately prepared case for a model run.".into());
    }
    let output = dir.join("result.json");
    let runtime = dir.join("result.json.runtime");
    let state_file = runtime.join("state.json");
    let mut run_args = vec![
        "--workspace".into(),
        dir.join("workspace").to_string_lossy().into_owned(),
        "--task-file".into(),
        dir.join("task.md").to_string_lossy().into_owned(),
        "--build-manifest".into(),
        config["buildManifestRef"].as_str().unwrap().into(),
        "--output".into(),
        output.to_string_lossy().into_owned(),
        "--max-run-seconds".into(),
        "0".into(),
        "--max-turn-seconds".into(),
        "0".into(),
    ];
    if let Some(size) = config["agentTeam"].as_u64() {
        run_args.extend(["--agent-team".into(), size.to_string()]);
    } else {
        run_args.extend(["--workers".into(), "1".into()]);
    }
    for (option, key) in [
        ("max-turns", "maxTurns"),
        ("max-total-tokens", "maxTotalTokens"),
        ("model", "model"),
        ("effort", "effort"),
        ("codex", "codex"),
    ] {
        if let Some(value) = config.get(key) {
            run_args.push(format!("--{option}"));
            run_args.push(
                value
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| value.to_string()),
            );
        }
    }
    if replay || config["noExplanations"] == true {
        run_args.push("--no-explanations".into());
    }
    if req.action == "check" {
        run_args.push("--startup-only".into());
    }
    if req.action == "resume" || (req.action == "check" && state_file.try_exists()?) {
        run_args.push("--resume".into())
    }
    let old_turns = if state_file.try_exists()? {
        json_file(&state_file)?["turns"].as_u64().unwrap_or(0)
    } else {
        0
    };
    let old = if output.try_exists()? {
        Some(edit::read(&output, u64::MAX)?)
    } else {
        None
    };
    let code = if replay {
        startup::replay_case(&run_args)?
    } else if req.action == "check" {
        let filtered: Vec<_> = run_args
            .iter()
            .enumerate()
            .filter(|(i, s)| s.as_str() != "--codex" && (*i == 0 || run_args[i - 1] != "--codex"))
            .map(|(_, s)| s.clone())
            .collect();
        match startup::run(&filtered) {
            Err(e)
                if e.starts_with("native_startup_scope:") && !run::native_manifest(&run_args) =>
            {
                research_owner::run(&run_args)?
            }
            result => result?,
        }
    } else {
        run::run(&run_args)?
    };
    if code != 0
        && old.is_some_and(|bytes| {
            edit::read(&output, u64::MAX).is_ok_and(|current| current == bytes)
        })
    {
        return Ok(code);
    }
    let _lock = Lease::acquire(&runtime, "run.lock")?;
    let state = json_file(&state_file)?;
    let mut result = json_file(&output)?;
    let invoked = !replay && state["turns"].as_u64().unwrap_or(0) > old_turns;
    let example =
        json!({"source":if replay {"preset-replay"} else {"model"},"modelInvoked":invoked});
    result["example"] = example.clone();
    durable(&output, &result)?;
    let mut summary = example;
    summary["resultFile"] = json!(output);
    summary["official"] = false.into();
    summary["status"] = result["status"].clone();
    durable(&dir.join("summary.json"), &summary)?;
    println!(
        "{}: {}\nResult: {}",
        if replay {
            "Preset replay with real Lean checks"
        } else {
            "Model example"
        },
        result["status"].as_str().unwrap_or("unavailable"),
        output.display()
    );
    Ok(code)
}
pub fn run(args: &[String]) -> std::result::Result<u8, String> {
    execute(args).map_err(|e| e.to_string())
}
pub fn supports_host_request(args: &[String]) -> bool {
    if args.iter().any(|s| s == "--help" || s == "-h") {
        return true;
    }
    let Ok(req) = Request::parse(args) else {
        return false;
    };
    if req.options.contains_key("component") {
        return false;
    }
    if matches!(req.action.as_str(), "prepare" | "replay") {
        return req
            .options
            .get("workers")
            .is_none_or(|v| limit(v, "workers").ok() == Some(1));
    }
    let file = PathBuf::from(&req.options["dir"]).join("case.json");
    json_file(&file).is_ok_and(|cfg| cfg["workers"] == 1 && cfg.get("component").is_none())
}
