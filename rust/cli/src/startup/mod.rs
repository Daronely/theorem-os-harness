//! Prepare and resume an independent Lean run with the S1 archive contract.
mod direct;
mod explanations;
mod lean_task;
mod replay;
pub(crate) mod request_ledger;
pub(crate) mod responses_relay;
use crate::{
    build,
    edit::{self, Lease},
    lean_eval::solver as lean_eval,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, DirBuilder, File, Permissions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use theoremos_lean::environment::{self, Env};
use theoremos_library::{continuation::input, module_plan, team_profiles};
use tokio::process::Command;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const TUTORIAL: &str = include_str!("tutorial.json");
pub(crate) const RESTRICTED: &str =
    "native_startup_scope: use the hosted solver for this run configuration";
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn canonical(v: &Value) -> String {
    let mut sorted = v.clone();
    sorted.sort_all_objects();
    sorted.to_string()
}
fn text(path: &Path) -> Result<&str> {
    path.to_str().ok_or_else(|| "math_path_invalid".into())
}
fn directory(path: &Path) -> Result<()> {
    build::canonical(path)?;
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    Ok(())
}
fn read(path: &Path) -> Result<Vec<u8>> {
    build::canonical(path)?;
    edit::read(path, u64::MAX)
}
fn json_file(path: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&read(path)?)?)
}
fn research_plan(
    options: &Value,
    saved: &Value,
    resume: bool,
    allowed: bool,
) -> Result<Option<Value>> {
    let requested = options["module-plan"].as_str();
    let previous = saved.get("researchModulePlan");
    if !allowed && (requested.is_some() || previous.is_some()) {
        return Err(RESTRICTED.into());
    }
    let current = requested
        .map(|file| -> Result<Value> {
            let path = build::resolve(Path::new(file))?;
            Ok(serde_json::from_slice(&edit::read(&path, 128 * 1024)?)?)
        })
        .transpose()?;
    if resume && current.as_ref().is_some_and(|plan| Some(plan) != previous) {
        return Err("math_resume_identity_changed".into());
    }
    let effective = if resume { previous.cloned() } else { current };
    if effective
        .as_ref()
        .is_some_and(|plan| !module_plan::valid_plan(plan))
    {
        return Err("math_module_invalid_plan".into());
    }
    Ok(effective)
}
pub(crate) fn write(path: &Path, v: &Value, mode: u32, lease: &Lease) -> Result<()> {
    write_bytes(path, canonical(v).as_bytes(), mode, lease)
}
fn write_bytes(path: &Path, data: &[u8], mode: u32, lease: &Lease) -> Result<()> {
    lease.held()?;
    build::canonical(path)?;
    let parent = path.parent().ok_or("math_path_invalid")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary
        .as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    temporary.write_all(data)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}
fn emit(event: &str, state: &Value, details: Value) {
    emit_to(false, event, state, details);
}
fn emit_to(stderr: bool, event: &str, state: &Value, mut details: Value) {
    details["event"] = event.into();
    details["at"] = json!(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
    );
    details["runId"] = state["runId"].clone();
    details["problemReceiptDigest"] = state["problem"]["receiptDigest"].clone();
    details["environmentDigest"] = state["environmentDigest"].clone();
    if stderr {
        eprintln!("{details}");
    } else {
        println!("{details}");
    }
}
fn uuid() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned())
}

pub(crate) use direct::{IsolatedRoleProfile, isolated_role_profile};

struct Git {
    env: HashMap<String, String>,
}
impl Git {
    async fn bytes(&self, root: &Path, args: &[&str]) -> Result<Vec<u8>> {
        let out = theoremos_solver::git::run(
            text(root)?,
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &self.env,
            &[],
            16 * 1024 * 1024,
            Duration::from_secs(30),
        )
        .await;
        if let Some(e) = out.error {
            return Err(e.into());
        }
        if !out.status.is_some_and(|s| s.success()) {
            return Err(format!("math_git_failed:{}", args[0]).into());
        }
        Ok(out.stdout)
    }
    async fn line(&self, root: &Path, args: &[&str]) -> Result<String> {
        Ok(std::str::from_utf8(&self.bytes(root, args).await?)?
            .trim()
            .to_owned())
    }
}

fn config(env: &Env, profile: &Path) -> Result<String> {
    let file = profile.join("config.toml");
    let doc: toml::Table = if file.exists() {
        toml::from_str(std::str::from_utf8(&read(&file)?)?)?
    } else {
        toml::Table::new()
    };
    let provider = doc
        .get("model_provider")
        .and_then(toml::Value::as_str)
        .unwrap_or("");
    for name in [
        "DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS",
        "DEEPSCIENTIST_MATH_TOOLS_ROOT",
        "DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST",
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT",
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED",
        "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SOURCE_SEED",
    ] {
        if env
            .get(name)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
        {
            return Err(RESTRICTED.into());
        }
    }
    let base = doc
        .get("model_providers")
        .and_then(|p| p.get(provider))
        .and_then(|p| p.get("base_url"))
        .and_then(toml::Value::as_str)
        .unwrap_or("https://api.openai.com/v1");
    let mut url = url::Url::parse(base)?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
    {
        return Err("math_provider_endpoint_invalid".into());
    }
    url.set_fragment(None);
    url.set_path(&format!("{}/models", url.path().trim_end_matches('/')));
    Ok(url.into())
}

async fn connectivity(endpoint: &str, environment: &Env) -> Result<Value> {
    let mut cmd = Command::new("/usr/bin/curl");
    cmd.arg("-q");
    if endpoint == format!("{}/models", responses_relay::UPSTREAM) {
        cmd.args(["--noproxy", "127.0.0.1"]);
    }
    cmd.env_clear()
        .envs(
            environment
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k, s))),
        )
        .args([
            "--head",
            "--silent",
            "--output",
            "/dev/null",
            "--connect-timeout",
            "3",
            "--max-time",
            "8",
            "--write-out",
            "%{http_code}",
            endpoint,
        ])
        .kill_on_drop(true);
    let result = tokio::time::timeout(Duration::from_secs(10), cmd.output()).await??;
    let status = std::str::from_utf8(&result.stdout)?
        .trim()
        .parse::<u16>()
        .unwrap_or(0);
    if result.status.success() && (100..=599).contains(&status) && status != 407 {
        return Ok(json!({"status":"reachable","httpStatus":status}));
    }
    let reason = if status == 407 {
        "Provider proxy requires authentication.".to_owned()
    } else {
        let exit = result
            .status
            .code()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "unavailable".into());
        format!(
            "Provider connection failed (curl exit {exit}). Check the proxy on this host and the route to the configured provider."
        )
    };
    let mut value = json!({"status":"unavailable","diagnostics":reason});
    if status > 0 {
        value["httpStatus"] = status.into();
    }
    Ok(value)
}

