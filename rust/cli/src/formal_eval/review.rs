//! Direct blind review using the saved preset protocol and its original on-disk checkpoints.
mod legacy;
mod model;
mod structured;
use crate::{
    edit::Lease,
    report_flags::{Flags, required},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::unix::fs::DirBuilderExt,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{
    formal_eval::{self, Prepared, review_state},
    io,
};
type Result<T> = std::result::Result<T, String>;
fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn digest(v: &Value) -> String {
    hash(canonical_json(v))
}
fn uuid() -> Result<String> {
    fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|id| id.trim().to_owned())
        .map_err(|e| e.to_string())
}
fn mkdir(path: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
fn decode(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
fn read(file: &Path, limit: usize) -> Result<Value> {
    decode(&io::text(file, limit)?)
}
fn durable(file: &Path, value: &Value) -> Result<()> {
    let parent = file.parent().unwrap();
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(canonical_json(value).as_bytes())
        .and_then(|()| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    temp.persist(file).map_err(|e| e.error.to_string())?;
    fs::File::open(parent)
        .and_then(|f| f.sync_all())
        .map_err(|e| e.to_string())
}
static STOPPED: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOPPED.store(true, Ordering::Relaxed);
}
struct Signals(libc::sighandler_t, libc::sighandler_t);
impl Signals {
    fn watch() -> Self {
        STOPPED.store(false, Ordering::Relaxed);
        unsafe {
            Self(
                libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t),
                libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t),
            )
        }
    }
}
impl Drop for Signals {
    fn drop(&mut self) {
        unsafe {
            libc::signal(libc::SIGINT, self.0);
            libc::signal(libc::SIGTERM, self.1);
        }
    }
}

