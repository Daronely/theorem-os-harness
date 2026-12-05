//! Build the immutable request before creating the case directory.
use super::{Result, inputs, request_summary};
use crate::{
    build, first_proof,
    report_flags::{Flags, required},
};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
use theoremos_lean::{configuration::canonical_json, image::hash};
use theoremos_library::{auto, formalization::request, io, lean_task::current_environment};
pub(super) const OPTIONS: &[&str] = &[
    "problem",
    "task-file",
    "first-proof-problem",
    "source-root",
    "build-manifest",
    "environment",
    "model",
    "effort",
    "profile",
    "codex",
    "harness",
    "harness-profile",
    "harness-executable",
    "max-rounds",
    "max-run-seconds",
    "max-turn-seconds",
    "max-compile-seconds",
    "max-total-tokens",
    "review-mode",
    "review-config",
    "max-planning-rounds",
    "reference-file",
    "reference-pairs",
    "reference-provenance",
    "max-reference-seconds",
    "falsification",
    "max-refutation-seconds",
    "max-refuter-turn-seconds",
    "retrieval-workspace",
    "retrieval-corpus",
    "retrieval-symbols",
    "retrieval-queries",
    "exemplar-corpus",
    "exemplar-count",
    "exemplar-exclude",
    "context-protocol",
    "compatibility-names",
    "compatibility-provenance",
    "library-catalog",
    "library-catalog-sha256",
    "statement-only",
];
pub(super) fn integer(f: &Flags, key: &str, default: u64) -> Result<u64> {
    if !f.contains_key(key) {
        return Ok(default);
    }
    let raw = required(f, key)?;
    raw.parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == raw && *n <= 9_007_199_254_740_991)
        .ok_or_else(|| format!("--{key} must be an integer"))
}
pub(super) fn file(f: &Flags, key: &str, max: usize) -> Result<String> {
    io::text(&io::resolve(Path::new(required(f, key)?))?, max)
}
fn original<'a>(f: &Flags<'a>, root: &Path) -> Result<(&'a str, String)> {
    if f.contains_key("first-proof-problem") {
        if f.contains_key("problem") || f.contains_key("task-file") {
            return Err(
                "--first-proof-problem is mutually exclusive with --problem and --task-file".into(),
            );
        }
        let source = if f.contains_key("source-root") {
            io::resolve(Path::new(required(f, "source-root")?))?
        } else {
            root.join("examples/first-proof/batch3")
        };
        let id = required(f, "first-proof-problem")?;
        Ok((id, first_proof::statement(&source, id)?))
    } else {
        if f.contains_key("source-root") {
            return Err("--source-root requires --first-proof-problem".into());
        }
        Ok((required(f, "problem")?, file(f, "task-file", 256 << 10)?))
    }
}
fn author(f: &Flags) -> Result<Value> {
    let profile = if f.contains_key("profile") {
        PathBuf::from(required(f, "profile")?)
    } else {
        std::env::var_os("CODEX_HOME")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::home_dir()
                    .unwrap_or_default()
                    .join(".config/deepscientist/math-sol-codex")
            })
    };
    let profile = io::absolute(&profile)?;
    let executable = if f.contains_key("codex") {
        required(f, "codex")?.to_owned()
    } else {
        std::env::var("DEEPSCIENTIST_MATH_CODEX_EXECUTABLE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "codex".into())
    };
    let setting = |key, default| {
        if f.contains_key(key) {
            required(f, key)
        } else {
            Ok(default)
        }
    };
    let mut role = json!({"profile":profile,"executable":executable,"model":setting("model","deepseek-flash")?,"effort":setting("effort","high")?});
    auto::configure_sealed_role(f, &mut role, &profile)?;
    Ok(role)
}
fn check_options(f: &Flags) -> Result<()> {
    for (left, right, message) in [
        (
            "library-catalog",
            "library-catalog-sha256",
            "--library-catalog and --library-catalog-sha256 are required together",
        ),
        (
            "retrieval-workspace",
            "retrieval-corpus",
            "--retrieval-workspace and --retrieval-corpus are required together",
        ),
        (
            "compatibility-names",
            "compatibility-provenance",
            "--compatibility-names and --compatibility-provenance are required together",
        ),
        (
            "reference-file",
            "reference-pairs",
            "--reference-file and --reference-pairs are required together",
        ),
    ] {
        if f.contains_key(left) != f.contains_key(right) {
            return Err(message.into());
        }
    }
    if f.contains_key("retrieval-symbols") && !f.contains_key("retrieval-workspace") {
        return Err(
            "--retrieval-symbols requires --retrieval-workspace and --retrieval-corpus".into(),
        );
    }
    if f.contains_key("retrieval-queries") && !f.contains_key("retrieval-symbols") {
        return Err("--retrieval-queries requires --retrieval-symbols lean-exact-names-v1".into());
    }
    for (key, protocol) in [
        ("retrieval-symbols", "lean-exact-names-v1"),
        ("retrieval-queries", "lean-resolved-objects-v1"),
    ] {
        if f.contains_key(key) && required(f, key)? != protocol {
            return Err(format!("--{key} must be {protocol}"));
        }
    }
    if !f.contains_key("exemplar-corpus")
        && (f.contains_key("exemplar-count") || f.contains_key("exemplar-exclude"))
    {
        return Err("--exemplar-count and --exemplar-exclude require --exemplar-corpus".into());
    }
    for key in ["max-reference-seconds", "reference-provenance"] {
        if !f.contains_key("reference-file") && f.contains_key(key) {
            return Err(format!("--{key} requires --reference-file"));
        }
    }
    if f.contains_key("falsification") {
        if required(f, "falsification")? != "lean-refutation-v1" {
            return Err("--falsification must be lean-refutation-v1".into());
        }
    } else {
        for key in ["max-refutation-seconds", "max-refuter-turn-seconds"] {
            if f.contains_key(key) {
                return Err(format!(
                    "--{key} requires --falsification lean-refutation-v1"
                ));
            }
        }
    }
    Ok(())
}
fn configure_workflow(f: &Flags, request: &mut Value, author: &Value) -> Result<()> {
    let planned = [
        "review-config",
        "max-planning-rounds",
        "reference-file",
        "falsification",
        "retrieval-workspace",
        "exemplar-corpus",
        "first-proof-problem",
    ]
    .iter()
    .any(|k| f.contains_key(*k));
    let mode =
        f.get("review-mode")
            .copied()
            .unwrap_or(if planned { "independent" } else { "direct" });
    if !matches!(mode, "independent" | "direct") {
        return Err("--review-mode must be direct or independent".into());
    }
    if f.contains_key("statement-only") {
        if mode != "direct" {
            return Err("--statement-only requires --review-mode direct".into());
        }
        request["statementOnly"] = true.into();
    }
    if mode == "direct" {
        if planned {
            return Err("Planning, review, retrieval and First Proof options require --review-mode independent".into());
        }
        request["reviewMode"] = "direct".into();
        return Ok(());
    }
    let mut roles = if f.contains_key("review-config") {
        let mut roles = request::review_config(
            &serde_json::from_str(&file(f, "review-config", 256 << 10)?)
                .map_err(|e| e.to_string())?,
        )?;
        let resolve = |role: &mut Value| -> Result<()> {
            role["profile"] = json!(io::absolute(Path::new(role["profile"].as_str().unwrap()))?);
            auto::check_sealed_role(role)
        };
        for k in ["planner", "backtranslator"] {
            resolve(&mut roles[k])?
        }
        for reviewer in roles["reviewers"].as_array_mut().unwrap() {
            resolve(reviewer)?
        }
        roles
    } else {
        let reviewers = (1..=2)
            .map(|i| {
                let mut role = author.clone();
                role["id"] = format!("reviewer-{i}").into();
                role
            })
            .collect::<Vec<_>>();
        json!({"planner":author,"backtranslator":author,"reviewers":reviewers})
    };
    roles["schema"] = "theorem-os.formalization-workflow.v2".into();
    roles["reviewPolicy"] = "all-approve".into();
    roles["candidateSelection"] = "first-unanimously-approved".into();
    roles["reviewScheduling"] = "parallel".into();
    roles["maxPlanningRounds"] = integer(f, "max-planning-rounds", 0)?.into();
    if f.contains_key("reference-file") {
        let source = file(f, "reference-file", 128 << 10)?;
        let pairs: Value = serde_json::from_str(&file(f, "reference-pairs", 64 << 10)?)
            .map_err(|e| e.to_string())?;
        roles["reference"] = json!({"source":source,"sourceSha256":hash(&source),"pairs":pairs,"provenance":required(f,"reference-provenance")?,"maxSeconds":integer(f,"max-reference-seconds",0)?});
    }
    request["workflow"] = roles;
    request["fidelityPolicy"] = "task-preserving-v2".into();
    if f.contains_key("falsification") {
        let max_seconds = integer(f, "max-refutation-seconds", 120)?;
        let max_turn_seconds = integer(f, "max-refuter-turn-seconds", 0)?;
        if !(1..=3600).contains(&max_seconds) {
            return Err("--max-refutation-seconds must be between 1 and 3600".into());
        }
        if max_turn_seconds > 86_400 {
            return Err("--max-refuter-turn-seconds must be between 0 and 86400".into());
        }
        request["falsification"] = json!({
            "schema":"theorem-os.formalization-falsification.v1",
            "protocol":"lean-refutation-v1",
            "maxSeconds":max_seconds,
            "maxTurnSeconds":max_turn_seconds
        });
    }
    Ok(())
}
pub(super) fn run(f: &Flags, directory: &Path, root: &Path) -> Result<Value> {
    if directory.try_exists().map_err(|e| e.to_string())? {
        return Err("formalization_directory_exists".into());
    }
    let (id, statement) = original(f, root)?;
    let environment = f.get("environment").copied().unwrap_or("mathlib");
    if !matches!(environment, "mathlib" | "standard") {
        return Err("--environment must be mathlib or standard".into());
    }
    let env = current_environment(environment).unwrap();
    check_options(f)?;
    let author = author(f)?;
    let mut request = author.clone();
    configure_workflow(f, &mut request, &author)?;
    let manifest = io::resolve(Path::new(required(f, "build-manifest")?))?;
    build::verify_solver_manifest(&manifest, root).map_err(|e| e.to_string())?;
    let delivery = if request["reviewMode"] == "direct" {
        "file"
    } else {
        "native-schema"
    };
    let base = json!({"schema":"theorem-os.formalization-request.v3","execution":"model","environment":environment,"environmentDigest":env["dependencyDigest"],"statement":statement,"statementSha256":hash(&statement),"problemId":id,"buildManifestRef":manifest,"buildDigest":hash(io::text(&manifest,8_000_000)?),"contextProtocol":f.get("context-protocol").copied().unwrap_or("kernel-v3"),"outputDelivery":delivery});
    request
        .as_object_mut()
        .unwrap()
        .extend(base.as_object().unwrap().clone());
    for (flag, key) in [
        ("max-rounds", "maxRounds"),
        ("max-run-seconds", "maxRunSeconds"),
        ("max-turn-seconds", "maxTurnSeconds"),
        ("max-compile-seconds", "maxCompileSeconds"),
        ("max-total-tokens", "maxTotalTokens"),
    ] {
        request[key] = integer(f, flag, 0)?.into();
    }
    let mut files = Vec::new();
    if f.contains_key("library-catalog") {
        request["library"] = super::library::prepare(
            Path::new(required(f, "library-catalog")?),
            required(f, "library-catalog-sha256")?,
            &request,
        )?;
    }
    if f.contains_key("retrieval-workspace") {
        let (config, raw) = inputs::retrieval(f, env)?;
        request["retrieval"] = config;
        files.push(("retrieval-corpus.json", raw));
    }
    if f.contains_key("exemplar-corpus") {
        request["exemplars"] = inputs::exemplars(f, &statement)?
    }
    if f.contains_key("compatibility-names") {
        let raw = file(f, "compatibility-names", 64 << 20)?;
        let count = raw
            .split('\n')
            .filter(|v| !v.is_empty())
            .collect::<HashSet<_>>()
            .len();
        if count == 0 {
            return Err("formalization_compatibility_names_empty".into());
        }
        request["compatibility"] = json!({"schema":"theorem-os.formalization-name-compatibility.v1","provenance":required(f,"compatibility-provenance")?,"namesSha256":hash(&raw),"namesCount":count});
        files.push(("compatibility-names.txt", raw));
    }
    let request = request::parse(&request)?;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder
        .recursive(true)
        .create(directory.parent().unwrap())
        .map_err(|e| e.to_string())?;
    builder
        .recursive(false)
        .create(directory)
        .map_err(|e| e.to_string())?;
    for (name, raw) in &files {
        theoremos_library::formal_eval::frozen(&directory.join(name), raw)?
    }
    super::online::record_engine(directory, &request)?;
    let raw = canonical_json(&request);
    let pending = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    use std::{io::Write, os::unix::fs::PermissionsExt};
    pending
        .as_file()
        .set_permissions(fs::Permissions::from_mode(0o400))
        .map_err(|e| e.to_string())?;
    (&pending)
        .write_all(raw.as_bytes())
        .and_then(|()| pending.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    pending
        .persist_noclobber(directory.join("request.json"))
        .map_err(|e| e.to_string())?;
    fs::File::open(directory)
        .and_then(|d| d.sync_all())
        .map_err(|e| e.to_string())?;
    Ok(
        json!({"schema":"theorem-os.formalization-cli.v1","phase":"prepare","status":"prepared","directory":directory,"modelInvoked":false,"proofVerified":false,"requestDigest":hash(raw),"request":request_summary(&request)}),
    )
}
