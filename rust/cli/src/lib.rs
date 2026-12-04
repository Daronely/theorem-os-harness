pub mod check_lean;
mod checkpoint;
mod continuation;
mod declarations;
mod finite;
mod kernel_certificate;
pub use library::author as library_catalog;
use theoremos_library as library;
mod plan_validate;
mod search_lean;
pub use theoremos_retrieval as retrieval;

pub const WORKER_COMMANDS: &[&str] = &[
    "check-finite",
    "check-lean",
    "checkpoint",
    "continuation",
    "declarations",
    "hub",
    "kernel-certificate",
    "knowledge",
    "library",
    "plan-validate",
    "search-lean",
];

pub fn worker_command(command: &str, args: &[String]) -> Option<Result<u8, String>> {
    Some(match command {
        "knowledge" => library::knowledge::cli::run(args).map(|()| 0),
        "hub" => library::hub::command(args),
        "plan-validate" => plan_validate::run(args),
        "check-lean" => check_lean::run(args),
        "search-lean" => search_lean::run(args).map(|()| 0),
        "check-finite" => finite::run(args),
        "continuation" => continuation::run(args).map(|()| 0),
        "declarations" => declarations::run(args).map(|()| 0),
        "kernel-certificate" => kernel_certificate::run(args).map(|()| 0),
        "library" => library::run(args).map(|()| 0),
        "checkpoint" => Ok(if let Err(event) = checkpoint::run(args) {
            // The host consumes rejection events on stdout as well as queued events.
            println!("{event}");
            1
        } else {
            0
        }),
        _ => return None,
    })
}
