use std::{env, path::Path, process::ExitCode};
use theorem_os::{WORKER_COMMANDS, worker_command};

fn run() -> Result<u8, String> {
    let mut args = env::args();
    let executable = args.next().unwrap_or_default();
    let stem = Path::new(&executable)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let command = if WORKER_COMMANDS.contains(&stem) {
        stem.to_owned()
    } else {
        args.next().unwrap_or_default()
    };
    if command == "--list" {
        println!("{}", WORKER_COMMANDS.join("\n"));
        return Ok(0);
    }
    if let Some(result) = worker_command(&command, &args.collect::<Vec<_>>()) {
        return result;
    }
    let help = matches!(command.as_str(), "" | "help" | "-h" | "--help");
    if !help {
        eprintln!("Unknown command: {command}");
    }
    eprintln!("Commands: {}", WORKER_COMMANDS.join(", "));
    Ok(u8::from(!help))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