async fn validate_seed(
    git: &Git,
    ws: &Path,
    reference: &Value,
    commit: &str,
    pristine_checkout: bool,
) -> Result<()> {
    if !matches!(commit.len(), 40 | 64) || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("math_resume_identity_changed".into());
    }
    let relative = reference["problem"]["projectRelative"].as_str().unwrap();
    let seed = reference["seed"].as_object().unwrap();
    let mut expected = seed
        .keys()
        .map(|name| format!("{relative}/{name}"))
        .collect::<Vec<_>>();
    expected.sort();
    let tracked = git
        .bytes(ws, &["ls-tree", "-r", "--name-only", "-z", commit])
        .await?;
    if std::str::from_utf8(&tracked)?
        .split('\0')
        .filter(|s| !s.is_empty())
        .ne(expected.iter().map(String::as_str))
    {
        return Err(RESTRICTED.into());
    }
    if pristine_checkout {
        let extra = git
            .bytes(ws, &["ls-files", "--others", "--exclude-standard", "-z"])
            .await?;
        if std::str::from_utf8(&extra)?
            .split('\0')
            .any(|s| !s.is_empty() && s != ".scratch/worker-project.json")
            || !git
                .line(ws, &["status", "--porcelain", "--untracked-files=no"])
                .await?
                .is_empty()
        {
            return Err("math_workspace_has_uncommitted_sources".into());
        }
    }
    for (name, hash) in seed {
        let file = format!("{relative}/{name}");
        if (pristine_checkout && digest(read(&ws.join(&file))?) != hash.as_str().unwrap())
            || digest(
                git.bytes(ws, &["show", &format!("{commit}:{file}")])
                    .await?,
            ) != hash.as_str().unwrap()
        {
            return Err("math_tutorial_seed_changed".into());
        }
    }
    Ok(())
}

