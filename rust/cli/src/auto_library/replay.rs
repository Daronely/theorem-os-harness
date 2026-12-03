//! Run preset proof rounds in Rust and verify the archived Auto Library build.
use super::*;
use std::{path::PathBuf, sync::LazyLock};
static FIXTURE: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../resources/auto-library-replay.json"
    ))
    .unwrap()
});
type Result<T> = std::result::Result<T, String>;
fn fail<T>(what: &str) -> Result<T> {
    Err(format!("auto_library_replay_failed: {what}"))
}
fn load(file: &Path) -> Result<Value> {
    serde_json::from_slice(&edit::read(file, 64 << 20).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

pub(super) fn plan(data: &Value) -> Result<Value> {
    let input = &data["input"];
    let module = input["module"].as_u64().ok_or("invalid replay module")?;
    let round = input["round"].as_u64().ok_or("invalid replay round")?;
    if module == 0 && round == 1 && data["turn"] == 1 {
        return Ok(Value::Null);
    }
    let mut output = FIXTURE["plans"]
        .get(format!("{module}/{round}"))
        .cloned()
        .ok_or("missing replay plan")?;
    output["inputDigest"] = input["inputDigest"].clone();
    Ok(output)
}
pub(super) fn round(directory: &Path, data: &Value) -> Result<Value> {
    build::canonical(directory).map_err(|e| e.to_string())?;
    let root = data["root"].as_str().ok_or("missing replay package")?;
    let args: Vec<String> =
        serde_json::from_value(data["args"].clone()).map_err(|e| e.to_string())?;
    let options = theoremos_solver::options(&args, "cli")?;
    let path = |name| {
        options[name]
            .as_str()
            .map(Path::new)
            .ok_or("missing replay path")
    };
    let workspace = path("workspace")?;
    let request = load(&directory.join("request.json"))?;
    let Some(case) = workspace.parent() else {
        return fail("invalid replay workspace");
    };
    let relative = case
        .strip_prefix(directory.join("modules/0"))
        .map_err(|_| "invalid replay round directory")?;
    let pieces = relative
        .iter()
        .map(|piece| piece.to_str().ok_or("invalid replay round path"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let [round_directory, case_name] = pieces.as_slice() else {
        return fail("invalid replay round");
    };
    if request["challengeId"] != "replay/quadruple"
        || request["challengeSource"] != FIXTURE["source"]
        || request["prover"]["model"] != "preset-replay"
        || options["build-manifest"] != request["buildManifestRef"]
        || options["model"] != request["prover"]["model"]
        || workspace.file_name().is_none_or(|name| name != "workspace")
        || path("output")? != case.join("result.json")
        || path("task-file")? != case.join("task.md")
        || !matches!(*round_directory, "round-2" | "round-3" | "round-4")
        || !(case_name.starts_with("prove-")
            || case_name.starts_with("verify-")
            || *case_name == "consumer-application")
    {
        return fail("invalid replay request");
    }
    build::canonical(workspace).map_err(|e| e.to_string())?;
    let candidate = if options["startup-only"] == true {
        None
    } else {
        let source = std::fs::read_to_string(workspace.join("generated/problem/Submission.lean"))
            .map_err(|e| e.to_string())?;
        let key = format!("0/{}", round_directory.trim_start_matches("round-"));
        if !matches!(*round_directory, "round-3" | "round-4")
            || !case_name.starts_with("prove-")
            || Some(source.trim()) != FIXTURE["plans"][key]["lean"].as_str().map(str::trim)
        {
            return fail("unexpected replay proof source");
        }
        Some(if *round_directory == "round-4" {
            FIXTURE["proofCandidate"]
                .as_str()
                .ok_or("missing replay candidate")?
                .to_owned()
        } else {
            source
        })
    };
    build::set_package_root(Path::new(root))?;
    crate::startup::replay_auto_library(&args, candidate.as_deref()).map(|code| json!(code))
}

struct Driver<'a> {
    directory: &'a Path,
    root: &'a Path,
    manifest: String,
    observations: PathBuf,
}
impl Driver<'_> {
    fn build(&self) -> Result<()> {
        let status = Command::new("node")
            .arg(self.root.join("out/main/math-solver.js"))
            .arg("--theoremos-auto-replay")
            .arg("build")
            .arg(self.directory)
            .arg(std::env::current_exe().map_err(|e| e.to_string())?)
            .arg(&self.observations)
            .stdout(std::io::stderr())
            .status()
            .map_err(|e| format!("Cannot run the Auto library solver bundle with Node.js: {e}"))?;
        if !status.success() {
            return fail(&format!("build solver exited with {status}"));
        }
        Ok(())
    }

    fn solve_destination(&self) -> Result<()> {
        let directory = self.directory.join("destination");
        let path = |name| directory.join(name).to_string_lossy().into_owned();
        let candidate = FIXTURE["solution"]
            .as_str()
            .ok_or("missing replay solution")?;
        let code = crate::startup::replay_auto_library(
            &[
                "--workspace".into(),
                path("workspace"),
                "--task-file".into(),
                path("task.md"),
                "--output".into(),
                path("result.json"),
                "--build-manifest".into(),
                self.manifest.clone(),
                "--workers=1".into(),
                "--model=preset-replay".into(),
                "--effort=none".into(),
                "--no-explanations".into(),
            ],
            Some(candidate),
        )?;
        if code != 0 {
            return fail(&format!("destination solver exited with {code}"));
        }
        Ok(())
    }
    fn report(&self) -> Result<Value> {
        let build = self.directory.join("build");
        let observations = load(&self.observations)?;
        let state = load(&build.join("state.json"))?;
        let lease = edit::Lease::acquire(&build, "run.lock").map_err(|e| e.to_string())?;
        let summary = auto::build::terminal(&build, &|file| {
            build::verify_manifest(file, self.root).map_err(|e| e.to_string())
        })?
        .ok_or("auto_library_replay_failed: build unfinished")?;
        lease.held().map_err(|e| e.to_string())?;
        if theoremos_lean::configuration::canonical_json(&summary)
            != theoremos_lean::configuration::canonical_json(&observations["summary"])
            || summary["status"] != "built"
            || summary["published"] != json!(["Quadruple"])
        {
            return fail("terminal build changed");
        }
        let modules = summary["modules"]
            .as_array()
            .ok_or("missing replay modules")?;
        let outcomes: Vec<_> = modules
            .iter()
            .map(|m| {
                m["rounds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|r| r["outcome"].as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect();
        if outcomes != ["rejected,statement_failed,no_progress,published", "none"] {
            return fail(&format!("outcomes {}", outcomes.join("|")));
        }
        let application = &modules[0]["rounds"][3]["applicationCheck"]["check"];
        if application["status"] != "elaborated"
            || application["selectedDeclarationUsed"] != true
            || application["proofAcceptance"] != "not-assessed"
        {
            return fail("consumer application");
        }
        let seen = observations["seen"]
            .as_array()
            .ok_or("missing replay planner inputs")?;
        let opened = observations["opened"]
            .as_array()
            .ok_or("missing replay planner sessions")?;
        let session = &state["sessions"][0];
        if seen.len() != 6
            || opened.len() != 5
            || session["threadId"] != opened[0]
            || session["turns"] != 2
            || session["usageAccounting"]["startedTurns"] != 2
            || session["usageAccounting"]["reportedTurns"] != 2
        {
            return fail("planner checkpoint accounting");
        }
        let feedback = |n| {
            seen.iter()
                .find(|x| x["module"] == 0 && x["round"] == n)
                .and_then(|x| x["feedback"].as_str())
                .unwrap_or("")
        };
        if !feedback(2).contains("notation must be local or scoped")
            || !feedback(3).contains("doubel")
            || !feedback(4).starts_with("The solver run did not prove the module:")
            || !feedback(4).contains("proved none of the stated theorems")
        {
            return fail("planner feedback");
        }
        let last = seen
            .iter()
            .find(|x| x["module"] == 1)
            .ok_or("missing replay planner round")?;
        let theorem = "TheoremOS.Auto.Quadruple.quadruple_eq";
        if !last["library"]
            .as_array()
            .is_some_and(|a| a.contains(&json!("Submission.Library.Auto.Quadruple")))
            || !last["autoTheorems"]
                .as_array()
                .is_some_and(|a| a.contains(&json!(theorem)))
        {
            return fail("published module missing in next round");
        }
        let records = auto::read_pool(&self.directory.join("pool"))?;
        let [record] = records.as_slice() else {
            return fail("published records");
        };
        let source = record["source"]
            .as_str()
            .ok_or("missing replay module source")?;
        if record["theorems"] != json!([theorem, "TheoremOS.Auto.Quadruple.quadruple_add"])
            || record["requires"].as_array().is_none_or(|a| a.len() != 1)
            || record["visible"] != json!([FIXTURE["base"]["modules"][0]["file"]])
            || record["trigger"]["challengeId"] != "replay/quadruple"
            || record["cost"]["rounds"] != 4
            || source.contains("sorry")
            || !source.contains("Planned use for the triggering challenge:")
        {
            return fail("published record");
        }
        let included = auto::replay::destination(self.directory)?;
        if included != json!(["Quadruple"]) {
            return fail("destination pack");
        }
        self.solve_destination()?;
        let destination = load(&self.directory.join("destination/result.json"))?;
        let usage = auto::replay::destination_usage(self.directory)?;
        if destination["status"] != "evaluated_passed"
            || usage["checked"] != true
            || !usage["modules"].as_array().is_some_and(|m| {
                m.len() == 1 && m[0]["direct"] == true && m[0]["mentioned"] == json!([theorem])
            })
        {
            return fail("destination acceptance or usage");
        }
        let public: serde_json::Map<_, _> = [
            "name",
            "theorems",
            "requires",
            "visible",
            "trigger",
            "cost",
            "sourceDigest",
        ]
        .iter()
        .map(|k| (k.to_string(), record[k].clone()))
        .collect();
        let feedback: Vec<_> = seen.iter().map(|v|json!({"module":v["module"],"round":v["round"],"feedback":v["feedback"].as_str().map(|s|s.chars().take(400).collect::<String>())})).collect();
        Ok(
            json!({"schema":"theorem-os.auto-library-cli.v1","phase":"replay","source":"preset-replay","modelInvoked":false,
            "directory":self.directory,"build":summary,"outcomes":outcomes,"plannerFeedback":feedback,"record":public,
            "destination":{"status":destination["status"],"included":included,"usage":usage}}),
        )
    }
}
pub(super) fn run(root: &Path, directory: &Path) -> Result<u8> {
    let mut input = FIXTURE.clone();
    input["root"] = json!(root);
    let manifest = prepare_replay(directory, &input)?
        .as_str()
        .ok_or("math_build_manifest_invalid")?
        .to_owned();
    let temp = tempfile::Builder::new()
        .prefix(".preset-")
        .tempdir_in(directory)
        .map_err(|e| e.to_string())?;
    let driver = Driver {
        root,
        directory,
        manifest,
        observations: temp.path().join("observations.json"),
    };
    driver.build()?;
    let report = driver.report()?;
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(0)
}
