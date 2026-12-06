use std::time::Duration;

const HELP: &str = "theorem-os run check-statement --workspace LEAN_PROJECT --commit FULL_GIT_ID --file FILE [--file FILE ...] [--lake-build TARGET ...] [--timeout-seconds N]

Elaborate committed Lean targets and read the JSON diagnostics on stdout. The
project needs a pinned Lean toolchain and one committed Lake configuration.
Use --lake-build TARGET for each prerequisite to build offline before the check.
Targets can read the committed Lean sources and write artifacts under .lake.
Install and build the locked Git packages in .lake/packages.
An exit code of 0 permits sorry in statement bodies.
theorem-os run --startup-only --workers 1 --workspace DIR --task-file FILE --output FILE --build-manifest FILE [--check-statement] [--resume]
Prepare or resume a local tutorial or a supported single-module Lean task with one independent
Codex worker. --check-statement saves Lean diagnostics for the frozen original without a model turn.
theorem-os run --workers 1 --workspace DIR --task-file FILE --output FILE --build-manifest FILE [--resume]
Local tutorials and prepared Lean tasks run in Rust with the default Sub2API or a Responses profile.
On standard Lean 4.36 tasks, use --harness cli --harness-profile DIR --model MODEL with
a sealed Responses profile and session.mode=fresh. Resume reuses the frozen profile and saved sources.
Prepared Lean-Eval tasks use a single Codex researcher and the benchmark's pinned Lean toolchain.
A Rust build manifest also accepts Mathlib 4.36 or custom Lake tasks with imports the verifier can
rebuild from pinned Git source. Prepare custom tasks with bootstrap-lean-task --lake-project DIR.
Put built packages in the project or set DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS.
For import Mathlib, point DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS at a complete, trusted compiled
package tree. The run binds a read-only image of it. Reuse that image with --proof-environment-cache-dir.
For explicit Mathlib imports that need Lake build artifacts, use --compiled-mathlib with the same
trusted package tree. Include the flag again when resuming.
The native solver verifies completed candidates with Lean. A Rust-only build with the default
Sub2API profile also generates explanations after acceptance. Use --explanation-language zh|en
to select the language or --no-explanations to skip this step.
Use --continuation-manifest FILE to attach advisory material to the frozen task.
Resume reads the saved attachments even when the source files have moved.
Use --module-plan FILE with --workers 1 and a Rust build manifest to freeze a solo module plan.
Resume reuses the plan from the saved run.
With a Rust build manifest, add --research-mode skill to use the packaged research Skill.
Use --skill-loading native|file to select its delivery. Resume keeps the saved mode and loading.
theorem-os run --agent-team N --workspace DIR --task-file FILE --output FILE --build-manifest FILE [--plan-approval] [--startup-only] [--resume]
Run a live Codex team with a manifest from build --native-only. Use --codex FILE
to select a TheoremOS AgentControl backend. The Lead integrates member findings
and Lean checks the final proof independently. With --plan-approval, approve the
saved route with theorem-os edit --run FILE --approve-plan VERSION.
Use --skill-preferred-profiles ID,ID to suggest pinned Skill roles and
--skill-expert-cards-file FILE to provide versioned advisory expert knowledge.
Resume reuses the frozen preferences and cards when you omit these options.
Use --startup-only to preflight the team without a model turn, then replace it
with --resume to start solving.
Full bundles retain the legacy team path.";

pub fn run(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|arg| arg == "--help") {
        println!("{HELP}");
        return Ok(0);
    }
    if args.iter().any(|arg| arg == "--startup-only")
        && args.first().is_some_and(|arg| arg != "check-statement")
    {
        return crate::startup::run(args);
    }
    if args.first().is_none_or(|arg| arg != "check-statement") {
        let native = native_manifest(args);
        return match crate::startup::direct(args) {
            Some(result) => result,
            None if native => Err(
                "The Rust-only build supports prepared Lean tasks with --workers 1 or --agent-team N \
                 using a Codex Responses profile, standalone Lean-Eval with one Codex researcher, \
                 and standard Lean 4.36 tasks with a fresh sealed --harness cli profile."
                    .into(),
            ),
            None => crate::research_owner::run(args),
        };
    }
    let mut workspace = None;
    let mut commit = None;
    let mut files = Vec::new();
    let mut targets = Vec::new();
    let mut timeout = Duration::ZERO;
    let mut args = args[1..].iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(
            key,
            "--workspace" | "--commit" | "--file" | "--lake-build" | "--timeout-seconds"
        ) {
            return Err(format!("Unknown check-statement argument: {key}"));
        }
        let value = match inline {
            Some(v) => v,
            None => args
                .next()
                .filter(|v| !v.starts_with("--"))
                .ok_or_else(|| format!("{key} is required"))?,
        };
        match key {
            "--workspace" => workspace = Some(value),
            "--commit" => commit = Some(value),
            "--file" => files.push(value.into()),
            "--lake-build" => targets.push(value.into()),
            "--timeout-seconds" => {
                timeout =
                    Duration::from_secs(value.parse().map_err(|_| "invalid --timeout-seconds")?)
            }
            _ => unreachable!(),
        }
    }
    let report = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?
        .block_on(theoremos_solver::statement::check_with_lake_targets(
            workspace.ok_or("--workspace is required")?,
            commit.ok_or("--commit is required")?,
            &files,
            &targets,
            timeout,
        ))?;
    println!("{report}");
    Ok(
        if report["exitCode"].as_i64() == Some(0) && report["timedOut"] != true {
            0
        } else {
            1
        },
    )
}

