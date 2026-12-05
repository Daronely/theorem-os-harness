//! Private Docker exec protocol for native proof containers.
use super::{Result, err, read_json, string, workspace_root};
use crate::edit;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    time::Duration,
};

const CAPTURE_SOCKET: &str = "capture.sock";
const MAX_COMMAND_BYTES: u64 = 1024 * 1024;
const MAX_REPLY_BYTES: u64 = 16 * 1024 * 1024;

pub(super) fn socket_path(directory: &Path) -> PathBuf {
    directory.join(CAPTURE_SOCKET)
}

fn respond(root: &Path, request: &Value) -> Result<Value> {
    let active = read_json(&root.join("active-run.json"), 32 * 1024)?;
    let directory = Path::new(string(&active, "directory")?);
    let output = directory.join("result.json");
    if active["schema"] != "theorem-os.web-active-run.v1"
        || active["output"] != json!(output)
        || directory.parent() != Some(root)
        || fs::canonicalize(directory).map_err(err)? != directory
    {
        return Err("math_web_active_run_invalid".into());
    }
    match request["type"].as_str() {
        Some("capture") if request.as_object().is_some_and(|object| object.len() == 1) => {
            let stream = UnixStream::connect(socket_path(directory)).map_err(err)?;
            stream
                .set_read_timeout(Some(Duration::from_secs(8)))
                .map_err(err)?;
            let reply = read(stream, MAX_REPLY_BYTES)?;
            if reply["status"] == "captured"
                && (reply["id"] != "capture"
                    || reply["observation"]["webRunId"] != active["webRunId"])
            {
                return Err("math_web_active_run_invalid".into());
            }
            Ok(reply)
        }
        Some("plan-approval") if request.as_object().is_some_and(|object| object.len() == 2) => {
            let entry = &request["approval"];
            let run = edit::Run::open(string(&active, "output")?).map_err(err)?;
            match edit::queue(run, entry) {
                Ok(receipt) => Ok(receipt),
                Err(reason) => {
                    let reason = reason.to_string();
                    match reason.as_str() {
                        "math_plan_approval_invalid"
                        | "math_plan_approval_id_conflict"
                        | "math_plan_approval_not_required"
                        | "math_plan_approval_run_inactive"
                        | "math_plan_approval_already_approved"
                        | "math_plan_approval_plan_unavailable"
                        | "math_plan_approval_version_conflict"
                        | "math_plan_approval_limit"
                        | "math_runtime_lease_busy" => Ok(json!({
                            "id":entry["id"].as_str().unwrap_or("command"),
                            "status":"rejected","reason":reason,"planVersion":entry["planVersion"],
                        })),
                        _ => Err("math_web_command_failed".into()),
                    }
                }
            }
        }
        _ => Err("math_web_command_invalid".into()),
    }
}

fn read(input: impl Read, limit: u64) -> Result<Value> {
    let mut bytes = Vec::new();
    input.take(limit + 1).read_to_end(&mut bytes).map_err(err)?;
    if bytes.len() as u64 > limit {
        return Err("math_web_command_too_large".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "math_web_command_invalid".into())
}

pub(crate) fn run(args: &[String]) -> Result<u8> {
    if !args.is_empty() {
        return Err("math_web_command_invalid".into());
    }
    let reply = workspace_root()
        .and_then(|root| respond(&root, &read(io::stdin().lock(), MAX_COMMAND_BYTES)?))
        .unwrap_or_else(
            |_| json!({"id":"command","status":"rejected","reason":"math_web_command_unavailable"}),
        );
    println!("{reply}");
    Ok(0)
}
