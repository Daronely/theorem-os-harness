//! Translate Lean process results into the statuses written to verifier receipts.
use regex::Regex;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::LazyLock};

pub const MEMORY_LIMIT: &str = "Lean exhausted the verifier memory limit; reduce the checked computation or split it across separately compiled modules.";
pub const STACK_LIMIT: &str = "Lean exhausted the verifier stack limit; reduce the recursion depth of the checked term or split it across separately compiled modules.";
static UNAVAILABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("(?i)command not found|not recognized|no such file|could not find").unwrap()
});
static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)error: unknown module prefix '([A-Za-z_][A-Za-z0-9_'.]*)'").unwrap()
});
static OBJECT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?-u:\b)error: object file '[^'\n]+\.olean' of module ([A-Za-z_][A-Za-z0-9_'.]*) does not exist").unwrap()
});

fn missing_dependency(output: &str, root: &str, packages: Option<&str>) -> bool {
    let Some(packages) = packages.filter(|p| !p.is_empty()) else {
        return false;
    };
    let mut names = PREFIX
        .captures_iter(output)
        .chain(OBJECT.captures_iter(output))
        .peekable();
    if names.peek().is_none() {
        return false;
    }
    let Some(manifest) = fs::read(Path::new(root).join("lake-manifest.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return false;
    };
    let Some(entries) = manifest["packages"].as_array() else {
        return false;
    };
    names.any(|m| {
        let relative = format!("{}.lean", m[1].replace('.', "/"));
        entries
            .iter()
            .filter_map(|e| e["name"].as_str())
            .filter(|n| {
                !n.is_empty()
                    && n.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
            .any(|name| {
                let dir = Path::new(packages).join(name);
                dir.join(&relative)
                    .canonicalize()
                    .is_ok_and(|source| source.starts_with(&dir) && source.is_file())
            })
    })
}
fn status(status: &str, error: &str) -> Value {
    let verifier = if status == "unavailable" {
        "unavailable"
    } else {
        "lean-kernel"
    };
    let mut row = json!({"status":status,"verifier":verifier});
    if !error.is_empty() {
        row["error"] = error.into();
    }
    row
}
pub fn classify(
    result: &Value,
    command: &str,
    root: &str,
    packages: Option<&str>,
    expired: bool,
    export_error: Option<&str>,
) -> Value {
    let stdout = result["stdout"].as_str().unwrap_or_default();
    let stderr = result["stderr"].as_str().unwrap_or_default();
    if matches!(result["errorCode"].as_str(), Some("ENOENT" | "EACCES"))
        || result["exitCode"] == 127
            && (UNAVAILABLE.is_match(stderr) || UNAVAILABLE.is_match(stdout))
    {
        return status(
            "unavailable",
            &format!("{command} is not installed or could not be started."),
        );
    }
    if result["aborted"] == true {
        return status("blocked", "Formal verification was aborted.");
    }
    if result["timedOut"] == true {
        return status(
            "blocked",
            if expired {
                "Formal verification batch deadline exceeded."
            } else {
                "Lean verification timed out."
            },
        );
    }
    if let Some(error) = result["errorMessage"].as_str().filter(|s| !s.is_empty()) {
        return status("blocked", &format!("Lean could not be executed: {error}"));
    }
    if result["exitCode"] == 0 {
        return match export_error.filter(|s| !s.is_empty()) {
            Some(message) => status("blocked", message),
            None => status("kernel_verified", ""),
        };
    }
    if stderr.split('\n').any(|s| {
        [
            "error: external command 'git'",
            "error: toolchain ",
            "error: failed to fetch",
            "error: failed to download",
            "error: failed to clone",
            "git: 'remote-https' is not a git command",
        ]
        .iter()
        .any(|prefix| s.starts_with(prefix))
    }) {
        return status(
            "blocked",
            "Lean verification environment could not initialize; retry the same frozen candidate after restoring dependencies.",
        );
    }
    let output = [
        stdout,
        stderr,
        result["diagnostics"].as_str().unwrap_or_default(),
    ]
    .join("\n");
    if missing_dependency(&output, root, packages) {
        return status(
            "blocked",
            "Lean verification cannot load a module supplied by the pinned dependencies; restore the compiled cache or search path and retry the same frozen candidate.",
        );
    }
    if output
        .split('\n')
        .any(|s| s.starts_with("INTERNAL PANIC: out of memory"))
    {
        return status("failed", MEMORY_LIMIT);
    }
    if output
        .split('\n')
        .any(|s| s.starts_with("Stack overflow detected. Aborting."))
    {
        return status("failed", STACK_LIMIT);
    }
    let exit = result["exitCode"]
        .as_i64()
        .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    status("failed", &format!("Lean exited with status {exit}."))
}
