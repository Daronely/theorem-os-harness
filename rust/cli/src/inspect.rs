//! Read a stored run, export its versioned plan, or render its recorded evidence.
use crate::{
    edit::Run,
    report_flags::{flags, required},
};
use serde_json::{Value, json};
use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, path::Path};
use theoremos_library::inspection::{self, artifacts, markdown, report};

const HELP: &str = "Usage: theorem-os inspect --run RESULT_OR_STATE [--format markdown|json|plan] [--batch BATCH_FILE | --log LOG_FILE] [--output NEW_FILE]\nReads stored evidence without starting a model or rerunning Lean. Optional journal input explains recorded contribution flow; missing or partial history remains unknown. Logs are read as a fixed prefix of at most 16 MiB. Plan exports include the required base version and do not read journals.";
const OPTIONS: &[&str] = &["format", "run", "log", "output", "batch"];
fn plan(state: &Value) -> Result<Value, String> {
    let plan = &state["cooperation"];
    let version = plan["planVersion"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("math_edit_plan_unavailable")?;
    let tasks = plan["tasks"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("math_edit_plan_unavailable")?;
    let records =
        |rows: &[Value], key: &str| rows.iter().map(|row| row[key].clone()).collect::<Vec<_>>();
    let mut out = json!({"schema":"deepscientist.math.plan-edit.v1", "baseVersion":version, "tasks":records(tasks, "task")});
    if let Some(groups) = plan["groups"].as_array() {
        out["groups"] = records(groups, "group").into()
    }
    if plan["proofRoutes"]
        .as_array()
        .is_some_and(|v| !v.is_empty())
    {
        out["proofRoutes"] = plan["proofRoutes"].clone()
    }
    Ok(out)
}
pub fn run(args: &[String]) -> Result<(), String> {
    let flags = flags(args, OPTIONS)?;
    if flags.contains_key("help") {
        println!("{HELP}");
        return Ok(());
    }
    let format = flags.get("format").copied().unwrap_or("markdown");
    if !matches!(format, "plan" | "json" | "markdown") {
        return Err("invalid --format".into());
    }
    if flags.contains_key("batch") && flags.contains_key("log") {
        return Err("--batch and --log are mutually exclusive".into());
    }
    let run = Run::open(required(&flags, "run")?).map_err(|e| e.to_string())?;
    let (state, result) = run.read_observation().map_err(|e| e.to_string())?;
    let output = if format == "plan" {
        serde_json::to_string_pretty(&plan(&state)?).map_err(|e| e.to_string())?
    } else {
        let out = run
            .result
            .as_deref()
            .and_then(Path::to_str)
            .or_else(|| run.state.parent()?.to_str()?.strip_suffix(".runtime"));
        let file = |key| {
            if flags.contains_key(key) {
                required(&flags, key).map(Path::new).map(Some)
            } else {
                Ok(None)
            }
        };
        let (mut journal, bytes) = inspection::journal(out, file("batch")?, file("log")?)?;
        let events = inspection::indexed(
            &mut journal,
            &bytes,
            state["runId"].as_str().unwrap_or_default(),
        );
        let log = if journal["status"] == "read" {
            json!({"runBinding":journal["runBinding"],"digest":journal["digest"],"events":inspection::report_events(&events)?})
        } else {
            Value::Null
        };
        let mut artifacts = json!({"stateFile":run.state,"journal":journal,"continuation":artifacts::continuation(&run.state,&state),"declarations":artifacts::declarations(&run.state,&state)});
        if let Some(file) = run.result {
            artifacts["resultFile"] = json!(file)
        }
        let mut report = report::base(&state, &result);
        report::details(&mut report, &state);
        report["contributionFlow"] = report::flow::build(&state, &log, &report["continuation"]);
        report["artifacts"] = artifacts;
        if format == "markdown" {
            markdown::render(&report).trim_end().to_owned()
        } else {
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        }
    };
    if flags.contains_key("output") {
        let file = required(&flags, "output")?;
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(file)
            .map_err(|e| format!("{e}: {file}"))?;
        writeln!(out, "{output}").map_err(|e| e.to_string())?;
    } else {
        println!("{output}")
    }
    Ok(())
}
