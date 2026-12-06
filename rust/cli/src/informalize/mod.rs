//! Freeze, explain and audit a compiled Lean proof.
mod extraction;
mod resume;
pub(crate) mod web_worker;
mod workflow;
use crate::{
    build,
    report_flags::{Flags, flags, required},
};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{informalization, io, lean_task::current_environment};

const SETTINGS: &[&str] = &[
    "proof-file",
    "project-root",
    "target",
    "proof-id",
    "environment",
    "statement-file",
    "formalization",
    "alignment",
    "explanation-policy",
    "outline-policy",
    "language",
    "model",
    "effort",
    "profile",
    "codex",
    "harness",
    "harness-profile",
    "harness-executable",
    "auditors",
    "max-rounds-per-batch",
    "max-units-per-batch",
    "max-batch-source-bytes",
    "max-run-seconds",
    "max-turn-seconds",
    "max-compile-seconds",
    "max-total-tokens",
    "build-manifest",
];
type Result<T> = std::result::Result<T, String>;
fn arr(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn mkdir(path: &Path) -> Result<()> {
    io::canonical(path)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| e.to_string())
}
fn uuid() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map_err(|e| e.to_string())?
        .trim()
        .to_owned())
}
fn read_json(path: &Path, limit: usize) -> Result<Value> {
    io::canonical(path)?;
    serde_json::from_str(&io::text(path, limit)?).map_err(|e| e.to_string())
}
fn frozen_json(path: &Path, value: &Value) -> Result<()> {
    theoremos_library::formal_eval::frozen(path, &(canonical_json(value) + "\n"))
}
fn table<'a>(f: &Flags<'a>, key: &str, default: &'a str) -> &'a str {
    f.get(key).copied().unwrap_or(default)
}
fn number(f: &Flags, key: &str, default: u64) -> Result<u64> {
    if !f.contains_key(key) {
        return Ok(default);
    }
    let value = required(f, key)?;
    value
        .parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == value && *n <= 9_007_199_254_740_991)
        .ok_or_else(|| format!("--{key} must be an integer"))
}
fn summary(r: &Value) -> Value {
    let mut summary = json!({});
    for k in [
        "schema",
        "protocol",
        "proofId",
        "target",
        "environment",
        "toolchain",
        "mathlibRevision",
        "rootModule",
        "statementSha256",
        "formalization",
        "language",
        "writer",
        "explanationPolicy",
        "outlinePolicy",
        "auditors",
        "batching",
        "maxRoundsPerBatch",
        "maxRunSeconds",
        "maxTurnSeconds",
        "maxCompileSeconds",
        "maxTotalTokens",
        "buildManifestRef",
        "buildDigest",
    ] {
        if let Some(v) = r.get(k) {
            summary[k] = v.clone()
        }
    }
    summary["alignment"] = r.get("alignment").cloned().unwrap_or(json!("none"));
    summary["sources"] = Value::Array(
        r["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| json!({"origin":s["origin"],"sha256":s["sha256"],"bytes":s["bytes"]}))
            .collect(),
    );
    summary
}
fn prepare(f: &Flags, path: &Path, root: &Path) -> Result<Value> {
    if path.exists() {
        return Err("informalization_directory_exists".into());
    }
    let proof = io::absolute(Path::new(required(f, "proof-file")?))?;
    let target = required(f, "target")?;
    let id = regex::Regex::new(r"[^A-Za-z0-9_-]+")
        .unwrap()
        .replace_all(target, "_")
        .chars()
        .take(128)
        .collect::<String>();
    let environment = table(f, "environment", "mathlib");
    if current_environment(environment).is_none() {
        return Err("--environment must be a pinned Lean task environment".into());
    }
    let language = table(f, "language", "zh");
    if !matches!(language, "zh" | "en") {
        return Err("--language must be zh or en".into());
    }
    if f.contains_key("formalization") && f.contains_key("statement-file") {
        return Err("--statement-file and --formalization are exclusive: the formalization's original problem is the statement".into());
    }
    let statement = f
        .get("statement-file")
        .map(|_| {
            io::text(
                &io::resolve(Path::new(required(f, "statement-file")?))?,
                256 * 1024,
            )
        })
        .transpose()?;
    let default_profile = std::env::var_os("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::env::home_dir()
                .unwrap_or_default()
                .join(".config/deepscientist/math-sol-codex")
        });
    let default_codex = std::env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "codex".into());
    let explicit = |key: &str, default: &str| -> Result<String> {
        if f.contains_key(key) {
            Ok(required(f, key)?.into())
        } else {
            Ok(default.into())
        }
    };
    let mut role = json!({"model":explicit("model","deepseek-flash")?,"effort":explicit("effort","max")?,"profile":io::absolute(Path::new(&explicit("profile",default_profile.to_str().ok_or("math_path_invalid")?)?))?,"executable":explicit("codex",&default_codex)?});
    let profile = std::path::PathBuf::from(role["profile"].as_str().unwrap());
    theoremos_library::auto::configure_sealed_role(f, &mut role, &profile)?;
    let mut input = json!({"proofId":table(f,"proof-id",&id),"proofFile":proof,"projectRoot":f.get("project-root").map(|s|Path::new(*s)).unwrap_or_else(||proof.parent().unwrap()),"target":target,"environment":environment,"statement":statement,"language":language,"writer":role});
    for (flag, key, default, choices, error) in [
        (
            "alignment",
            "alignment",
            "lean-phrase-alignment-v2",
            &["lean-phrase-alignment-v2", "none"][..],
            "--alignment must be lean-phrase-alignment-v2 or none",
        ),
        (
            "explanation-policy",
            "explanationPolicy",
            "mathematical-steps-v2",
            &["mathematical-steps-v1", "mathematical-steps-v2", "none"][..],
            "--explanation-policy must be mathematical-steps-v1, mathematical-steps-v2, none",
        ),
        (
            "outline-policy",
            "outlinePolicy",
            "proof-outline-v1",
            &["proof-outline-v1", "none"][..],
            "--outline-policy must be proof-outline-v1 or none",
        ),
    ] {
        let value = table(f, flag, default);
        if !choices.contains(&value) {
            return Err(error.into());
        }
        if value != "none" {
            input[key] = json!(value)
        }
    }
    let n = number(f, "auditors", 2)?;
    if !(1..=5).contains(&n) {
        return Err("--auditors must be between 1 and 5".into());
    }
    input["auditors"] = Value::Array(
        (1..=n)
            .map(|i| {
                let mut a = role.clone();
                a["id"] = json!(format!("auditor-{i}"));
                a
            })
            .collect(),
    );
    if f.contains_key("formalization") {
        let p = io::resolve(Path::new(required(f, "formalization")?))?;
        let artifact = if p.join("evidence.json").exists() {
            p
        } else {
            p.join("artifact")
        };
        io::canonical(&artifact)?;
        if !artifact.join("evidence.json").exists() {
            return Err(
                "--formalization must name an approved formalization run or its artifact".into(),
            );
        }
        input["formalizationArtifact"] = json!(artifact);
    }
    input["batching"] = json!({"maxUnits":number(f,"max-units-per-batch",12)?,"maxSourceBytes":number(f,"max-batch-source-bytes",60_000)?});
    for (flag, key, default) in [
        ("max-rounds-per-batch", "maxRoundsPerBatch", 6),
        ("max-run-seconds", "maxRunSeconds", 0),
        ("max-turn-seconds", "maxTurnSeconds", 0),
        ("max-compile-seconds", "maxCompileSeconds", 0),
        ("max-total-tokens", "maxTotalTokens", 0),
    ] {
        input[key] = json!(number(f, flag, default)?);
    }
    let manifest = io::resolve(Path::new(required(f, "build-manifest")?))?;
    build::verify_solver_manifest(&manifest, root).map_err(|e| e.to_string())?;
    input["buildManifestRef"] = json!(manifest);
    let req = informalization::prepare(path, &input)?;
    Ok(
        json!({"schema":"theorem-os.informalization-cli.v1","phase":"prepare","status":"prepared","directory":path,"modelInvoked":false,"requestDigest":hash(canonical_json(&req)),"request":summary(&req)}),
    )
}
fn inspect(directory: &Path) -> Result<Value> {
    let frozen = informalization::read(directory)?;
    let request = &frozen["request"];
    let digest = hash(canonical_json(request));
    let file = io::resolve(&directory.join("state.json"))?;
    let mut state = json!({"present":false});
    if file.exists() {
        let saved: Value =
            serde_json::from_str(&io::text(&file, 64_000_000)?).map_err(|e| e.to_string())?;
        if saved["requestDigest"] != digest {
            return Err("informalization_state_request_mismatch".into());
        }
        state =
            json!({"present":true,"sessionCount":saved["sessions"].as_array().map_or(0,Vec::len)});
        for k in ["status", "elapsedMs", "error"] {
            if saved[k].is_number() || saved[k].is_string() {
                state[k] = saved[k].clone()
            }
        }
        let mut batches = Vec::new();
        for batch in saved["batches"].as_array().into_iter().flatten() {
            let mut item =
                json!({"declarations":batch["declarations"].as_array().map_or(0,Vec::len)});
            for k in ["index", "status", "rounds"] {
                if let Some(v) = batch.get(k) {
                    item[k] = v.clone()
                }
            }
            batches.push(item);
        }
        state["batches"] = Value::Array(batches);
    }
    let path = io::resolve(&directory.join("artifact"))?;
    let artifact = if path.try_exists().map_err(|e| e.to_string())? {
        match read_artifact(&path, &digest) {
            Ok((e, _)) => json!({
                "status":"approved","valid":true,"directory":path,"proof":path.join("proof.md"),
                "authority":e["authority"],"humanReviewed":e["humanReviewed"],"proofCompiledByHost":e["proofCompiledByHost"],
                "target":e["target"],"axioms":e["outline"]["axioms"],"metrics":e["metrics"],"proofMarkdownSha256":e["proofMarkdownSha256"]
            }),
            Err(error) => json!({"status":"invalid","valid":false,"error":error}),
        }
    } else {
        json!({"status":"missing","valid":false})
    };
    Ok(
        json!({"schema":"theorem-os.informalization-cli.v1","phase":"inspect","directory":directory,"modelInvoked":false,"requestDigest":digest,"request":summary(request),"state":state,"artifact":artifact}),
    )
}
fn read_artifact(path: &Path, digest: &str) -> Result<(Value, String)> {
    let (e, md) = informalization::evidence::read(path)?;
    if e["requestDigest"] != digest {
        return Err("informalization_artifact_request_mismatch".into());
    }
    Ok((e, md))
}
fn write_report(directory: &Path, root: &Path, output: &Path) -> Result<Value> {
    let frozen = informalization::read(directory)?;
    let request = &frozen["request"];
    let digest = hash(canonical_json(request));
    let artifact = io::resolve(&directory.join("artifact"))?;
    if !artifact.try_exists().map_err(|e| e.to_string())? {
        return Err("informalization_artifact_missing".into());
    }
    let (evidence, markdown) = read_artifact(&artifact, &digest)?;
    if !matches!(
        request["environment"].as_str(),
        Some("standard" | "mathlib")
    ) {
        return Err("informalization_report_environment_unsupported".into());
    }
    let proof = frozen["sources"]
        .as_array()
        .and_then(|files| files.last())
        .ok_or("informalization_request_invalid")?;
    let document =
        informalization::report::document(&evidence, proof, frozen.get("formalization"))?;
    let filename = output.with_extension("md");
    let data = json!({
        "schema":"theorem-os.web-explanation-report.v1","title":request["proofId"],
        "environment":request["environment"],"proof":proof["text"],"document":document,
        "markdown":markdown,"filename":filename.file_name().and_then(|s|s.to_str())
    });
    let (output, bytes) = theoremos_library::formalization::report::page::write_explanation(
        root,
        output,
        &data,
        build::is_checkout(root),
    )?;
    let mut report = json!({
        "schema":"theorem-os.informalization-cli.v1","phase":"report","directory":directory,"modelInvoked":false,"requestDigest":digest,
        "output":output,"bytes":bytes,"alignment":request.get("alignment").cloned().unwrap_or(json!("none"))
    });
    if let Some(binding) = request.get("formalization") {
        report["formalization"] = binding.clone();
    }
    Ok(report)
}
pub(crate) async fn run_frozen(
    directory: &Path,
    root: &Path,
    frozen: &Value,
    cancel: tokio::sync::watch::Receiver<bool>,
) -> Result<Value> {
    if let Some(report) = resume::finish(directory, root)? {
        return Ok(report);
    }
    workflow::execute_with_cancel(directory, root, frozen, cancel).await
}

