mod auto_library;
mod batch;
mod bootstrap;
mod build;
mod comparison;
mod component;
mod doctor;
mod edit;
mod example;
mod first_proof;
mod formal_eval;
mod formalize;
use theoremos_library::imo;
mod informalize;
mod inspect;
mod lean_eval;
mod list_lean_eval;
mod recover;
mod report_flags;
mod research_owner;
mod role_host;
mod role_launcher;
mod run;
mod seed;
mod startup;
mod summarize;
mod web_proof;
mod workflow_host;

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitCode};

const PACKAGE_HELP: &str = include_str!("../../../bin/math-help.txt");

const HELP: &str = "theorem-os <command> [arguments]

Native Rust commands:
  auto-library     Pack published Auto modules and inspect their use in a solver run
  batch            Schedule independent prepared launches in separate processes
  bootstrap-lean-task Prepare a new workspace from a Lean source and task description
  bootstrap-lean-eval Prepare a public Lean-Eval project and its separate verifier
  bootstrap-imo    Prepare a workspace from the pinned public IMO2026 source
  build            Freeze mathematical sources and build the solver
  check-lean       Check Lean files, elaborate a closed term or probe the environment
  check-finite     Replay finite Boolean constraints and return witnesses
  checkpoint       Queue the host-requested acknowledgment
  component         Create and check a local Rust search-order component
  compare           Report on saved comparison runs and check archived report freshness
  sample-putnam     Aggregate saved PutnamBench comparisons
  continuation     Read or search verified historical text snapshots
  continuation-seed Initialize an idle run from frozen historical sources
  declarations     Search saved owned declarations or retrieve an exact name
  example          Prepare, check or replay the local Lean tutorial
  doctor           Check the local tools, provider profile, sandbox and Lean project
  edit             Queue an approval for an exact saved team plan version
  evaluate-formalization Prepare and score blind formalization candidates
  formalize         Prepare, inspect and export a frozen formalization
  first-proof      Prepare and inspect offline First Proof cases
  freeze-retrieval   Freeze the verified local Lean retrieval corpus
  hub              Export, validate and import HuggingMath bundles
  inspect            Inspect stored runs or export their versioned plans
  kernel-certificate Generate chunked Lean certificate modules
  knowledge          Read, inspect and pack archived theorem catalogs
  library          Search a pinned library, read source, or request installation
  library-pack     Extract, backport or inspect reusable Lean source packs
  library-catalog    Build, inspect, search or select a versioned library release
  informalize        Write and review an explanation of a compiled Lean proof
  list-lean-eval   List V1 obligations and public formalization gap warnings
  recover          Restore a historical snapshot into a new workspace
  run --workers 1     Run an independent researcher; see run --help for native tutorial support
  run --agent-team N  Run a live Codex team using a Rust-only build
  run --startup-only  Prepare or resume a pristine standalone tutorial with --workers 1
  run check-statement Elaborate committed Lean files with locally installed, pinned packages
  plan-validate    Validate a cooperative plan or revision against its saved workspace
  search-lean      Search declarations in verified local Lean packages
  summarize        Summarize saved proof-run receipts

Use theorem-os <command> --help for arguments.
To replay a legacy workflow in a checkout, use bin/theorem-os --compatibility <command>.";

