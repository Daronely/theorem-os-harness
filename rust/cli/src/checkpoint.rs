use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

const HELP: &str = "Usage: theorem-os checkpoint --log FILE --request-id ID [--worktree DIR]";
const NOTES_ERROR: &str =
    "Save your current research in a nonempty RESEARCH.md before acknowledging the checkpoint.";
const USE_REQUEST: &str = "Use the checkpoint command from the current host request.";
const NOTES_LIMIT: u64 = 1_000_000;
const LINE_LIMIT: usize = 16_000_000;

fn absolute_join(worktree: &Path, name: &str) -> Option<PathBuf> {
    if !worktree.is_absolute() {
        return None;
    }
    let mut out = PathBuf::new();
    for part in worktree.join(name).components() {
        match part {
            Component::RootDir => out.push("/"),
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(v) => out.push(v),
            Component::CurDir => {}
            Component::Prefix(_) => return None,
        }
    }
    Some(out)
}
fn canonical(path: &Path) -> bool {
    for ancestor in path.ancestors() {
        match fs::symlink_metadata(ancestor) {
            Ok(_) => return ancestor.canonicalize().is_ok_and(|p| p == ancestor),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}
fn notes_digest(worktree: &Path) -> Option<String> {
    let path = absolute_join(worktree, "RESEARCH.md")?;
    if !canonical(&path) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let stat = file.metadata().ok()?;
    if !stat.is_file() || stat.nlink() != 1 || stat.len() > NOTES_LIMIT {
        return None;
    }
    let mut data = Vec::new();
    file.take(NOTES_LIMIT + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > NOTES_LIMIT {
        return None;
    }
    let text = String::from_utf8_lossy(&data);
    // Node hashes the decoded text, including whitespace, if ECMAScript trim yields a nonempty string.
    let js_whitespace = |c: char| matches!(c,'\u{9}'..='\u{d}'|'\u{20}'|'\u{a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}');
    if text.trim_matches(js_whitespace).is_empty() {
        return None;
    }
    Some(format!("{:x}", Sha256::digest(text.as_bytes())))
}
fn queue(worktree: &Path, log: &str, request: &str) -> Result<Value, String> {
    let digest = notes_digest(worktree).ok_or(NOTES_ERROR)?;
    if !log
        .strip_prefix("DELIVERIES-")
        .and_then(|s| s.strip_suffix(".jsonl"))
        .is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err("math_delivery_log_invalid".into());
    }
    let path = absolute_join(worktree, log)
        .filter(|p| canonical(p))
        .ok_or("math_path_invalid")?;
    let mut line =
        json!({"kind":"checkpoint","requestId":request,"notesDigest":digest}).to_string();
    line.push('\n');
    if line.len() > LINE_LIMIT {
        return Err("math_delivery_line_too_large".into());
    }
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .map_err(|e| format!("{}: {}", path.display(), e))?;
    let stat = file.metadata().map_err(|e| e.to_string())?;
    if !stat.is_file() || stat.nlink() != 1 {
        return Err("math_delivery_log_invalid".into());
    }
    file.write_all(line.as_bytes())
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(json!({"status":"queued","file":log}))
}
fn command(args: &[String]) -> Result<(), String> {
    let (mut worktree, mut log, mut request, mut help) = (None, None, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            if let Some(extra) = args.next() {
                return Err(format!(
                    "Unexpected argument '{extra}'. This command does not take positional arguments"
                ));
            }
            break;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        match key {
            "--help" | "-h" => {
                if inline.is_some() {
                    return Err("Option '-h, --help' does not take an argument".into());
                }
                help = true
            }
            "--worktree" | "--log" | "--request-id" => {
                let v = if let Some(s) = inline {
                    s
                } else {
                    let s = args
                        .next()
                        .ok_or_else(|| format!("Option '{key} <value>' argument missing"))?;
                    if s.starts_with('-') && s != "-" {
                        return Err(format!(
                            "Option '{key}' argument is ambiguous.\nDid you forget to specify the option argument for '{key}'?\nTo specify an option argument starting with a dash use '{key}=-XYZ'."
                        ));
                    }
                    s
                };
                match key {
                    "--worktree" => worktree = Some(PathBuf::from(v)),
                    "--log" => log = Some(v),
                    _ => request = Some(v),
                }
            }
            _ if arg.starts_with('-') && arg != "-" => {
                return Err(format!("Unknown option '{key}'"));
            }
            _ => {
                return Err(format!(
                    "Unexpected argument '{arg}'. This command does not take positional arguments"
                ));
            }
        }
    }
    if help {
        println!("{HELP}");
        return Ok(());
    }
    let log = log.filter(|s| !s.is_empty()).ok_or(USE_REQUEST)?;
    let request = request.filter(|s| !s.is_empty()).ok_or(USE_REQUEST)?;
    let worktree = match worktree {
        Some(p) => p,
        None => env::current_dir().map_err(|e| e.to_string())?,
    };
    println!("{}", queue(&worktree, log, request)?);
    Ok(())
}
pub fn run(args: &[String]) -> Result<(), String> {
    command(args).map_err(|e| json!({"status":"error","error":e}).to_string())
}