pub fn run(args: &[String]) -> Result<u8> {
    let options = [&["phase", "directory", "output"][..], SETTINGS].concat();
    let f = flags(args, &options)?;
    if f.contains_key("help") {
        print!("{}", include_str!("help.txt"));
        return Ok(0);
    }
    let phase = required(&f, "phase")?;
    let valid = match phase {
        "prepare" => SETTINGS,
        "run" | "inspect" => &[],
        "report" => &["output"][..],
        _ => return Err("Unknown informalization phase.".into()),
    };
    for k in f.keys() {
        if !["phase", "directory"].contains(k) && !valid.contains(k) {
            return Err(format!("--{k} is not valid for --phase {phase}"));
        }
    }
    let root = build::native_root().map_err(|e| e.to_string())?;
    let directory = io::resolve(Path::new(required(&f, "directory")?))?;
    if directory.starts_with(&root) || root.starts_with(&directory) {
        return Err("Keep informalization directories outside the source repository.".into());
    }
    let report = match phase {
        "prepare" => prepare(&f, &directory, &root)?,
        "inspect" => inspect(&directory)?,
        "report" => write_report(&directory, &root, Path::new(required(&f, "output")?))?,
        _ => match resume::finish(&directory, &root)? {
            Some(report) => report,
            None => {
                let frozen = informalization::read(&directory)?;
                let request = &frozen["request"];
                let native =
                    build::is_native_manifest(Path::new(text(&request["buildManifestRef"])));
                if !std::iter::once(&request["writer"])
                    .chain(arr(&request["auditors"]))
                    .all(|role| {
                        crate::role_host::supports(role, native)
                            || (native && crate::role_host::cli_harness::supports(role))
                    })
                {
                    if native {
                        return Err("informalization_native_harness_unsupported".into());
                    }
                    return crate::workflow_host::run(&root, "informalize", args);
                }
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())?
                    .block_on(workflow::execute(&directory, &root, &frozen))?
            }
        },
    };
    println!("{}", serde_json::to_string_pretty(&report).unwrap());
    Ok(
        if report["artifact"]["status"] == "invalid"
            || phase == "run" && report["status"] != "approved"
        {
            2
        } else {
            0
        },
    )
}
