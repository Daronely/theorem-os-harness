//! Historical reports operate only on persisted inputs. Preparation and execution belong to the frozen host.
mod experiment;
mod freshness;
mod funnel;
mod knowledge;
mod ordinary;
mod policy;
mod sample;
use crate::{
    build,
    report_flags::{flags, required},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};
use theoremos_lean::configuration::canonical_json;
use theoremos_library::io;

type Result<T> = std::result::Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
fn sha(b: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn digest(v: &Value) -> String {
    sha(canonical_json(v))
}
fn read(path: &Path) -> Result<Value> {
    let text = io::text(path, usize::MAX)?;
    serde_json::from_str(&text).map_err(err)
}
fn obj_without(value: &Value, keys: &[&str]) -> Value {
    let mut v = value.clone();
    if let Some(map) = v.as_object_mut() {
        for &k in keys {
            map.shift_remove(k);
        }
    }
    v
}
fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn present(dst: &mut Value, src: &Value, keys: &[&str]) {
    for &k in keys {
        if let Some(v) = src.get(k) {
            dst[k] = v.clone();
        }
    }
}
fn publish(path: &Path, report: &Value) -> Result<()> {
    io::canonical(path)?;
    if path.try_exists().map_err(err)? {
        let previous_text = io::text(path, usize::MAX)?;
        let previous: Value = serde_json::from_str(&previous_text).map_err(err)?;
        let ignored = ["generatedAt", "reportHash"];
        if canonical_json(&obj_without(&previous, &ignored))
            != canonical_json(&obj_without(report, &ignored))
        {
            let history = path.with_extension("json.history");
            io::canonical(&history)?;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&history)
                .map_err(err)?;
            let snapshot = history.join(format!("{}.json", sha(&previous_text)));
            match fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o400)
                .open(&snapshot)
            {
                Ok(mut f) => {
                    f.write_all(previous_text.as_bytes())
                        .and_then(|_| f.sync_all())
                        .map_err(err)?;
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::AlreadyExists
                        && io::text(&snapshot, usize::MAX)? == previous_text => {}
                Err(e) => return Err(err(e)),
            }
        }
    }
    let directory = path.parent().ok_or("math_path_invalid")?;
    let mut f = tempfile::NamedTempFile::new_in(directory).map_err(err)?;
    f.write_all(canonical_json(report).as_bytes())
        .and_then(|_| f.as_file().sync_all())
        .map_err(err)?;
    f.persist(path).map_err(err)?;
    File::open(directory)
        .and_then(|dir| dir.sync_all())
        .map_err(err)
}
fn current(directory: &Path, plan: &Value) -> Result<Value> {
    if plan["schema"] != "deepscientist.math.comparison.v1" || rows(&plan["jobs"]).is_empty() {
        return Err("invalid comparison plan".into());
    }
    ordinary::current(directory, plan)
}
fn totals(runs: &[Value], names: &[Value]) -> Value {
    json!(names.iter().map(|arm|{
 let selected:Vec<_>=runs.iter().filter(|r|r["arm"]==*arm).collect();let accepted=selected.iter().filter(|r|r["accepted"]==true).count();
 json!({
     "arm": arm,
     "planned": selected.len(),
     "accepted": accepted,
     "acceptanceRate": if selected.is_empty(){Value::Null}else{json!(accepted as f64/selected.len() as f64)},
     "reportedTokens": selected.iter().filter_map(|r|r["totalTokens"].as_f64()).sum::<f64>(),
     "missingTokenRuns": selected.iter().filter(|r|r["totalTokens"].is_null()).count(),
 })
 }).collect::<Vec<_>>())
}
const COMMON: &[&str] = &[
    "phase",
    "directory",
    "repo",
    "build-manifest",
    "module-experiment",
    "provider",
    "model",
    "effort",
    "workers",
    "repetitions",
    "max-turns",
    "max-run-seconds",
    "max-turn-seconds",
    "max-total-tokens",
    "evaluator-timeout-seconds",
    "proof-environment-cache-dir",
    "knowledge-base",
    "knowledge-mode",
];
pub fn run(command: &str, args: &[String]) -> Result<u8> {
    let sample = command == "sample-putnam";
    let mut opts = COMMON.to_vec();
    if sample {
        opts.extend(["count", "seed"]);
    } else {
        opts.extend([
            "problem",
            "task-file",
            "method",
            "scheduler",
            "dataset",
            "skill-baseline",
            "common-research-skill",
            "source-file",
            "harness",
            "harness-profile",
            "harness-executable",
        ]);
    }
    let flags = flags(args, &opts)?;
    let retired = if sample {
        "Prepare legacy PutnamBench comparisons from their pinned historical TheoremOS revision."
    } else {
        "Prepare and execute legacy comparisons from their pinned historical TheoremOS revision."
    };
    if flags.contains_key("help") {
        let line = if sample {
            "Prepare legacy samples from their pinned historical TheoremOS revision."
        } else {
            retired
        };
        println!("Usage: theorem-os {command} --phase report|check-report --directory DIR\n{line}");
        return Ok(0);
    }
    let check = match required(&flags, "phase")? {
        "report" => false,
        "check-report" => true,
        "prepare" => return Err(retired.into()),
        "run" if !sample => return Err(retired.into()),
        _ if sample => {
            return Err(
                "sample-putnam supports only --phase prepare, report or check-report".into(),
            );
        }
        _ => return Err("invalid --phase".into()),
    };
    let directory = io::absolute(Path::new(required(&flags, "directory")?))?;
    if sample {
        io::canonical(&directory)?;
        if build::root(None).is_ok_and(|root| directory.starts_with(root))
            || directory.ancestors().any(|p| {
                p.join("extraction.json").is_file() && p.join("scripts/build.ts").is_file()
            })
        {
            return Err("Keep PutnamBench experiments outside the source checkout.".into());
        }
        if flags.keys().any(|k| !matches!(*k, "phase" | "directory")) {
            return Err("Sample options are frozen; report only accepts --directory.".into());
        }
        println!("{}", canonical_json(&sample::run(&directory, check)?));
    } else {
        for key in [
            "harness",
            "harness-profile",
            "harness-executable",
            "module-experiment",
            "skill-baseline",
            "common-research-skill",
            "provider",
            "dataset",
            "source-file",
            "evaluator-timeout-seconds",
        ] {
            if flags.contains_key(key) {
                return Err(format!(
                    "--{key} is frozen during prepare; run and report use comparison.json"
                ));
            }
        }
        if flags.contains_key("knowledge-base") || flags.contains_key("knowledge-mode") {
            return Err("--knowledge-base and --knowledge-mode are frozen during prepare; run and report use comparison.json".into());
        }
        let file = directory.join("report.json");
        let plan = read(&directory.join("comparison.json"))?;
        let report = current(&directory, &plan)?;
        let output = if check {
            let mut result = json!({"reportFile":file});
            result.as_object_mut().unwrap().extend(
                freshness::check(&report, &read(&file)?)?
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            result
        } else {
            publish(&file, &report)?;
            json!({"reportFile":file,"totals":report["totals"]})
        };
        println!("{}", canonical_json(&output));
    }
    Ok(0)
}
