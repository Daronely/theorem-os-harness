//! Restore snapshots locally and record fresh kernel receipts for recovered helpers.
use crate::report_flags::{flags, required};
use serde_json::json;
use std::{path::Path, time::Duration};
const OPTIONS: &[&str] = &[
    "snapshot",
    "output",
    "source-repo",
    "recheck",
    "packages",
    "timeout-seconds",
];
const HELP: &str = "Usage: theorem-os recover --snapshot DIR --output NEW_DIR [--source-repo LEAN_EVAL_REPO]\n       theorem-os recover --recheck RECOVERED_DIR --packages PINNED_CACHE [--timeout-seconds N]\nVerifies snapshot hashes, imports filtered history, restores frozen sources and worker drafts in a separate directory. Recheck generates fresh helper receipts without a model. Old receipts and checkpoints stay unchanged; recovery output is not a resumable run or official acceptance.";
pub fn run(args: &[String]) -> Result<u8, String> {
    let options = flags(args, OPTIONS)?;
    if options.contains_key("help") {
        println!("{HELP}");
        return Ok(0);
    }
    if options.contains_key("recheck") {
        let text = options.get("timeout-seconds").copied().unwrap_or("180");
        let seconds = if text.trim().is_empty() {
            0.
        } else {
            text.trim()
                .parse::<f64>()
                .map_err(|_| "invalid --timeout-seconds")?
        };
        if !(0. ..=9_007_199_254_740_991.).contains(&seconds) || seconds.fract() != 0. {
            return Err("invalid --timeout-seconds".into());
        }
        let result = theoremos_library::recovery::recheck::run(
            Path::new(required(&options, "recheck")?),
            required(&options, "packages")?,
            (seconds > 0.).then(|| Duration::from_secs((seconds as u64).clamp(1, 86_400))),
            |event| println!("{event}"),
        )
        .map_err(|e| e.to_string())?;
        let state = &result["state"];
        let report = &result["report"];
        let inspection =
            theoremos_library::inspection::report::base(state, &serde_json::Value::Null);
        let mut summary = inspection["progress"].clone();
        summary["recovery"] = report["stateFile"].clone();
        println!("{summary}");
        let candidates = report["candidates"].as_array().unwrap();
        let rejected = state["cooperation"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| candidates.contains(&node["task"]["id"]) && node["status"] != "integrated");
        return Ok(if rejected { 2 } else { 0 });
    }
    let report = theoremos_library::recovery::recover(
        Path::new(required(&options, "snapshot")?),
        Path::new(required(&options, "output")?),
        options.get("source-repo").map(Path::new),
        &std::env::vars().collect(),
    )
    .map_err(|e| e.to_string())?;
    println!(
        "{}",
        json!({"stateFile":report["stateFile"],"workspace":report["workspace"],"workers":report["workerCommits"],"candidates":report["candidates"].as_array().unwrap().len(),"missingCommitReferences":report["missingCommitReferences"].as_array().unwrap().len()})
    );
    Ok(0)
}