async fn dependencies(
    project: &Path,
    problem: &Value,
    env: &Env,
    host: &Env,
    lease: &Lease,
    directory: &Path,
) -> Result<()> {
    let file = "Submission.lean";
    let modules = theoremos_lean::sources::graph(text(project)?, &[file.into()])?;
    if modules.last().is_none_or(|module| module.file != file)
        || modules.iter().any(|module| {
            module.file != file && problem["frozenFiles"][&module.file] != module.source_digest
        })
    {
        return Err(RESTRICTED.into());
    }
    let configuration = [
        "lean-toolchain",
        "lakefile.toml",
        "lakefile.lean",
        "lake-manifest.json",
        ".lake/package-overrides.json",
    ];
    let mut hashes = vec![];
    for name in configuration {
        let f = project.join(name);
        hashes.push(if f.exists() {
            digest(read(&f)?)
        } else {
            String::new()
        });
    }
    let sources = modules
        .iter()
        .map(|module| json!([module.file, module.source_digest]))
        .collect::<Vec<_>>();
    let identity = digest(json!([hashes, sources]).to_string());
    let home = host.get("HOME").and_then(Value::as_str).unwrap_or("");
    let tool =
        theoremos_lean::tools::identity(project, &json!(env), &json!(host), Path::new(home)).await;
    let environment_digest = digest(
        json!([
            "lean-json-diagnostics.v1",
            null,
            env.get("PATH"),
            env.get("ELAN_HOME"),
            env.get("LEAN_PATH"),
            env.get("LEAN_SYSROOT"),
            tool
        ])
        .to_string(),
    );
    let report = json!({
        "exitCode": 0, "timedOut": false, "stdout": "", "stderr": "", "phases": [],
        "sourceDigest": identity, "environmentDigest": environment_digest,
        "messages": [], "omittedMessages": 0, "diagnosticArtifacts": [], "previewTruncated": false,
    });
    let configured = configuration
        .iter()
        .zip(&hashes)
        .map(|(name, hash)| json!({"file":name, "digest": (!hash.is_empty()).then_some(hash)}))
        .collect::<Vec<_>>();
    let mut latest = json!({
        "schema": "theoremos.lean-diagnostics-latest.v1", "authority": "advisory-lean-process",
        "sourceDigest": identity, "environmentDigest": environment_digest, "requestedFiles": [file],
        "configuration": configured,
        "sourceFiles": modules.iter().map(|module| json!({"file": module.file, "digest": module.source_digest})).collect::<Vec<_>>(),
        "exitCode": 0, "timedOut": false, "aborted": false, "diagnosticArtifacts": [],
    });
    if let Some(tool) = tool {
        latest["toolIdentity"] = tool.into();
    }
    write(
        &project.join(".lake/lean-diagnostics-latest.json"),
        &latest,
        0o600,
        lease,
    )?;
    write(
        &directory.join("preparation-diagnostics.json"),
        &report,
        0o600,
        lease,
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Mode<'a> {
    Startup,
    Solve,
    Replay,
    AutoReplay(Option<&'a str>),
}

fn team_delegation(options: &Value, saved: &Value, max_agents: u64) -> Result<Value> {
    let mut delegation = json!({"mode":"team","maxAgents":max_agents});
    let saved = &saved["researchDelegation"];
    if let Some(names) = options["skill-preferred-profiles"].as_str() {
        let profiles = team_profiles::preferences(names)?;
        if !profiles.is_empty() {
            delegation["preferredProfiles"] = json!(profiles);
        }
    } else if let Some(profiles) = saved.get("preferredProfiles") {
        delegation["preferredProfiles"] = profiles.clone();
    }
    if let Some(path) = options["skill-expert-cards-file"].as_str() {
        let cards = json_file(&build::resolve(Path::new(path))?)?;
        if let Some(experts) = team_profiles::expert_set(&cards)? {
            delegation["personalExperts"] = experts;
        }
    } else if let Some(experts) = saved.get("personalExperts") {
        delegation["personalExperts"] = experts.clone();
    }
    Ok(delegation)
}

async fn prepare(args: &[String], mode: Mode<'_>) -> Result<u8> {
    let solving = mode == Mode::Solve;
    let auto_replay = matches!(mode, Mode::AutoReplay(_));
    let replaying = mode == Mode::Replay || auto_replay;
    let emit = |event, state: &Value, details| emit_to(auto_replay, event, state, details);
    let native_build = crate::run::native_manifest(args);
    let v = theoremos_solver::options(args, if native_build { "native-cli" } else { "cli" })?;
    let native_team = native_build
        && v["agent-team"].is_string()
        && (solving || mode == Mode::Startup && crate::run::explicit_team(args));
    for arg in args.iter().filter_map(|s| s.strip_prefix("--")) {
        let key = arg.split('=').next().unwrap();
        if (native_team
            && matches!(
                key,
                "agent-team"
                    | "plan-approval"
                    | "skill-preferred-profiles"
                    | "skill-expert-cards-file"
            ))
            || (native_build && matches!(key, "proof-environment-cache-dir" | "compiled-mathlib"))
            || (native_build && !replaying && key == "continuation-manifest")
            || (native_build && !replaying && !native_team && key == "module-plan")
            || (native_build
                && !replaying
                && !native_team
                && matches!(key, "harness" | "harness-profile" | "harness-executable"))
            || (native_build && !replaying && matches!(key, "research-mode" | "skill-loading"))
        {
            continue;
        }
        if (!replaying && matches!(key, "codex" | "evaluator-command" | "check-statement"))
            || (auto_replay && matches!(key, "coordination" | "codex" | "check-statement"))
        {
            continue;
        }
        if !matches!(
            key,
            "workspace"
                | "receipt-file"
                | "task-file"
                | "build-manifest"
                | "output"
                | "model"
                | "effort"
                | "workers"
                | "resume"
                | "startup-only"
                | "max-total-tokens"
                | "max-turns"
                | "max-run-seconds"
                | "max-turn-seconds"
                | "prepare-timeout-seconds"
                | "proof-timeout-seconds"
                | "evaluator-timeout-seconds"
                | "no-explanations"
                | "explanation-language"
        ) {
            return Err(RESTRICTED.into());
        }
    }
    let required = |k: &str| {
        v[k].as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("--{k} is required"))
    };
    let specified = |k: &str| {
        args.iter()
            .any(|arg| arg == &format!("--{k}") || arg.starts_with(&format!("--{k}=")))
    };
    let workspace = fs::canonicalize(required("workspace")?)?;
    let receipt_file = workspace.join("active-problem.json");
    if let Some(f) = v["receipt-file"].as_str()
        && fs::canonicalize(f)? != receipt_file
    {
        return Err("math_problem_workspace_mismatch".into());
    }
    let output = build::resolve(Path::new(required("output")?))?;
    if output.starts_with(&workspace) {
        return Err("math_output_must_be_outside_solver_workspace".into());
    }
    build::canonical(&output)?;
    let run_dir = PathBuf::from(format!("{}.runtime", output.display()));
    let runtime = run_dir.join("worktree");
    let state_file = run_dir.join("state.json");
    let start = Instant::now();
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
    let mut terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let root = if native_build {
        build::native_root()?
    } else {
        build::root(None)?
    };
    let build_hash = digest(build::verify_solver_manifest(
        &fs::canonicalize(required("build-manifest")?)?,
        &root,
    )?);
    let task = String::from_utf8_lossy(&fs::read(required("task-file")?)?).into_owned();
    let task_hash = digest(&task);
    let receipt = json_file(&receipt_file)?;
    let mut git_env: HashMap<_, _> = std::env::vars().collect();
    git_env.insert("GIT_NO_REPLACE_OBJECTS".into(), "1".into());
    let mut git = Git { env: git_env };
    if git
        .line(&workspace, &["rev-parse", "--show-toplevel"])
        .await?
        != text(&workspace)?
    {
        return Err(RESTRICTED.into());
    }
    let head = git.line(&workspace, &["rev-parse", "HEAD"]).await?;
    let lean_task = receipt["schema"] == "theorem-os.lean-task.v1" && mode != Mode::Replay;
    let lean_eval_task = lean_eval::matches(&receipt);
    let reference: Value = if lean_task {
        lean_task::reference(&git, &workspace, &receipt, native_build).await?
    } else if lean_eval_task {
        if !native_build || replaying || native_team {
            return Err(RESTRICTED.into());
        }
        lean_eval::reference(&workspace, &receipt, &git.env).await?
    } else {
        serde_json::from_str(TUTORIAL)?
    };
    let relative = reference["problem"]["projectRelative"].as_str().unwrap();
    let project = runtime.join(relative);
    let mut expected = reference["receipt"].clone();
    expected["workspaceRoot"] = json!(workspace);
    expected["projectRoot"] = json!(workspace.join(relative));
    expected["activeProblemPath"] = json!(receipt_file);
    if receipt != expected {
        return Err(if lean_task {
            "lean_task_identity_changed"
        } else {
            "native_startup_requires_pristine_local_example"
        }
        .into());
    }
    let receipt_digest = digest(canonical(&receipt));
    let host: Env = std::env::vars().map(|(k, v)| (k, v.into())).collect();
    let home = host
        .get("HOME")
        .and_then(Value::as_str)
        .ok_or("HOME is required")?;
    let envfile = host
        .get("DEEPSCIENTIST_MATH_ENV_FILE")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(home).join(".config/deepscientist-math/math.env"));
    let mut env = environment::resolve(host.clone(), text(&envfile)?, &[home.into()])?;
    env.remove("nativeMathlibImage");
    let knowledge_pin = if native_build
        && host
            .get("THEOREMOS_WEB_SOLVER_PROFILE")
            .and_then(Value::as_str)
            == Some("1")
    {
        crate::web_proof::knowledge::check(&host)?
    } else {
        None
    };
    if knowledge_pin.is_some()
        && (env.get("THEOREMOS_LIBRARY_HOST_CONFIG").is_some()
            || reference["problem"]["libraryBinding"]
                .get("hostConfiguration")
                .is_some())
    {
        return Err("library_knowledge_history_unauthorized".into());
    }
    let hosted_mathlib_seed = if native_build
        && v["compiled-mathlib"] == true
        && host
            .get("THEOREMOS_WEB_SOLVER_PROFILE")
            .and_then(Value::as_str)
            == Some("1")
    {
        // Only dependency preparation needs the image seed. Do not project it to solver roles.
        env.remove("DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED")
    } else {
        None
    };
    let profile_path = host
        .get("CODEX_HOME")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(home).join(".config/deepscientist/math-sol-codex"));
    if solving && !native_build && v["no-explanations"] != true {
        return Err(RESTRICTED.into());
    }
    directory(&run_dir)?;
    let m = run_dir.metadata()?;
    if m.mode() & 0o077 != 0 || m.uid() != unsafe { libc::getuid() } {
        return Err("math_state_directory_not_private".into());
    }
    let lease = Lease::acquire(&run_dir, "run.lock")?;
    let resume = v["resume"] == true;
    let mut saved = if resume {
        let state = json_file(&state_file)?;
        edit::schema::validate(&state)?;
        state
    } else {
        Value::Null
    };
    let continuation_input = if let Some(path) = v["continuation-manifest"].as_str() {
        if reference["problem"]["libraryBinding"]
            .get("hostConfiguration")
            .is_some()
        {
            return Err("library_knowledge_history_unauthorized".into());
        }
        let input = input::read(
            &build::resolve(Path::new(path))?,
            &task_hash,
            &receipt_digest,
        )?;
        if resume && saved["continuationDigest"] != input.digest {
            return Err("math_resume_continuation_changed".into());
        }
        Some(input)
    } else {
        None
    };
    let continuing = solving && resume && saved["turns"].as_u64().is_some_and(|n| n > 0);
    let continuation_commit = if native_build && resume {
        let state = saved.clone();
        let file = state_file.clone();
        let zero_turn = state["turns"] == 0;
        tokio::task::spawn_blocking(move || {
            crate::seed::resume_commit(&state, &file, zero_turn).map_err(|e| e.to_string())
        })
        .await??
    } else {
        None
    };
    let finished = continuing
        && saved["phase"] == "finished"
        && saved["check"]["passed"] == true
        && output.try_exists()?
        && matches!(
            json_file(&output)?["status"].as_str(),
            Some("evaluated_passed" | "evaluated_failed")
        );
    let commit = if continuing {
        saved["problem"]["baseCommit"]
            .as_str()
            .ok_or("math_resume_identity_changed")?
            .to_owned()
    } else {
        head.clone()
    };
    if lean_task && receipt["baseCommit"] != commit {
        return Err("math_main_workspace_changed".into());
    }
    if head != commit
        && (!continuing || saved["check"]["passed"] != true || saved["check"]["commit"] != head)
    {
        return Err("math_main_workspace_changed".into());
    }
    validate_seed(&git, &workspace, &reference, &commit, head == commit).await?;
    let strategy = theoremos_solver::strategy(&v, &saved, specified("model"), false)?;
    let cli_proof = native_build && !replaying && !native_team && strategy["harness"] == "cli";
    if cli_proof
        && (lean_eval_task
            || lean_task
                && (lean_task::is_mathlib(&receipt) || receipt.get("lakeProject").is_some())
            || host
                .get("THEOREMOS_WEB_SOLVER_PROFILE")
                .and_then(Value::as_str)
                == Some("1"))
    {
        return Err(
            "Sealed Responses CLI proof runs currently support standard Lean 4.36 tasks.".into(),
        );
    }
    let direct_profile = if solving && !cli_proof {
        Some(direct::Profile::read(&profile_path, &host, native_build)?)
    } else {
        None
    };
    if let Some(key) = direct_profile
        .as_ref()
        .and_then(direct::Profile::https_env_key)
    {
        env.remove(key);
        git.env.remove(key);
    }
    let endpoint = if replaying || cli_proof {
        None
    } else {
        Some(config(&env, &profile_path)?)
    };
    let research_plan = research_plan(
        &v,
        &saved,
        resume,
        native_build && !replaying && !native_team,
    )?;
    let native_skill = native_build && !replaying && strategy["researchMode"] == "skill";
    if (!cli_proof && strategy["harness"] != "codex")
        || (!native_skill && strategy["researchMode"] != "legacy")
        || strategy["coordination"] != "independent"
        || if native_team {
            strategy["delegationMode"] != "team"
        } else {
            !strategy["delegationMode"].is_null()
        }
        || (mode == Mode::Startup && v["startup-only"] != true)
    {
        return Err(RESTRICTED.into());
    }
    let limits = theoremos_solver::limits(&v, &strategy, saved["planApproval"] == true)?;
    if continuing && (saved["planApproval"] == true) != (limits["planApproval"] == true) {
        return Err("math_resume_plan_approval_changed".into());
    }
    let team_delegation = if native_team {
        let issued = team_delegation(&v, &saved, strategy["maxAgents"].as_f64().unwrap() as u64)?;
        if resume && saved["researchDelegation"] != issued {
            return Err("math_resume_identity_changed".into());
        }
        Some(issued)
    } else {
        None
    };
    let model = strategy["model"].clone();
    let effort = &if resume && !specified("effort") {
        &saved["effort"]
    } else {
        &v["effort"]
    }
    .clone();
    let cli_role = if cli_proof {
        let mut role = json!({"model":model,"effort":effort});
        let mut flags = HashMap::from([
            ("harness", "cli"),
            ("model", model.as_str().unwrap_or_default()),
        ]);
        for (flag, archived) in [
            ("harness-profile", "profile"),
            ("harness-executable", "executable"),
        ] {
            if let Some(value) = v[flag]
                .as_str()
                .or(saved["agentHarness"][archived].as_str())
            {
                flags.insert(flag, value);
            }
        }
        theoremos_library::auto::configure_sealed_role(&flags, &mut role, &profile_path)?;
        let (config, _) = theoremos_library::auto::sealed_cli_configuration(&role)?;
        if !theoremos_library::auto::sealed_responses_configuration(&config)
            || config["session"]["mode"] != "fresh"
        {
            return Err(
                "Rust proof runs require a sealed Responses CLI with session.mode=fresh.".into(),
            );
        }
        if !config["efforts"]
            .as_array()
            .is_some_and(|values| values.contains(effort))
        {
            return Err("math_cli_effort_unsupported".into());
        }
        let secret = config["sealedRole"]["provider"]["apiKeyEnvironment"]
            .as_str()
            .unwrap();
        env.remove(secret);
        git.env.remove(secret);
        Some(role)
    } else {
        None
    };
    if resume
        && (cli_proof || saved["agentHarness"]["id"] == "cli")
        && cli_role.as_ref().map(|r| &r["agentHarness"]) != saved.get("agentHarness")
    {
        return Err("math_resume_harness_identity_changed".into());
    }
    if let Some(profile) = &direct_profile {
        profile.validate_selection(&model, effort)?;
    }
    let mut problem = reference["problem"].clone();
    problem["workspace"] = json!(workspace);
    problem["activeProblemPath"] = json!(receipt_file);
    problem["baseCommit"] = commit.clone().into();
    problem["receiptDigest"] = receipt_digest.into();
    // Older native archives omitted this field. Recover it from the authenticated receipt.
    if lean_task
        && let Some(saved_problem) = saved.get_mut("problem").and_then(Value::as_object_mut)
        && !saved_problem.contains_key("leanTaskEnvironment")
    {
        saved_problem.insert(
            "leanTaskEnvironment".into(),
            problem["leanTaskEnvironment"].clone(),
        );
    }
    let mathlib = lean_task && lean_task::is_mathlib(&receipt);
    let custom_lake = lean_task && receipt.get("lakeProject").is_some();
    let use_compiled_mathlib = v["compiled-mathlib"] == true;
    if use_compiled_mathlib && !mathlib {
        return Err("--compiled-mathlib requires a prepared Mathlib task.".into());
    }
    let installed_mathlib = if native_build
        && mathlib
        && !use_compiled_mathlib
        && (if resume {
            saved["nativeInstalledMathlib"] == true
        } else {
            v["proof-environment-cache-dir"].is_null()
        }) {
        let scope = json!(env);
        tokio::select! {
            _ = interrupt.recv() => return Err("math_preparation_stopped".into()),
            _ = terminate.recv() => return Err("math_preparation_stopped".into()),
            result = theoremos_solver::proof::open_installed_mathlib(&problem, &scope) => result?,
        }
    } else {
        None
    };
    if let Some(installed) = &installed_mathlib {
        installed.bind(&mut env);
    } else if resume && saved["nativeInstalledMathlib"] == true {
        return Err("math_resume_identity_changed".into());
    }
    let compiled_mathlib = if mathlib
        && installed_mathlib.is_none()
        && (use_compiled_mathlib || theoremos_solver::proof::uses_full_mathlib(&problem)?)
    {
        let budget = limits["preparationMs"].as_f64().unwrap() as u64;
        let time = if budget == 0 {
            Duration::ZERO
        } else {
            Duration::from_millis(budget)
                .checked_sub(start.elapsed())
                .filter(|left| !left.is_zero())
                .ok_or("math_preparation_stopped")?
        };
        let mut scope = json!(env);
        if let Some(seed) = hosted_mathlib_seed {
            scope["DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED"] = seed;
        }
        let cache = if let Some(path) = v["proof-environment-cache-dir"].as_str() {
            let cache = build::resolve(Path::new(path))?;
            if cache.starts_with(&workspace) || cache.starts_with(&runtime) {
                return Err("Keep the Mathlib image cache outside the solver workspace.".into());
            }
            cache
        } else {
            run_dir.join("mathlib-cache")
        };
        let image = tokio::select! {
            _ = interrupt.recv() => return Err("math_preparation_stopped".into()),
            _ = terminate.recv() => return Err("math_preparation_stopped".into()),
            result = theoremos_solver::proof::open_mathlib_image(&problem, &cache, &scope, time) => result?,
        };
        image.bind(&mut env);
        Some(image)
    } else {
        None
    };
    let lean_env = json!(env);
    let projected = json!(environment::projected(&env));
    let package_identity = compiled_mathlib
        .as_ref()
        .map(|base| base.identity())
        .or_else(|| installed_mathlib.as_ref().map(|base| base.identity()));
    let environment_digest = if let Some(identity) = package_identity {
        digest(canonical(&json!([projected, identity])))
    } else {
        digest(canonical(&projected))
    };
    let mut token_limit = limits["tokenLimit"].as_f64().unwrap() as u64;
    if resume && !specified("max-total-tokens") {
        token_limit = saved["tokenBudget"]["maxTotalTokens"]
            .as_f64()
            .unwrap_or(0.) as u64;
    }
    let mut plan = json!({
        "schema":"theorem-os.agent-session-plan.v1", "harness":"codex", "skillLoading":"none",
        "roleIsolation":"run-workspace", "structuredOutput":"validated-output-file", "continuation":"native-session",
    });
    if cli_proof {
        plan["harness"] = "cli".into();
        plan["roleIsolation"] = "sealed-role".into();
        plan["structuredOutput"] = "none".into();
        plan["continuation"] = "source-context".into();
    }
    let method: Value = match mode {
        Mode::Replay => reference["replay"].clone(),
        Mode::AutoReplay(_) => {
            let mut method: Value = serde_json::from_str(include_str!("method.json"))?;
            method["digest"] = digest(canonical(&json!([
                method["digest"],
                "auto-library-preset",
                digest(include_bytes!(
                    "../../../../resources/auto-library-replay.json"
                ))
            ])))
            .into();
            method["configuration"]["versions"]["M1"] = "preset-auto-library-replay-v1".into();
            method
        }
        _ => {
            if let Some(plan) = &research_plan {
                let mut configuration = module_plan::solo_configuration(plan);
                if std::env::var_os("THEOREMOS_WEB_SOLVER_PROFILE").as_deref() == Some("1".as_ref())
                {
                    configuration = module_plan::web_identity(configuration);
                }
                json!({"digest":module_plan::method_digest(&configuration, true),"configuration":configuration})
            } else {
                serde_json::from_str(include_str!("method.json"))?
            }
        }
    };
    let evaluator_command = v["evaluator-command"].as_str().filter(|s| !s.is_empty());
    let mut expected = json!({
        "schema":"deepscientist.math.solver.v1", "problem":problem, "taskDigest":task_hash,
        "buildDigest":build_hash, "environmentDigest":environment_digest,
        "evaluatorDigest":digest(evaluator_command.unwrap_or(if lean_eval_task {"official-comparator"} else {"host-default"})), "model":model, "effort":effort,
        "methodDigest":method["digest"], "agentSessionPlan":plan, "worktree":runtime,
        "phase":"prepared", "turns":0, "dispatchCounts":{}, "workerCount":1, "coordination":"independent",
        "moduleConfiguration":method["configuration"],
        "tokenBudget":{
            "maxTotalTokens":token_limit, "enforcement":"provider-observed-dispatch-limit",
            "status":if token_limit==0 {"unlimited"} else {"available"},
            "reportedTotalTokens":0, "usageComplete":true, "overrunTokens":0,
        },
    });
    if let Some(role) = &cli_role {
        expected["agentHarness"] = role["agentHarness"].clone();
    }
    if installed_mathlib.is_some() {
        expected["nativeInstalledMathlib"] = true.into();
    }
    if let Some(plan) = research_plan {
        expected["researchModulePlan"] = plan;
        if resume && expected["methodDigest"] != saved["methodDigest"] {
            return Err("math_resume_identity_changed".into());
        }
    }
    let compact_solo = if resume {
        saved["compactSoloResearch"] == true
    } else {
        native_build
            && !replaying
            && !cli_proof
            && !native_team
            && !specified("skill-loading")
            && v["research-mode"].is_null()
            && expected.get("researchModulePlan").is_none()
            && std::env::var_os("THEOREMOS_WEB_SOLVER_PROFILE").as_deref() != Some("1".as_ref())
    };
    if compact_solo {
        expected["compactSoloResearch"] = true.into();
    }
    if native_build {
        if let Some(pin) = knowledge_pin {
            expected["knowledgeDigest"] = pin.into();
        }
        let continuation_digest = if resume {
            saved["continuationDigest"].as_str()
        } else {
            continuation_input
                .as_ref()
                .map(|input| input.digest.as_str())
        };
        if let Some(digest) = continuation_digest {
            expected["continuationDigest"] = digest.into();
        }
    }
    // Older native teams have no Skill binding. Resume keeps that identity.
    if native_skill && (!native_team || !resume || saved.get("researchSkill").is_some()) {
        expected["agentSessionPlan"]["skillLoading"] = strategy["skillLoading"].clone();
        expected["researchMode"] = "skill".into();
        expected["researchSkill"] = json!({
            "name":"theoremos-research", "digest":team_profiles::skill_digest(),
            "loading":strategy["skillLoading"],
        });
    }
    if resume
        && (expected["researchMode"] != saved["researchMode"]
            || expected["researchSkill"] != saved["researchSkill"])
    {
        return Err("math_resume_identity_changed".into());
    }
    if let Some(delegation) = team_delegation {
        if limits["planApproval"] == true {
            expected["planApproval"] = true.into();
        }
        expected["researchDelegation"] = delegation;
        expected["agentTeam"] = json!({
            "schema":"theorem-os.agent-team.v1","transport":"native-agent-control",
            "workers":[],"events":[],"deliveries":[],"adoptions":[],"operations":[]
        });
    }
    if continuing {
        for key in [
            "schema",
            "problem",
            "worktree",
            "agentSessionPlan",
            "taskDigest",
            "buildDigest",
            "environmentDigest",
            "evaluatorDigest",
            "model",
            "effort",
            "methodDigest",
            "moduleConfiguration",
            "coordination",
            "workerCount",
            "researchDelegation",
            "knowledgeDigest",
        ] {
            if expected[key] != saved[key] {
                return Err("math_resume_identity_changed".into());
            }
        }
        if saved["writerStopUnconfirmed"] == true || !saved["writerProcess"].is_null() {
            return Err("math_writer_stop_unconfirmed".into());
        }
        let uses_relay = cli_proof
            || direct_profile
                .as_ref()
                .is_some_and(direct::Profile::uses_relay);
        let native_profile = cli_proof || run_dir.join("codex").is_dir();
        if (saved["requestUsageAccounting"].is_object() && (!uses_relay || !native_profile))
            || (uses_relay && saved["threadId"].is_string() && !native_profile)
            || saved["usageBeforeThread"].is_object()
            || (!native_team
                && saved["researchSkill"].is_object()
                && !theoremos_solver::direct_context::native_solo_skill(&saved))
            || (saved["cooperation"].is_object() && !(native_team && saved["planApproval"] == true))
        {
            return Err(RESTRICTED.into());
        }
    }
    if finished {
        let mut final_result = json_file(&output)?;
        let passed = final_result["status"] == "evaluated_passed";
        let evaluation = &final_result["evaluator"];
        // Hosted independent external evaluations did not archive a second verification batch.
        // Resume those records through their existing host.
        if evaluator_command.is_some()
            && evaluation["verification"].is_null()
            && !run_dir.join("worker-tools.json").is_file()
        {
            return Err(RESTRICTED.into());
        }
        let expected_method = if lean_eval_task {
            "official-comparator"
        } else if evaluator_command.is_some() {
            "external-command"
        } else {
            "host-lean-kernel-all-targets"
        };
        let proofs_current = if lean_eval_task {
            lean_eval::current(&problem, &runtime, &saved["check"]).await?
                && lean_eval::evaluation_current(&problem, &saved["check"], evaluation).await?
        } else {
            theoremos_solver::proof::current_with_env(
                &problem,
                &runtime,
                &saved["check"],
                &lean_env,
            )
            .await?
                && theoremos_solver::proof::current_with_env(
                    &problem,
                    &workspace,
                    &evaluation["verification"],
                    &lean_env,
                )
                .await?
        };
        if evaluation["method"] != expected_method
            || evaluation["status"] != (if passed { "passed" } else { "failed" })
            || final_result["runId"] != saved["runId"]
            || final_result["solution_commit"] != saved["check"]["commit"]
            || !proofs_current
            || final_result["evaluator"]["verification"]["commit"] != saved["check"]["commit"]
        {
            return Err("math_resume_completed_proof_changed".into());
        }
        lease.held()?;
        if passed
            && v["no-explanations"] != true
            && native_build
            && direct_profile
                .as_ref()
                .is_some_and(direct::Profile::uses_relay)
        {
            let accepted = explanations::Accepted {
                state: &saved,
                dir: &run_dir,
                worktree: &runtime,
                root: &root,
                output: &output,
                lease: &lease,
                options: &v,
                profile: &profile_path,
                env: &env,
                environment: if mathlib { "mathlib" } else { "standard" },
            };
            accepted
                .run(&mut final_result, &mut interrupt, &mut terminate)
                .await;
        }
        return Ok(if passed { 0 } else { 2 });
    }
    let mut state = expected.clone();
    if continuing {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        if git
            .line(&runtime, &["rev-parse", "--show-toplevel"])
            .await?
            != text(&runtime)?
            || git
                .line(&runtime, &["rev-parse", "--abbrev-ref", "HEAD"])
                .await?
                != "HEAD"
            || git.line(&runtime, &common).await? != git.line(&workspace, &common).await?
        {
            return Err("math_resume_identity_changed".into());
        }
        git.bytes(&runtime, &["merge-base", "--is-ancestor", &commit, "HEAD"])
            .await?;
        theoremos_lean::constraints::check(&project, &problem).map_err(|e| e.to_string())?;
        state = saved.clone();
        state["tokenBudget"]["maxTotalTokens"] = token_limit.into();
    } else if resume {
        let mut comparable = saved.clone();
        let object = comparable.as_object_mut().unwrap();
        object.remove("runId");
        // A successful startup-only retry updates the result but does not
        // rewrite the archived failure from the preceding zero-turn attempt.
        if saved["phase"] == "finished"
            && (saved["error"].is_null()
                || matches!(
                    saved["error"].as_str(),
                    Some(
                        "math_codex_provider_unreachable"
                            | "math_lean_toolchain_unavailable"
                            | "math_lean_dependencies_failed"
                            | "math_library_pack_failed"
                            | "math_statement_check_failed"
                    )
                )
                || (custom_lake
                    && saved["error"].as_str().is_some_and(|error| {
                        error.starts_with("math_statement_pinned_packages_unavailable")
                    })))
        {
            object.insert("phase".into(), "prepared".into());
            object.remove("error");
        }
        let mut original_budget = expected["tokenBudget"].clone();
        let original_limit = saved["tokenBudget"]["maxTotalTokens"]
            .as_u64()
            .ok_or("math_resume_identity_changed")?;
        original_budget["maxTotalTokens"] = original_limit.into();
        original_budget["status"] = (if original_limit == 0 {
            "unlimited"
        } else {
            "available"
        })
        .into();
        if saved["tokenBudget"] != original_budget {
            return Err("math_resume_identity_changed".into());
        }
        object.insert("tokenBudget".into(), expected["tokenBudget"].clone());
        if comparable != expected {
            return Err("math_resume_identity_changed".into());
        }
        state = saved.clone();
        state["tokenBudget"] = expected["tokenBudget"].clone();
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let expected_head = continuation_commit.as_deref().unwrap_or(&commit);
        if git.line(&runtime, &["rev-parse", "HEAD"]).await? != expected_head
            || git
                .line(&runtime, &["rev-parse", "--abbrev-ref", "HEAD"])
                .await?
                != "HEAD"
            || git
                .line(&runtime, &["rev-parse", "--show-toplevel"])
                .await?
                != text(&runtime)?
            || git.line(&runtime, &common).await? != git.line(&workspace, &common).await?
        {
            return Err("math_resume_identity_changed".into());
        }
        if continuation_commit.is_some() {
            theoremos_lean::constraints::check(&project, &problem).map_err(|e| e.to_string())?;
        } else {
            validate_seed(&git, &runtime, &reference, &commit, true).await?;
        }
    } else {
        if output.try_exists()? || state_file.try_exists()? {
            return Err("math_run_exists_use_resume".into());
        }
        state["runId"] = uuid()?.into();
        edit::schema::validate(&state)?;
        if let Some(input) = &continuation_input {
            crate::seed::publish_input(&run_dir, input, &lease)?;
        } else if native_build && run_dir.join("continuation.json").try_exists()? {
            return Err("math_continuation_input_required".into());
        }
        lease.held()?;
        git.bytes(
            &workspace,
            &["worktree", "add", "--detach", text(&runtime)?, &commit],
        )
        .await?;
        write(&state_file, &state, 0o600, &lease)?;
    }
    let preparation = async {
        lease.held()?;
        let source_project = workspace.join(relative);
        let trusted_caches = lean_env["DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS"]
            .as_str()
            .unwrap_or("");
        let packages = if (mathlib || custom_lake) && compiled_mathlib.is_none() {
            let packages = theoremos_lean::packages::verified_cache(&source_project, &source_project, trusted_caches)
                .ok_or(if custom_lake {
                    "math_statement_pinned_packages_unavailable: install the locked packages under .lake/packages or set DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS."
                } else {
                    "Mathlib packages must match the frozen Lake manifest. Install them under .lake/packages or set DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS."
                })?;
            Some(packages)
        } else {
            None
        };
        theoremos_solver::problem::prepare_worker_project(&runtime, &problem)?;
        let connection = match &endpoint {
            Some(endpoint) => connectivity(endpoint, &env).await?,
            None => {
                json!({"status":"not-required","diagnostics":"The custom execution component does not use the built-in Codex provider."})
            }
        };
        write(
            &run_dir.join("provider-connectivity.json"),
            &connection,
            0o600,
            &lease,
        )?;
        if !matches!(
            connection["status"].as_str(),
            Some("reachable" | "not-required")
        ) {
            emit(
                "preparation_failed",
                &state,
                json!({"workerId":"solver","diagnostics":connection["diagnostics"]}),
            );
            return Err::<(), Box<dyn std::error::Error>>("math_codex_provider_unreachable".into());
        }
        let readiness =
            theoremos_lean::readiness_async(text(&project)?, &json!(env), Some(180_000)).await?;
        write(
            &run_dir.join("toolchain-readiness.json"),
            &readiness,
            0o600,
            &lease,
        )?;
        if readiness["status"] != "ready" {
            emit(
                "preparation_failed",
                &state,
                json!({"workerId":"solver","diagnostics":readiness["diagnostics"]}),
            );
            return Err("math_lean_toolchain_unavailable".into());
        }
        if lean_eval_task {
            lean_eval::prepare(&problem, &project, &lean_env)?;
        } else {
            dependencies(&project, &problem, &env, &host, &lease, &run_dir).await?;
        }
        let save_library = |report: &Value| -> Result<()> {
            write(
                &run_dir.join("library-pack-diagnostics.json"),
                report,
                0o600,
                &lease,
            )?;
            if report["exitCode"] != 0
                || report["timedOut"] != false
                || report["messages"].as_array().is_some_and(|messages| {
                    messages.iter().any(|message| {
                        message["message"]
                            .as_str()
                            .is_some_and(|text| text.contains("declaration uses 'sorry'"))
                    })
                })
            {
                return Err("math_library_pack_failed".into());
            }
            Ok(())
        };
        let save_statement = |report: &Value| -> Result<()> {
            write(
                &run_dir.join("statement-diagnostics.json"),
                report,
                0o600,
                &lease,
            )?;
            if report["exitCode"] != 0 || report["timedOut"] != false {
                return Err("math_statement_check_failed".into());
            }
            Ok(())
        };
        let check_statement = v["check-statement"] == true;
        if mathlib || custom_lake {
            if let Some(reports) =
                theoremos_solver::proof::prepare_with_packages(&problem, &lean_env, check_statement)
                    .await?
            {
                if let Some(library) = reports.library {
                    save_library(&library)?;
                }
                save_statement(&reports.statement)?;
            }
        } else {
            if (auto_replay || check_statement)
                && let Some(files) = problem["frozenFiles"]
                    .as_object()
                    .filter(|files| !files.is_empty())
            {
                let files: Vec<_> = files.keys().cloned().collect();
                let report = theoremos_solver::statement::check(
                    text(&project)?,
                    &commit,
                    &files,
                    Duration::ZERO,
                )
                .await?;
                save_library(&report)?;
            }
            if check_statement {
                let report = theoremos_solver::statement::check(
                    text(&project)?,
                    &commit,
                    &["Submission.lean".into()],
                    Duration::ZERO,
                )
                .await?;
                save_statement(&report)?;
            }
        }
        let mut worker_env = env.clone();
        if let Some(packages) = packages {
            worker_env.insert(
                "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS".into(),
                json!(packages),
            );
        }
        worker_env.insert(
            "DEEPSCIENTIST_MATH_ENV_FILE".into(),
            json!(run_dir.join("environment-solver.json")),
        );
        write(
            &run_dir.join("environment-solver.json"),
            &json!(environment::projected(&worker_env)),
            0o400,
            &lease,
        )?;
        Ok(())
    };
    let ms = limits["preparationMs"].as_f64().unwrap() as u64;
    let deadline = async {
        if ms == 0 {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(Duration::from_millis(ms).saturating_sub(start.elapsed())).await;
    };
    let prepared = tokio::select! {
        biased;
        _ = interrupt.recv() => Err("math_preparation_stopped".into()),
        _ = terminate.recv() => Err("math_preparation_stopped".into()),
        _ = deadline => Err("math_preparation_stopped".into()),
        result = preparation => result,
    };
    match prepared {
        Ok(()) => {
            emit(
                "ready",
                &state,
                json!({"worktree":runtime,"workers":[{"id":"solver","role":"lead","worktree":runtime,"ownedFiles":problem["ownedFiles"]}]}),
            );
            emit(
                "preparation_finished",
                &state,
                json!({"durationMs":start.elapsed().as_millis(),"dependencies":[]}),
            );
            if replaying && v["startup-only"] != true {
                let candidates = match mode {
                    Mode::AutoReplay(candidate) => {
                        json!([candidate.ok_or("auto_library_replay_candidate_missing")?])
                    }
                    _ => reference["replay"]["candidates"].clone(),
                };
                return replay::execute(
                    &mut state,
                    &run_dir,
                    &runtime,
                    &output,
                    &env,
                    &lease,
                    replay::Preset {
                        candidates: &candidates,
                        auto_library: auto_replay,
                    },
                )
                .await;
            }
            if cli_role.is_some() || direct_profile.is_some() {
                let solve = direct::Run {
                    state: &mut state,
                    dir: &run_dir,
                    runtime: &runtime,
                    root: &root,
                    output: &output,
                    lease: &lease,
                    task: &task,
                    env: &env,
                    git_env: &git.env,
                    profile: direct_profile.map(|profile| {
                        if native_team || native_skill {
                            profile.isolated(&run_dir)
                        } else {
                            profile.for_run(&run_dir)
                        }
                    }),
                    cli_role,
                    limits: &limits,
                    options: &v,
                    received_turn_usage: false,
                    submitted_diagnostics: Default::default(),
                };
                let explain = native_build
                    && v["no-explanations"] != true
                    && solve
                        .profile
                        .as_ref()
                        .is_some_and(direct::Profile::uses_relay);
                let code = solve.execute(&mut interrupt, &mut terminate).await?;
                if code == 0 && explain {
                    let mut final_result = json_file(&output)?;
                    let accepted = explanations::Accepted {
                        state: &state,
                        dir: &run_dir,
                        worktree: &runtime,
                        root: &root,
                        output: &output,
                        lease: &lease,
                        options: &v,
                        profile: &profile_path,
                        env: &env,
                        environment: if mathlib { "mathlib" } else { "standard" },
                    };
                    accepted
                        .run(&mut final_result, &mut interrupt, &mut terminate)
                        .await;
                }
                return Ok(code);
            }
            write(
                &output,
                &json!({
                    "schema":"deepscientist.math.run.v2", "runId":state["runId"], "problemId":problem["contract"]["problemId"],
                    "status":"prepared", "startup_only":true, "evaluator":{"status":"skipped"}, "stateFile":state_file,
                }),
                0o600,
                &lease,
            )?;
            Ok(0)
        }
        Err(e) => {
            let stopped = e.to_string() == "math_preparation_stopped";
            state["phase"] = "finished".into();
            if stopped {
                state.as_object_mut().unwrap().remove("error");
            } else {
                state["error"] = e.to_string().into();
            }
            write(&state_file, &state, 0o600, &lease)?;
            let status = if stopped {
                "limit_reached"
            } else {
                "runtime_error"
            };
            let mut report = json!({
                "schema":"deepscientist.math.run.v2", "runId":state["runId"], "problemId":problem["contract"]["problemId"],
                "turns":state["turns"], "dispatchCounts":state["dispatchCounts"], "tokenBudget":state["tokenBudget"],
                "status":status, "run_outcome":status, "reason":e.to_string(), "evaluator":{"status":"skipped"}, "stateFile":state_file,
            });
            if let Some(usage) = state.get("usage") {
                report["usage"] = usage.clone()
            }
            write(&output, &report, 0o600, &lease)?;
            emit("finished", &state, json!({"status":status,"output":output}));
            Ok(if stopped { 4 } else { 1 })
        }
    }
}

