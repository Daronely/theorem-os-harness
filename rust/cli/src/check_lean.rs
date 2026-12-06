//! Standalone environment check shared by the host CLI and the mixed agent bundle.
use crate::library::io;
use serde_json::{Value, json};
use std::{
    env, fs,
    path::{Component, Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{environment::Env, health};
use tokio::signal::unix::{SignalKind, signal};

pub const HELP: &str = "Usage: theorem-os check-lean (--workspace DIR | --worktree ROOT) --file FILE [--brief] [--file FILE --timeout-seconds N]
--worktree is the worker root containing .scratch/worker-project.json. --workspace is the Lean project directory.
Use --brief for plain diagnostics with positions, goals and the path to the diagnostic index.
File paths are relative to the project. --type TYPE --context DECLARATION elaborates a closed type in a proof-erased snapshot of one file.
Add --expression TERM to check a closed term against the type. Add --candidate REF to tag a single saved file check.
Use --health instead of --file to check the pinned compiler and environment. A timeout of zero waits until completion.
These diagnostics are advisory.";
fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace("'", "'\\''"))
}
fn absolute(path: &Path) -> Result<PathBuf, String> {
    let mut out = PathBuf::new();
    for c in env::current_dir()
        .map_err(|e| e.to_string())?
        .join(path)
        .components()
    {
        if c == Component::ParentDir {
            out.pop();
        } else {
            out.push(c);
        }
    }
    Ok(out)
}
fn real(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            let missing = absolute(path).unwrap_or_else(|_| path.to_owned());
            let first = missing
                .ancestors()
                .take_while(|p| !p.exists())
                .last()
                .unwrap_or(&missing);
            format!(
                "ENOENT: no such file or directory, lstat '{}'",
                first.display()
            )
        } else {
            e.to_string()
        }
    })
}
fn project_at(root: &Path) -> Result<Option<PathBuf>, String> {
    let locator = root.join(".scratch/worker-project.json");
    io::canonical(&locator)?;
    let modern = locator.exists();
    let file = if modern {
        locator
    } else {
        root.join("COOPERATION.json")
    };
    io::canonical(&file)?;
    if !file.exists() {
        return Ok(None);
    }
    let encoded = io::text(&file, if modern { 16000 } else { 32_000_000 })?;
    let context: Value = serde_json::from_str(&encoded).map_err(|e| e.to_string())?;
    let relative = if modern {
        if context["schema"] != "theorem-os.worker-project.v1" {
            return Err("math_worker_project_invalid".into());
        }
        &context["projectRelative"]
    } else {
        &context["researchDelivery"]["projectRelative"]
    };
    let relative = relative
        .as_str()
        .filter(|s| !Path::new(s).is_absolute())
        .ok_or("math_worker_project_missing")?;
    let full = absolute(&root.join(relative))?;
    if !full.starts_with(root) {
        return Err("math_worker_project_outside_worktree".into());
    }
    io::canonical(&full)?;
    if !full.is_dir() {
        return Err("math_worker_project_missing".into());
    }
    Ok(Some(full))
}
fn resolve(workspace: Option<&str>, worktree: Option<&str>) -> Result<PathBuf, Value> {
    let infrastructure = |message: String| json!({"status":"infrastructure-error","classification":"infrastructure","exitCode":1,"timedOut":false,"leanStarted":false,"error":health::failure("project",&message)});
    if let Some(workspace) = workspace {
        return real(Path::new(workspace)).map_err(infrastructure);
    }
    let root = real(Path::new(worktree.unwrap())).map_err(infrastructure)?;
    if let Some(project) = project_at(&root).map_err(infrastructure)? {
        return Ok(project);
    }
    for parent in root.ancestors().skip(1).filter(|p| p.parent().is_some()) {
        if !parent.join(".scratch/worker-project.json").exists()
            && !parent.join("COOPERATION.json").exists()
        {
            continue;
        }
        if let Ok(Some(project)) = project_at(parent)
            && root.starts_with(&project)
        {
            let message = format!(
                "Expected the worker worktree root {}; received its subdirectory {}.",
                parent.display(),
                root.display()
            );
            let recovery = format!(
                "Use check-lean --worktree {} --file 'OWNED_FILE.lean', or check-lean --workspace {} --file 'OWNED_FILE.lean'. File paths are relative to the Lean project, without its prefix.",
                shell_quote(parent),
                shell_quote(&project)
            );
            return Err(
                json!({"status":"usage-error","classification":"usage","exitCode":1,"timedOut":false,"leanStarted":false,"error":{"code":"math_worktree_root_required","message":message,"recovery":recovery}}),
            );
        }
        break;
    }
    Err(infrastructure(format!(
        "ENOENT: no such file or directory, open '{}'",
        root.join("COOPERATION.json").display()
    )))
}
struct Options<'a> {
    health: bool,
    brief: bool,
    ty: Option<&'a str>,
    context: Option<&'a str>,
    term: Option<&'a str>,
    files: Vec<String>,
    candidate: Option<&'a str>,
    workspace: Option<&'a str>,
    worktree: Option<&'a str>,
    timeout: Option<Duration>,
}
fn parse(args: &[String]) -> Result<Options<'_>, String> {
    let mut workspace = None;
    let mut worktree = None;
    let mut seconds = "0";
    let mut files = Vec::new();
    let mut candidate = None;
    let (mut ty, mut context, mut term) = (None, None, None);
    let mut health = false;
    let mut brief = false;
    let mut it = args.iter().map(String::as_str).peekable();
    if it.peek() == Some(&"check-lean") {
        it.next();
    }
    while let Some(arg) = it.next() {
        if arg == "--health" {
            health = true;
            continue;
        }
        if arg == "--brief" {
            brief = true;
            continue;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(
            key,
            "--workspace"
                | "--worktree"
                | "--timeout-seconds"
                | "--file"
                | "--type"
                | "--context"
                | "--expression"
                | "--candidate"
        ) {
            return Err(format!("Unknown check-lean argument: {key}"));
        }
        let value = inline
            .or_else(|| it.next().filter(|s| !s.starts_with("--")))
            .ok_or_else(|| format!("{key} requires a value"))?;
        match key {
            "--workspace" => workspace = Some(value),
            "--worktree" => worktree = Some(value),
            "--timeout-seconds" => seconds = value,
            "--candidate" => candidate = Some(value),
            "--file" => files.push(value.to_owned()),
            "--type" => ty = Some(value),
            "--context" => context = Some(value),
            "--expression" => term = Some(value),
            _ => unreachable!(),
        }
    }
    let seconds = if seconds.trim().is_empty() {
        0.0
    } else {
        seconds.trim().parse::<f64>().unwrap_or(f64::NAN)
    };
    if brief && (health || ty.is_some() || context.is_some() || term.is_some()) {
        return Err("--brief applies only to ordinary --file checks".into());
    }
    if workspace.is_some_and(|s| !s.is_empty()) == worktree.is_some_and(|s| !s.is_empty())
        || (!health && files.is_empty())
        || !(0.0..=9_007_199_254_740_991.0).contains(&seconds)
        || seconds.fract() != 0.0
    {
        return Err("Exactly one of --workspace/--worktree, --file (or --health) and a nonnegative --timeout-seconds are required".into());
    }
    if health && (!files.is_empty() || ty.is_some() || context.is_some() || term.is_some()) {
        return Err(
            "--health checks the environment only; omit --file, --type, --context and --expression"
                .into(),
        );
    }
    if (ty.is_some() || context.is_some())
        && (ty.is_none_or(str::is_empty) || context.is_none_or(str::is_empty) || files.len() != 1)
    {
        return Err("--type requires --context and exactly one --file".into());
    }
    if term.is_some() && ty.is_none_or(str::is_empty) {
        return Err("--expression requires --type and --context".into());
    }
    if candidate.is_some_and(|reference| {
        static REF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:message:[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}|(?:research|delivery):[a-f0-9]{64})$").unwrap());
        files.len()!=1 || ty.is_some() || !REF.is_match(reference)
    }) {
        return Err(
            "--candidate requires a team evidence reference and one saved --file probe".into(),
        );
    }
    Ok(Options {
        ty,
        context,
        term,
        health,
        brief,
        files,
        candidate,
        workspace: workspace.filter(|s| !s.is_empty()),
        worktree,
        timeout: (seconds > 0.0).then(|| Duration::from_secs(seconds as u64)),
    })
}
fn guard(project: &Path, files: &[String]) -> Result<(), Value> {
    use theoremos_lean::{constraints, sources};
    let checked = (|| {
        let file = project.join(".lake/source-constraints.json");
        if file.exists() {
            let text = io::text(&file, isize::MAX as usize)
                .map_err(|message| json!({ "message":message }))?;
            let problem =
                serde_json::from_str(&text).map_err(|e| json!({"message":e.to_string()}))?;
            constraints::check(project, &problem)?;
        }
        sources::validate(project.to_str().unwrap_or(""), files)
            .map_err(|message| json!({"message":message}))
    })();
    checked.map_err(|error:Value| {
        let message=error["message"].as_str().unwrap_or("math_diagnostics_failed");
        let mut result=json!({"status":"source-error","classification":"source","exitCode":1,"timedOut":false,"leanStarted":false,
            "error":{"message":message,"code":"math_diagnostics_failed","recovery":format!("Inspect the requested saved sources and their imports in {}. --file paths are relative to this Lean project; do not repeat the project directory prefix. For example: check-lean --workspace {} --file 'Submission.lean'.",shell_quote(project), shell_quote(project))}});
        if let Some(file)=error["file"].as_str() {
            result["error"]["code"]=message.into();
            result["error"]["file"]=file.into();
            result["error"]["recovery"]=recovery(message,error["declaration"].as_str()).into();
            if let Some(line) = error["exampleLine"].as_u64() {
                result["error"]["line"] = line.into();
                result["error"]["recovery"] = format!(
                    "Move the temporary example at {file}:{line} to .scratch/tmp/Probe.lean inside the Lean project. Keep its imports in the probe and check it with check-lean --workspace {} --file '.scratch/tmp/Probe.lean'. Apply the checked proof to the original target.",
                    shell_quote(project)
                ).into();
            }
        }
        result
    })
}