pub(super) fn native_manifest(args: &[String]) -> bool {
    theoremos_solver::options(args, "native-cli").is_ok_and(|v| {
        v["build-manifest"]
            .as_str()
            .is_some_and(|file| crate::build::is_native_manifest(std::path::Path::new(file)))
    })
}

pub(super) fn explicit_team(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "--agent-team" || arg.starts_with("--agent-team="))
}

/// Route explicit offline preflights for prepared projects to the same backend as the tutorial.
pub fn package_preflight(args: &[String]) -> Option<Result<u8, String>> {
    let native_build = native_manifest(args);
    let values =
        theoremos_solver::options(args, if native_build { "native-cli" } else { "cli" }).ok()?;
    let native_team = explicit_team(args) && native_build;
    if values["startup-only"] != true || (values["workers"] != "1" && !native_team) {
        return None;
    }
    for key in ["workspace", "output", "task-file", "build-manifest"] {
        if values[key].as_str().is_none_or(|v| v.trim().is_empty()) {
            return None;
        }
    }
    let workspace = std::path::Path::new(values["workspace"].as_str()?);
    let file = workspace.join("active-problem.json");
    let receipt: serde_json::Value =
        serde_json::from_slice(&crate::edit::read(&file, u64::MAX).ok()?).ok()?;
    if !(matches!(
        receipt["schema"].as_str(),
        Some("theorem-os.local-example.v1" | "theorem-os.lean-task.v1")
    ) || (native_build && crate::lean_eval::solver::matches(&receipt)))
    {
        return None;
    }
    if values["resume"] == true {
        let file = std::path::PathBuf::from(format!("{}.runtime", values["output"].as_str()?))
            .join("state.json");
        let state: serde_json::Value =
            serde_json::from_slice(&crate::edit::read(&file, u64::MAX).ok()?).ok()?;
        if state["turns"] != 0
            || state.get("threadId").is_some()
            || (!native_team
                && state["agentSessionPlan"]["skillLoading"] != "none"
                && !(native_build && theoremos_solver::direct_context::native_solo_skill(&state)))
        {
            return None;
        }
    }
    match crate::startup::run(args) {
        Err(e) if e == crate::startup::RESTRICTED => None,
        other => Some(other),
    }
}

/// Packaged dispatch keeps implicit defaults and historical collaboration in their existing host.
pub fn supports_host_request(args: &[String]) -> bool {
    let Ok(values) = theoremos_solver::options(args, "cli") else {
        return false;
    };
    if values["startup-only"] == true
        || ["workspace", "output", "task-file", "build-manifest"]
            .iter()
            .any(|key| values[key].as_str().is_none_or(|v| v.trim().is_empty()))
    {
        return false;
    }
    let saved = if values["resume"] == true {
        let Some(output) = values["output"].as_str() else {
            return false;
        };
        let file = std::path::PathBuf::from(format!("{output}.runtime")).join("state.json");
        let Ok(bytes) = crate::edit::read(&file, u64::MAX) else {
            return false;
        };
        let Ok(saved) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return false;
        };
        saved
    } else {
        serde_json::Value::Null
    };
    let Ok(root) = crate::build::root(None) else {
        return false;
    };
    // A historical build may predate the private protocol. Its existing launcher must receive
    // the exact original arguments. This check selects a router, never a trusted executable.
    if !std::fs::read(root.join("out/main/math-solver.js"))
        .is_ok_and(|bundle| bundle.windows(OWNER_FLAG.len()).any(|w| w == OWNER_FLAG))
    {
        return false;
    }
    supports_owner(args, &values, &saved)
}

const OWNER_FLAG: &[u8] = b"--theoremos-research-owner=";

pub(super) fn supports_owner(
    args: &[String],
    values: &serde_json::Value,
    saved: &serde_json::Value,
) -> bool {
    if !saved.is_null()
        && (saved["workerCount"].as_u64().is_some_and(|n| n > 1)
            || saved["workers"].as_array().is_some_and(|a| !a.is_empty())
            || saved["portfolioExploration"] == true
            || saved["researchDelegation"]["mode"] == "read-only"
            || ((!saved["agentTeam"].is_null()
                || !saved["cooperation"].is_null()
                || saved["planApproval"] == true
                || saved["researchDelegation"]["mode"] == "team")
                && saved["agentTeam"]["transport"] != "native-agent-control"))
    {
        return false;
    }
    let given = args
        .iter()
        .any(|arg| arg == "--model" || arg.starts_with("--model="));
    theoremos_solver::strategy(values, saved, given, false).is_ok_and(|s| {
        s["coordination"] == "independent"
            && (s["delegationMode"] == "team"
                || ((values["workers"] == "1" || !saved.is_null())
                    && s["delegationMode"].is_null()))
    })
}
