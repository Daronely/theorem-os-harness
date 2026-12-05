//! Prepare, author and authenticate frozen formalization requests.
pub(crate) mod compiler;
mod inputs;
mod library;
mod online;
mod prepare;
mod replay;
pub(crate) mod resume;
pub(crate) mod web_worker;
mod web_worker_audit;
mod web_worker_input;
mod web_worker_prepare;
use crate::{
    build,
    report_flags::{flags, required},
};
use serde_json::{Value, json};
use std::path::Path;
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{formalization, io};
type Result<T> = std::result::Result<T, String>;
fn project(v: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|&k| Some((k.to_owned(), v.get(k)?.clone())))
            .collect(),
    )
}
fn request_summary(r: &Value) -> Value {
    let mut s = project(
        r,
        &[
            "schema",
            "problemId",
            "statementSha256",
            "environment",
            "environmentDigest",
            "execution",
            "model",
            "effort",
            "profile",
            "executable",
            "agentHarness",
            "buildManifestRef",
            "buildDigest",
            "maxRounds",
            "maxRunSeconds",
            "maxTurnSeconds",
            "maxCompileSeconds",
            "maxTotalTokens",
            "contextProtocol",
            "reviewMode",
            "statementOnly",
            "fidelityPolicy",
            "retrieval",
            "compatibility",
            "falsification",
            "workflow",
        ],
    );
    s["statementBytes"] = r["statement"].as_str().unwrap().len().into();
    if let Some(library) = r.get("library") {
        s["library"] = project(
            library,
            &["file", "digest", "id", "revision", "environmentDigest"],
        );
        s["library"]["modules"] = library["modules"].as_array().unwrap().len().into();
    }
    if let Some(x) = r.get("exemplars") {
        s["exemplars"] = project(
            x,
            &["algorithm", "corpusSha256", "corpusSize", "excludedIds"],
        );
        s["exemplars"]["items"] = x["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| project(v, &["id", "score"]))
            .collect();
    }
    if let Some(reference) = s
        .get_mut("workflow")
        .and_then(|w| w.get_mut("reference"))
        .and_then(Value::as_object_mut)
    {
        reference.shift_remove("source");
    }
    s
}
fn artifact(path: &Path, request_digest: &str, statement_only: bool) -> Result<Value> {
    let e = formalization::read_artifact(path)?;
    if e["requestDigest"] != request_digest {
        return Err("formalization_artifact_request_mismatch".into());
    }
    let mut a = project(
        &e,
        &[
            "authority",
            "execution",
            "modelInvoked",
            "proofVerified",
            "approvedAt",
        ],
    );
    a["status"] = "approved".into();
    a["valid"] = true.into();
    a["directory"] = json!(path);
    if statement_only {
        let file = path.join("Statement.lean");
        a["statementOnly"] = true.into();
        a["sourceSha256"] = hash(io::text(&file, 128 << 10)?.as_bytes()).into();
        a["statementFile"] = json!(file);
    } else {
        a["sourceSha256"] = e["sourceSha256"].clone();
        a["snapshotDigest"] = e["snapshotDigest"].clone();
        a["targets"] = e["targets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].clone())
            .collect();
    }
    if let Some(w) = e.get("workflow") {
        for key in [
            "reviewAgreement",
            "distinctModelConfigurations",
            "profileDigest",
        ] {
            a[key] = w[key].clone()
        }
        a["reviewers"] = w["reviews"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["reviewerId"].clone())
            .collect();
        a["referenceStatus"] = w["reference"]["status"]
            .as_str()
            .unwrap_or("not-requested")
            .into();
        a["planDigest"] = w["plan"]["digest"].clone();
        a["selectedCandidateRound"] = e["round"].clone();
    }
    if let Some(r) = e["generation"]["input"].get("retrieval") {
        let mut retrieval = project(r, &["corpusSha256", "algorithm"]);
        for k in ["queries", "hints"] {
            retrieval[k] = r[k].as_array().unwrap().len().into()
        }
        if let Some(symbols) = r["librarySymbols"]["symbols"].as_array() {
            let found = symbols.iter().filter(|v| v["exists"] == true).count();
            retrieval["librarySymbols"] =
                json!({"queried":symbols.len(),"found":found,"missing":symbols.len()-found});
        }
        if let Some(omitted) = r["omittedObjectQueries"].as_array() {
            retrieval["omittedObjectQueries"] = omitted.len().into()
        }
        a["retrieval"] = retrieval;
    }
    Ok(a)
}
fn inspect(directory: &Path) -> Result<(Value, u8)> {
    let request = formalization::request::read(directory)?;
    let digest = hash(canonical_json(&request).as_bytes());
    let state_path = io::resolve(&directory.join("state.json"))?;
    let mut state = json!({"present":false});
    if state_path.exists() {
        let saved: Value =
            serde_json::from_str(&io::text(&state_path, 4_000_000)?).map_err(|e| e.to_string())?;
        if saved["requestDigest"] != digest {
            return Err("formalization_state_request_mismatch".into());
        }
        state =
            json!({"present":true,"sessionCount":saved["sessions"].as_array().map_or(0,Vec::len)});
        for key in [
            "status",
            "rounds",
            "elapsedMs",
            "error",
            "unsupportedTaskKind",
        ] {
            if saved[key].is_string() || saved[key].is_number() {
                state[key] = saved[key].clone()
            }
        }
    }
    let path = io::resolve(&directory.join("artifact"))?;
    let (artifact, code) = if !path.exists() {
        (json!({"status":"missing","valid":false}), 0)
    } else {
        match artifact(&path, &digest, request["statementOnly"] == true) {
            Ok(v) => (v, 0),
            Err(e) => (json!({"status":"invalid","valid":false,"error":e}), 2),
        }
    };
    Ok((
        json!({"schema":"theorem-os.formalization-cli.v1","phase":"inspect","directory":directory,"modelInvoked":false,"requestDigest":digest,"request":request_summary(&request),"state":state,"artifact":artifact}),
        code,
    ))
}
fn report(directory: &Path, output: &Path, root: &Path) -> Result<Value> {
    let request = formalization::request::read(directory)?;
    if request["statementOnly"] == true {
        return Err(
            "Use --phase inspect to find Statement.lean for a statement-only request.".into(),
        );
    }
    let digest = hash(canonical_json(&request));
    let artifact = io::resolve(&directory.join("artifact"))?;
    if !artifact.exists() {
        return Err("formalization_artifact_missing".into());
    }
    let evidence = formalization::read_artifact(&artifact)?;
    if evidence["requestDigest"] != digest {
        return Err("formalization_artifact_request_mismatch".into());
    }
    let data = formalization::report::data(&evidence)?;
    let (file, bytes) =
        formalization::report::page::write(root, output, &data, build::is_checkout(root))?;
    let matches = data["correspondences"].as_array().unwrap();
    Ok(
        json!({"schema":"theorem-os.formalization-cli.v1","phase":"report","directory":directory,"modelInvoked":false,"requestDigest":digest,"output":file,"bytes":bytes,
    "targets":data["targets"].as_array().unwrap().iter().map(|t|&t["name"]).collect::<Vec<_>>(),"correspondences":matches.len(),"locatedCorrespondences":matches.iter().filter(|m|m["lean"].as_array().is_some_and(|spans|!spans.is_empty())).count()}),
    )
}
pub fn supports(args: &[String]) -> bool {
    if args == ["--help"] {
        return true;
    }
    let mut opts = vec!["phase", "directory", "output"];
    opts.extend(prepare::OPTIONS);
    if let Ok(f) = flags(args, &opts)
        && f.get("phase") == Some(&"run")
    {
        return f.get("directory").is_some_and(|p| {
            let path = Path::new(p);
            resume::available(path)
                || formalization::request::read(path).is_ok_and(|r| online::owns(path, &r))
        });
    }
    args.windows(2).any(|w| {
        w[0] == "--phase" && matches!(w[1].as_str(), "prepare" | "inspect" | "report" | "replay")
    }) || args.iter().any(|a| {
        matches!(
            a.as_str(),
            "--phase=prepare" | "--phase=inspect" | "--phase=report" | "--phase=replay"
        )
    })
}
pub fn run(args: &[String]) -> Result<u8> {
    if args.iter().any(|a| a.starts_with("--statement-only=")) {
        return Err("--statement-only does not take an argument".into());
    }
    let args: Vec<_> = args
        .iter()
        .map(|v| {
            if v == "--statement-only" {
                "--statement-only=true".to_owned()
            } else {
                v.clone()
            }
        })
        .collect();
    let mut allowed = vec!["phase", "directory", "output"];
    allowed.extend(prepare::OPTIONS);
    let f = flags(&args, &allowed)?;
    if f.contains_key("help") {
        print!("{}", include_str!("../../../../bin/formalize-help.txt"));
        return Ok(0);
    }
    let phase = required(&f, "phase")?;
    if !matches!(phase, "prepare" | "inspect" | "report" | "run" | "replay") {
        return Err("Use the package CLI entry for this formalization phase.".into());
    }
    let directory = io::resolve(Path::new(required(&f, "directory")?))?;
    let root = build::native_root().map_err(|e| e.to_string())?;
    if directory.starts_with(&root) || root.starts_with(&directory) {
        return Err("Keep formalization directories outside the source repository.".into());
    }
    for k in f.keys() {
        if !(["phase", "directory"].contains(k)
            || phase == "prepare" && prepare::OPTIONS.contains(k)
            || phase == "report" && *k == "output"
            || phase == "replay" && *k == "build-manifest")
        {
            return Err(format!("--{k} is not valid for --phase {phase}"));
        }
    }
    let (result, code) = if phase == "prepare" {
        (prepare::run(&f, &directory, &root)?, 0)
    } else if phase == "replay" {
        replay::execute(
            &directory,
            &root,
            Path::new(required(&f, "build-manifest")?),
        )?
    } else if phase == "run" {
        if resume::available(&directory) {
            resume::terminal(&directory, &root)?
        } else {
            online::execute(&directory, &root)?
        }
    } else if phase == "report" {
        (
            report(&directory, Path::new(required(&f, "output")?), &root)?,
            0,
        )
    } else {
        inspect(&directory)?
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    );
    Ok(code)
}