pub(super) fn supports(f: &Flags) -> bool {
    f.get("execution") == Some(&"replay") || model::available(f)
}
fn previous(run: &Path) -> Result<Option<Value>> {
    let file = run.join("request.json");
    if !file.try_exists().map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let saved = decode(&review_state::read_frozen(&file, 32_000_000)?)?;
    if !matches!(
        saved["schema"].as_str(),
        Some("theorem-os.formalization-review-run.v1" | "theorem-os.formalization-review-run.v2")
    ) {
        return Err("formalization_review_request_protocol_invalid".into());
    }
    Ok(Some(saved))
}
pub(super) fn run(f: &Flags, directory: &Path, root: &Path, run: &Path) -> Result<(Value, u8)> {
    if f.get("execution") == Some(&"model") {
        io::canonical(run)?;
        let saved = previous(run)?.ok_or("formalization_review_request_changed")?;
        if f.contains_key("replay") {
            return Err("--replay is not valid for --execution model".into());
        }
        if saved["schema"] == "theorem-os.formalization-review-run.v2" {
            if f.get("protocol").is_some_and(|v| *v != "v2") {
                return Err("formalization_review_request_changed".into());
            }
            return structured::run(f, directory, root, run, Some(&saved));
        }
        return model::terminal(f, directory, root, run);
    }
    for name in [
        "model",
        "effort",
        "profile",
        "codex",
        "harness",
        "harness-profile",
        "harness-executable",
        "build-manifest",
    ] {
        if f.contains_key(name) {
            return Err(format!("--{name} is not valid for --execution replay"));
        }
    }
    io::canonical(run)?;
    let saved = previous(run)?;
    let version = f.get("protocol").copied().unwrap_or_else(|| {
        if saved
            .as_ref()
            .is_some_and(|v| v["schema"] == "theorem-os.formalization-review-run.v2")
        {
            "v2"
        } else {
            "v1"
        }
    });
    match version {
        "v2" => return structured::run(f, directory, root, run, saved.as_ref()),
        "v1" => (),
        _ => return Err("--protocol must be v1 or v2".into()),
    }
    let env = f.get("environment").copied().unwrap_or("mathlib");
    if !matches!(env, "standard" | "mathlib") {
        return Err("--environment is not supported by --protocol v1".into());
    }
    let prepared = formal_eval::read(directory, root)?;
    if run.starts_with(root) || root.starts_with(run) {
        return Err("formalization_review_directory_must_be_external".into());
    }
    if run.starts_with(directory) || directory.starts_with(run) {
        return Err("formalization_review_run_overlaps_bundle".into());
    }
    let replay = io::resolve(Path::new(required(f, "replay")?))?;
    let raw = io::text(&replay, 64 << 20)?;
    let binding = hash(&raw);
    let preset = legacy::presets(&decode(&raw)?, &prepared)?;
    let mut cases: Vec<_> = prepared.inputs.keys().cloned().collect();
    cases.sort();
    let config = json!({"execution":"replay","replayFile":replay,"environment":env});
    let instructions = s(&legacy::CONTRACT["instructions"]);
    let mut request = legacy::request(
        &prepared,
        &cases,
        &config,
        &binding,
        "saved-preset",
        instructions,
    )?;
    let request_file = run.join("request.json");
    if request_file.exists() {
        let previous = decode(&review_state::read_frozen(&request_file, 32_000_000)?)?;
        if let Some(delivery) = previous.get("outputDelivery") {
            request["outputDelivery"] = delivery.clone();
        } else {
            request.as_object_mut().unwrap().remove("outputDelivery");
        }
    }
    let request_text = canonical_json(&request);
    let request_digest = hash(&request_text);
    let existed = run.exists();
    mkdir(run)?;
    let lease = Lease::acquire(run, "run.lock").map_err(|e| e.to_string())?;
    let _signals = Signals::watch();
    if request_file.exists() {
        if review_state::read_frozen(&request_file, 32_000_000)? != request_text {
            return Err("formalization_review_request_changed".into());
        }
    } else {
        if existed
            && fs::read_dir(run)
                .map_err(|e| e.to_string())?
                .any(|r| r.is_err() || r.unwrap().file_name() != "run.lock")
        {
            return Err("formalization_review_run_not_empty".into());
        }
        formal_eval::frozen(&request_file, &request_text)?;
    }
    let state_file = run.join("state.json");
    let prior = if state_file.exists() {
        read(&state_file, 64_000_000)?
    } else {
        json!({"schema":"theorem-os.formalization-review-state.v1","requestDigest":request_digest,"status":"running","attempts":[],"receipts":{}})
    };
    let mut state = review_state::recover(1, &prior, &request_digest, &cases)?;
    mkdir(&run.join("roles"))?;
    mkdir(&run.join("receipts"))?;
    let mut completed = legacy::recover(
        run,
        &prepared,
        &mut state,
        &request_digest,
        instructions,
        None,
    )?;
    let current = || {
        lease.held().map_err(|e| e.to_string())?;
        if review_state::read_frozen(&request_file, 32_000_000)? != request_text
            || hash(io::text(&replay, 64 << 20)?) != binding
            || formal_eval::read(directory, root)?.digest != prepared.digest
        {
            return Err("formalization_review_request_changed".to_owned());
        }
        Ok(())
    };
    let save = |state: &Value, completed: &HashMap<String, Value>| {
        lease.held().map_err(|e| e.to_string())?;
        durable(&state_file, state)?;
        durable(
            &run.join("decisions.json"),
            &legacy::decisions(&prepared, &cases, completed, None),
        )
    };
    state["status"] = json!("running");
    save(&state, &completed)?;
    for id in &cases {
        if completed.contains_key(id) {
            continue;
        }
        if STOPPED.load(Ordering::Relaxed) {
            state["status"] = json!("stopped");
            break;
        }
        current()?;
        let input = &prepared.inputs[id];
        legacy::execute(
            (run, &request_digest),
            input,
            preset.get(id),
            &mut state,
            &mut completed,
            &save,
            &current,
        )?;
    }
    current()?;
    state["status"] = json!(if cases.len() == completed.len() {
        "complete"
    } else if STOPPED.load(Ordering::Relaxed) {
        "stopped"
    } else {
        "partial"
    });
    save(&state, &completed)?;
    let unknown = cases
        .iter()
        .filter(|id| completed.get(*id).is_none_or(|v| v["verdict"] == "unknown"))
        .count();
    let code = match s(&state["status"]) {
        "complete" => 0,
        "stopped" => 130,
        _ => 2,
    };
    Ok((
        json!({"schema":"theorem-os.formalization-review-run-result.v1","status":state["status"],"directory":run,"bundleDigest":prepared.digest,
        "requestDigest":request_digest,"execution":"replay","adapter":"saved-preset","modelInvoked":false,
        "interpretation":"preset-session-integration-not-model-accuracy","totalCases":cases.len(),"completedCases":completed.len(),
        "failedOrPendingCases":cases.len()-completed.len(),"unknownCases":unknown,"attempts":state["attempts"].as_array().unwrap().len(),
        "decisionsFile":run.join("decisions.json"),"compilationObserved":false,"timeoutMs":0}),
        code,
    ))
}