fn recovery(reason: &str, name: Option<&str>) -> String {
    match reason{
        "math_local_module_import_cycle"=>"Remove the added local import that creates a cycle. Owned modules may import frozen dependencies and each other, but a module cannot import one that imports it. Preserve the saved proof work.".into(),
        "math_library_module_changed"=>"This Submission/Library module is a frozen host library: restore its exact bytes from the seed commit with git show. Import it and add new helpers in another owned file.".into(),
        "math_library_declaration_redeclared"=>format!("{} is already declared by a frozen Submission/Library module. Remove or rename the copy and use the library declaration by importing its module.",name.unwrap_or("This declaration")),
        "math_original_context_changed"=>"Restore the original imports, namespace/section placement, variables, opens, scopes and options from the seed commit. Keep new helpers; move helper-specific scopes and instances inside their proofs. Added imports may use Mathlib or any pinned Mathlib.* module, frozen local modules already imported by the original owned sources, or other owned modules; avoid import cycles.".into(),
        _=>format!("Restore the original name, parameters, type and any frozen proof or definition body{} from the seed commit. Preserve new proof work.",name.map(|n|format!(" of {n}")).unwrap_or_default()),
    }
}

async fn execute(project: &Path, source: Env, options: &Options<'_>) -> std::io::Result<Value> {
    use std::cell::Cell;
    use theoremos_lean::worker::{self, Cancellation};
    if !options.health
        && let Err(report) = guard(project, &options.files)
    {
        return Ok(report);
    }
    let home = std::env::home_dir().unwrap_or_default();
    let home = home.to_string_lossy();
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    let (send, rx) = tokio::sync::watch::channel(false);
    let watcher = tokio::spawn(async move {
        tokio::select! {_=term.recv()=>(),_=int.recv()=>()};
        let _ = send.send(true);
    });
    let cancelled = |mut rx: tokio::sync::watch::Receiver<bool>| async move {
        let _ = rx.wait_for(|s| *s).await;
    };
    let ready = health::check(
        project,
        source.clone(),
        &home,
        options.timeout,
        cancelled(rx.clone()),
    )
    .await;
    let attempted = Cell::new(false);
    let report = if options.health || ready["status"] != "ready" {
        ready
    } else {
        let progress = |file: &str| {
            attempted.set(true);
            if !options.brief {
                eprintln!("{}", json!({"event":"lean_check_started","file":file}));
            }
        };
        let cancel = Cancellation::new(rx);
        let checked = if let (Some(ty), Some(context)) = (options.ty, options.context) {
            let q = theoremos_lean::type_worker::Query {
                file: &options.files[0],
                ty,
                context,
                term: options.term,
            };
            theoremos_lean::type_worker::check(
                project,
                q,
                source.clone(),
                options.timeout,
                cancel,
                progress,
            )
            .await
        } else {
            worker::files(
                project,
                &options.files,
                source.clone(),
                options.timeout,
                cancel,
                progress,
            )
            .await
        };
        match checked {
            Ok(mut result) => {
                let failed = result["started"] == false
                    && result["timedOut"] != true
                    && result["aborted"] != true;
                let class = if result["timedOut"] == true {
                    "timeout"
                } else if result["aborted"] == true {
                    "cancelled"
                } else if result["exitCode"] == 0 {
                    "success"
                } else if failed {
                    "infrastructure"
                } else {
                    "lean"
                };
                result["classification"] = class.into();
                if let Some(reference) = options.candidate {
                    result["candidate"] = json!({"ref":reference,"file":options.files[0]});
                }
                if failed {
                    result["status"] = "infrastructure-error".into();
                    result["leanStarted"] = false.into();
                    result["error"] = health::failure(
                        "toolchain",
                        result["stderr"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .unwrap_or("Lean compiler process did not start"),
                    );
                }
                result
            }
            Err(e) => {
                let mut repeated =
                    health::check(project, source, &home, None, std::future::pending()).await;
                let started = if attempted.get() {
                    Value::Null
                } else {
                    false.into()
                };
                if repeated["status"] != "ready" {
                    repeated["leanStarted"] = started;
                    repeated
                } else {
                    json!({"status":"diagnostics-error","classification":"tooling","exitCode":1,"timedOut":false,"leanStarted":started,"error":{"code":"math_diagnostics_failed","message":e}})
                }
            }
        }
    };
    watcher.abort();
    Ok(report)
}
fn brief_report(report: &Value, exit: u8, project: Option<&Path>) -> String {
    let classification = report["classification"].as_str().unwrap_or("tooling");
    let mut lines = vec![format!("check-lean: {classification} (exit {exit})")];
    let error = &report["error"];
    if let (Some(code), Some(message)) = (error["code"].as_str(), error["message"].as_str()) {
        let file = error["file"]
            .as_str()
            .map_or_else(String::new, |file| format!("{file}: "));
        lines.push(format!("{file}{code}: {message}"));
        if let Some(recovery) = error["recovery"].as_str() {
            lines.push(recovery.into());
        }
    }
    let messages = report["messages"].as_array().map_or(&[][..], Vec::as_slice);
    for item in messages.iter().chain(
        report
            .get("firstBlocking")
            .filter(|first| !messages.contains(first)),
    ) {
        let Some(message) = item["message"].as_str() else {
            continue;
        };
        let severity = item["severity"].as_str().unwrap_or("info");
        let mut prefix = String::new();
        if let Some(file) = item["file"].as_str() {
            prefix.push_str(file);
            if let Some(line) = item["line"].as_f64() {
                let column = item["column"].as_f64().unwrap_or_default() + 1.0;
                prefix.push_str(&format!(":{line}:{column}"));
            }
            prefix.push_str(": ");
        }
        prefix.push_str(severity);
        if let Some(code) = item["code"].as_str() {
            prefix.push_str(&format!("({code})"));
        }
        let line = format!("{prefix}: {message}");
        if severity == "warning" && line.chars().count() > 480 {
            lines.push(line.chars().take(480).collect::<String>() + "… [see diagnostics]");
        } else {
            lines.push(line);
        }
    }
    if error.is_null()
        && let Some(stderr) = report["stderr"]
            .as_str()
            .filter(|s| s.starts_with("math_diagnostics_source_changed:"))
    {
        lines.push(stderr.into());
    }
    if let (Some(reference), Some(file)) = (
        report["candidate"]["ref"].as_str(),
        report["candidate"]["file"].as_str(),
    ) {
        lines.push(format!("candidate: {reference} ({file})"));
    }
    if let (Some(project), Some(artifacts)) = (project, report["diagnosticArtifacts"].as_array()) {
        if artifacts
            .iter()
            .any(|artifact| artifact["captureComplete"] == false)
        {
            lines.push("Compiler output capture was truncated.".into());
        } else if report["previewTruncated"] == true {
            lines.push("Diagnostic preview was truncated.".into());
        }
        lines.push(format!(
            "diagnostics: {}",
            project.join(".lake/lean-diagnostics-latest.json").display()
        ));
    }
    lines.join("\n")
}

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|s| s == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    let mut resolved = None;
    let report = match parse(args) {
        Err(message) => {
            json!({"status":"usage-error","classification":"usage","exitCode":1,"timedOut":false,"leanStarted":false,"error":{"code":"math_diagnostics_failed","message":message}})
        }
        Ok(options) => match resolve(options.workspace, options.worktree) {
            Err(report) => report,
            Ok(project) => {
                let source: Env = env::vars_os()
                    .filter_map(|(k, v)| {
                        Some((k.into_string().ok()?, v.into_string().ok()?.into()))
                    })
                    .collect();
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())?;
                let result = runtime
                    .block_on(execute(&project, source, &options))
                    .map_err(|e| e.to_string())?;
                resolved = Some(project);
                result
            }
        },
    };
    let exit = if report["timedOut"] == true {
        124
    } else {
        report["exitCode"].as_u64().unwrap_or(1) as u8
    };
    if args.iter().any(|arg| arg == "--brief") {
        println!("{}", brief_report(&report, exit, resolved.as_deref()));
    } else {
        println!("{report}");
    }
    Ok(exit)
}
