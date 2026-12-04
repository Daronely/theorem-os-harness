//! Failure classification shared by the hosted comparator and the independent solver.
use regex::Regex;
use std::sync::LazyLock;

// Match the host's multiline anchors and whitespace, including CR-only output.
static INFRASTRUCTURE: LazyLock<Regex> = LazyLock::new(|| {
    let ws = r"[\p{Zs}\t-\r\x{2028}\x{2029}\x{feff}]*";
    Regex::new(&format!(
        r"(?:\A|[\r\n\x{{2028}}\x{{2029}}])(?:{}|{}|{}|{})(?:\z|[\r\n\x{{2028}}\x{{2029}}])",
        format_args!(r"libc\+\+abi: [^\n]*failed to create thread: Resource temporarily unavailable{ws}"),
        format_args!(r"could not execute external process '(?:lean|lake|git|landrun|comparator)'{ws}"),
        r"fatal: unable to access '[^'\n]+': (?:Could not resolve host:|Failed to connect to |Network is unreachable)[^\n]*",
        format_args!(r"(?:cp|mkdir|chmod|rm): [^\n]*: Read-only file system{ws}")
    )).unwrap()
});

pub fn execution_failure(
    started: bool,
    exit_code: Option<i32>,
    signalled: bool,
    stderr: &str,
    timed_out: bool,
    aborted: bool,
) -> Option<&'static str> {
    if timed_out {
        Some("math_evaluation_timeout")
    } else if !started
        || aborted
        || signalled
        || matches!(exit_code, None | Some(126 | 127))
        || (exit_code != Some(0) && INFRASTRUCTURE.is_match(stderr))
    {
        Some("math_evaluator_environment_unavailable")
    } else {
        None
    }
}