pub fn run(args: &[String]) -> std::result::Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(prepare(args, Mode::Startup))
        .map_err(|e| e.to_string())
}

/// Identify supported independent runs before admitting any work.
pub fn direct(args: &[String]) -> Option<std::result::Result<u8, String>> {
    let native_build = crate::run::native_manifest(args);
    let v =
        theoremos_solver::options(args, if native_build { "native-cli" } else { "cli" }).ok()?;
    let native_team = v["agent-team"].is_string() && native_build;
    let may_be_cli =
        native_build && (v["harness"] == "cli" || v["resume"] == true) && v["workers"].is_null();
    if v["startup-only"] == true
        || (!native_build && v["no-explanations"] != true)
        || (v["workers"] != "1" && !native_team && !may_be_cli)
    {
        return None;
    }
    let ws = Path::new(v["workspace"].as_str()?);
    let receipt = json_file(&ws.join("active-problem.json")).ok()?;
    if !(matches!(
        receipt["schema"].as_str(),
        Some("theorem-os.local-example.v1" | "theorem-os.lean-task.v1")
    ) || (native_build && lean_eval::matches(&receipt)))
    {
        return None;
    }
    if v["resume"] == true {
        let state = json_file(
            &PathBuf::from(format!("{}.runtime", v["output"].as_str()?)).join("state.json"),
        )
        .ok()?;
        if (state["turns"] != 0 || state.get("threadId").is_some())
            && !(state["phase"] == "finished" && state["check"]["passed"] == true)
            && !PathBuf::from(format!("{}.runtime", v["output"].as_str()?))
                .join("worker-tools.json")
                .is_file()
        {
            return None;
        }
    }
    let run = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
        .and_then(|rt| {
            rt.block_on(supervise_direct(args))
                .map_err(|e| e.to_string())
        });
    match run {
        Ok(78) => None,
        other => Some(other),
    }
}