fn dispatch(args: &[String]) -> Result<u8, String> {
    let worker = std::env::current_exe()
        .is_ok_and(|exe| exe.file_name().is_some_and(|name| name == "math.native"));
    if !worker {
        theoremos_lean::image::enable_native_holder();
    }
    let (legacy, args) = match args {
        [entry, root, rest @ ..] if !worker && entry == "__checkout" => {
            build::set_package_root(Path::new(root))?;
            (None, rest)
        }
        [entry, script, rest @ ..] if !worker && entry == "__package" => {
            let script = Path::new(script);
            let root = script
                .parent()
                .and_then(Path::parent)
                .ok_or("Invalid package directory")?;
            build::set_package_root(root)?;
            (Some(script), rest)
        }
        _ => (None, args),
    };
    let Some((command, args)) = args.split_first() else {
        if legacy.is_some() {
            print!("{PACKAGE_HELP}");
        } else {
            println!("{HELP}");
        }
        return Ok(0);
    };
    let help = ["--help".to_owned()];
    let args = if args == ["-h"] { &help[..] } else { args };
    if let Some(result) = theorem_os::worker_command(command, args) {
        return result;
    }
    if worker {
        return Err(format!(
            "Unknown worker command: {command}. Available: {}",
            theorem_os::WORKER_COMMANDS.join(", ")
        ));
    }
    // Replace the process only for a command or mode that still uses the original host.
    // An error from a native command must never replay a write or launch a second run.
    let legacy_command = || {
        let script = legacy.expect("package entry");
        let error = Command::new("bun")
            .arg(script)
            .arg(command)
            .args(args)
            .exec();
        Err(format!(
            "Cannot start Bun for theorem-os {command}: {error}"
        ))
    };
    match command.as_str() {
        "help" | "-h" | "--help" if legacy.is_some() => print!("{PACKAGE_HELP}"),
        "help" | "-h" | "--help" => println!("{HELP}"),
        "__role-launch" if legacy.is_none() => return role_launcher::run(args),
        "__role-canary" if legacy.is_none() => return role_host::canary(args),
        "__web-proof-worker" if legacy.is_none() => return web_proof::run(args),
        "__web-proof-command" if legacy.is_none() => return web_proof::command::run(args),
        "__web-explanation-worker" if legacy.is_none() => {
            return informalize::web_worker::run(args);
        }
        "__web-formalization-worker" if legacy.is_none() => {
            return formalize::web_worker::run(args);
        }
        "__sealed-environment" if legacy.is_none() => {
            return Ok(theoremos_lean::image::native_custodian(args));
        }
        "__independent-turn" if legacy.is_none() => return startup::direct_owner(args),
        "run" if legacy.is_some() => {
            if args.first().is_some_and(|a| a == "check-statement")
                || args.iter().any(|a| a == "--help")
            {
                return run::run(args);
            }
            if let Some(result) = run::package_preflight(args) {
                return result;
            }
            if run::native_manifest(args) {
                return run::run(args);
            }
            if let Some(result) = startup::direct(args) {
                return result;
            }
            return if run::supports_host_request(args) {
                research_owner::run(args)
            } else {
                legacy_command()
            };
        }
        "run" => return run::run(args),
        "example" if legacy.is_some() && !example::supports_host_request(args) => {
            return legacy_command();
        }
        "example" => return example::run(args),
        "informalize" => return informalize::run(args),
        "evaluate-formalization" if legacy.is_some() && !formal_eval::supports(args) => {
            return workflow_host::run(
                &build::root(None).map_err(|e| e.to_string())?,
                command,
                args,
            );
        }
        "evaluate-formalization" => return formal_eval::run(args),
        "formalize" if legacy.is_some() && !formalize::supports(args) => {
            return workflow_host::run(
                &build::root(None).map_err(|e| e.to_string())?,
                command,
                args,
            );
        }
        "formalize" => return formalize::run(args),
        "component" => return component::run(args),
        "first-proof" => return first_proof::run(args),
        "compare" | "sample-putnam" => return comparison::run(command, args),
        "doctor" => return doctor::run(args),
        "edit" => edit::run(args)?,
        "inspect" => inspect::run(args)?,
        "recover" => return recover::run(args),
        "continuation-seed" => match seed::run(args)? {
            Some(code) => return Ok(code),
            None if legacy.is_some() => return legacy_command(),
            None => {
                return Err(
                    "Use bin/theorem-os --compatibility to continue with the historical build."
                        .into(),
                );
            }
        },

        "bootstrap-lean-task" => bootstrap::run(args)?,
        "bootstrap-lean-eval" => lean_eval::run(args)?,
        "bootstrap-imo" => imo::run(args)?,
        "batch" => return batch::run(args),
        "build" => build::run(args)?,
        "freeze-retrieval" if args.contains(&"--help".to_string()) => {
            println!("{}", theorem_os::retrieval::FREEZE_USAGE)
        }
        "freeze-retrieval" => println!("{}", theorem_os::retrieval::freeze(args)?),
        "__auto-library" if legacy.is_none() => auto_library::operation(args)?,
        "auto-library"
            if legacy.is_some()
                && theoremos_library::auto::cli::needs_session_host(args)
                && !auto_library::supports(args) =>
        {
            return legacy_command();
        }
        "auto-library" if theoremos_library::auto::cli::needs_session_host(args) => {
            return auto_library::run(args);
        }
        "auto-library" if legacy.is_some() && !theoremos_library::auto::cli::supports(args) => {
            return legacy_command();
        }
        "auto-library" => theoremos_library::auto::cli::run(
            args,
            &build::native_root().map_err(|e| e.to_string())?,
            &|file, root| build::verify_solver_manifest(file, root).map_err(|e| e.to_string()),
        )?,
        "library-pack" => theoremos_library::packing::run(args)?,
        "library-catalog" => theorem_os::library_catalog::run(args)?,
        "list-lean-eval" => list_lean_eval::run(args)?,
        "summarize" => summarize::run(args)?,
        _ => {
            return Err(format!(
                "Unknown Rust command: {command}. Run theorem-os --help to list native commands."
            ));
        }
    }
    Ok(0)
}

fn main() -> ExitCode {
    match dispatch(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