async fn supervise_direct(args: &[String]) -> Result<u8> {
    use tokio::signal::unix::{SignalKind, signal};
    let parent = std::process::id() as i32;
    let mut command = Command::new(std::env::current_exe()?);
    let root = if crate::run::native_manifest(args) {
        build::native_root()?
    } else {
        build::root(None)?
    };
    command
        .arg("__independent-turn")
        .arg(root)
        .args(args)
        .kill_on_drop(true);
    // Keep the lease in a surviving owner until its writer and descendants stop.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let mut child = command.spawn()?;
    let pid = child.id().ok_or("math_native_owner_lost")? as i32;
    loop {
        tokio::select! {
            result = child.wait() => return Ok(result?.code().unwrap_or(1) as u8),
            _ = int.recv() => { unsafe {libc::kill(pid, libc::SIGINT);} },
            _ = term.recv() => { unsafe {libc::kill(pid, libc::SIGTERM);} }
        }
    }
}

pub fn direct_owner(args: &[String]) -> std::result::Result<u8, String> {
    let (root, args) = args.split_first().ok_or("math_native_owner_root_missing")?;
    build::set_package_root(Path::new(root))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    match rt
        .block_on(prepare(args, Mode::Solve))
        .map_err(|e| e.to_string())
    {
        Err(reason)
            if reason == RESTRICTED
                || reason == "native_startup_requires_pristine_local_example" =>
        {
            Ok(78)
        }
        result => result,
    }
}

/// Preset candidates are available exclusively from example replay in a newly prepared case.
pub(crate) fn replay_case(args: &[String]) -> std::result::Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(prepare(args, Mode::Replay))
        .map_err(|e| e.to_string())
}

/// Only the Auto Library driver calls this, after preparing its preset destination.
pub(crate) fn replay_auto_library(
    args: &[String],
    candidate: Option<&str>,
) -> std::result::Result<u8, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(prepare(args, Mode::AutoReplay(candidate)))
        .map_err(|e| e.to_string())
}
