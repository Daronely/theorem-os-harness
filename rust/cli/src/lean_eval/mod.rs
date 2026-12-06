//! Prepare the public solver view and the detached Lean-Eval verifier repository.
mod binding;
mod receipt;
pub(crate) mod solver;
mod workspace;
use crate::list_lean_eval::{self as catalog, BOARD, PIN};
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    time::Duration,
};
use theoremos_lean::{configuration::canonical_json, environment, lean_eval::history};
type Result<T> = std::result::Result<T, String>;
const HELP: &str = "Usage: theorem-os bootstrap-lean-eval --repo DIR --problem ID --workspace DIR [--receipt FILE] [--evaluation-mode official|benchmark] [--certificate-slots N] [--theory-modules N] [--benchmark-profile lean-eval-4.34.1-v1]\nThe historical profile requires benchmark mode. Use --library-pack FILE to install a frozen pack. Set THEOREMOS_LIBRARY_HOST_CONFIG to select a pinned release by task instead.";
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn repo_relative(s: &str) -> bool {
    !s.contains(['\0', '\\']) && !s.split('/').any(|part| matches!(part, "" | "." | ".."))
}
fn mkdir(path: &Path) -> Result<()> {
    crate::build::canonical(path).map_err(error)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(error)
}
fn new_file(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().ok_or("Missing parent directory")?;
    mkdir(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
    file.write_all(bytes).map_err(error)?;
    file.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))
        .map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist_noclobber(path).map_err(error)?;
    fs::File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(error)
}
fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let env = env::vars().collect();
    let args = std::iter::once("--no-replace-objects")
        .chain(args.iter().copied())
        .map(str::to_string)
        .collect::<Vec<_>>();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(error)?;
    let out = runtime.block_on(theoremos_solver::git::run(
        root.to_str().ok_or("Invalid checkout path")?,
        &args,
        &env,
        &[],
        64 * 1024 * 1024,
        Duration::from_secs(30),
    ));
    if let Some(error) = out.error {
        return Err(error.to_string());
    }
    if !out.status.is_some_and(|s| s.success()) {
        return Err(String::from_utf8_lossy(&out.stderr).trim().into());
    }
    Ok(out.stdout)
}
fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git(root, args)?)
        .map_err(error)?
        .trim()
        .into())
}
struct Worktrees<'a> {
    repo: &'a Path,
    created: Vec<PathBuf>,
}
impl Worktrees<'_> {
    fn add(&mut self, dir: &Path, pin: &str) -> Result<()> {
        crate::build::canonical(dir).map_err(error)?;
        git(
            self.repo,
            &[
                "worktree",
                "add",
                "--detach",
                dir.to_str().ok_or("Invalid worktree path")?,
                pin,
            ],
        )?;
        self.created.push(dir.to_path_buf());
        git(dir, &["sparse-checkout", "disable"])?;
        Ok(())
    }
}
impl Drop for Worktrees<'_> {
    fn drop(&mut self) {
        for dir in self.created.iter().rev() {
            let _ = git(
                self.repo,
                &["worktree", "remove", "--force", dir.to_str().unwrap()],
            );
        }
    }
}
fn classify(p: &Value) -> &'static str {
    let mut terms = vec![
        p["id"].as_str().unwrap_or(""),
        p["title"].as_str().unwrap_or(""),
        p["module"].as_str().unwrap_or(""),
    ];
    terms.extend(
        p["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    );
    let text = Regex::new("([a-z])([A-Z])")
        .unwrap()
        .replace_all(&terms.join(" "), "$1 $2")
        .replace(['_', '-'], " ")
        .to_lowercase();
    for (name, pattern) in [
        (
            "induction",
            r"\b(?:induction|recursive|recursion|well founded)\b",
        ),
        (
            "finite_structure",
            r"\b(?:finite (?:sets?|groups?|graphs?|structures?)|combinatorics?|graphs?|permutations?|enumeration|fintype|finite structure)\b",
        ),
        (
            "algebraic_identity",
            r"\b(?:(?:algebraic|polynomial(?: ring)?|ring|field) identit(?:y|ies))\b",
        ),
        (
            "arithmetic",
            r"\b(?:arithmetic|number theory|integer (?:inequalit(?:y|ies)|multiplication))\b",
        ),
    ] {
        if Regex::new(pattern).unwrap().is_match(&text) {
            return name;
        }
    }
    "unclassified"
}
pub fn run(args: &[String]) -> Result<()> {
    if args == ["--help"] {
        println!("{HELP}");
        return Ok(());
    }
    let mut options = HashMap::new();
    let mut iter = args.iter().map(String::as_str);
    while let Some(arg) = iter.next() {
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(
            name,
            "--repo"
                | "--problem"
                | "--workspace"
                | "--receipt"
                | "--evaluation-mode"
                | "--certificate-slots"
                | "--library-pack"
                | "--theory-modules"
                | "--benchmark-profile"
        ) {
            return Err(format!("Unknown option '{arg}'"));
        }
        let value = inline
            .or_else(|| iter.next().filter(|v| !v.starts_with('-')))
            .ok_or_else(|| format!("Option {name} needs a value"))?;
        if options.insert(name, value).is_some() {
            return Err(format!("Duplicate argument: {name}"));
        }
    }
    let get = |key: &str| options.get(key).copied();
    let host_config = env::var_os("THEOREMOS_LIBRARY_HOST_CONFIG").map(PathBuf::from);
    if let Some(path) = &host_config {
        if !path.is_absolute() {
            return Err("library_host_config_path_invalid".into());
        }
        if options.contains_key("--library-pack") {
            return Err("library_host_sources_conflict".into());
        }
    }
    let mode = get("--evaluation-mode").unwrap_or("official");
    if !matches!(mode, "official" | "benchmark") {
        return Err("Invalid --evaluation-mode".into());
    }
    let pin = match get("--benchmark-profile") {
        None => PIN,
        Some(history::PROFILE) if mode == "benchmark" => history::COMMIT,
        Some(history::PROFILE) => return Err("lean_eval_historical_benchmark_mode_required".into()),
        _ => return Err("lean_eval_benchmark_profile_unknown".into()),
    };
    let count = |k: &str, invalid: &str| -> Result<usize> {
        let raw = get(k).unwrap_or("0");
        let n = raw
            .parse::<usize>()
            .ok()
            .filter(|_| raw.len() <= 2 && raw.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| format!("Invalid {k}"))?;
        if n > 64 {
            return Err(invalid.into());
        }
        Ok(n)
    };
    let slots = count("--certificate-slots", "math_certificate_slots_invalid")?;
    let theory = count("--theory-modules", "math_theory_modules_invalid")?;
    let pack = get("--library-pack")
        .filter(|s| !s.is_empty())
        .map(theoremos_library::author::read_pack)
        .transpose()?;
    let home = env::var("HOME").unwrap_or_default();
    let envfile = env::var("DEEPSCIENTIST_MATH_ENV_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("{home}/.config/deepscientist-math/math.env"));
    let runtime = environment::resolve(
        env::vars().map(|(k, v)| (k, Value::from(v))).collect(),
        &envfile,
        &[home],
    )?;
    let repo = get("--repo")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            runtime
                .get("DEEPSCIENTIST_LEAN_EVAL_ROOT")
                .and_then(Value::as_str)
        })
        .filter(|s| !s.trim().is_empty())
        .ok_or("--repo is required")?;
    let repo = fs::canonicalize(repo).map_err(error)?;
    let id = get("--problem")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("--problem is required")?;
    let workspace = crate::build::resolve(Path::new(
        get("--workspace")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or("--workspace is required")?,
    ))
    .map_err(error)?;
    if workspace.starts_with(&repo) {
        return Err("LeanEval solver workspace must be outside the benchmark checkout.".into());
    }
    mkdir(&workspace)?;
    if workspace.read_dir().map_err(error)?.next().is_some() {
        return Err("--workspace must be a fresh empty directory".into());
    }
    git(&repo, &["cat-file", "-e", &format!("{pin}^{{commit}}")])
        .map_err(|_| format!("LeanEval checkout does not contain pinned benchmark commit {pin}"))?;
    let generated_at = if pin == PIN {
        Some(catalog::fetch_board()?)
    } else {
        None
    };
    let credits = generated_at
        .as_ref()
        .map(|(c, _)| c.as_slice())
        .unwrap_or(&[]);
    let mut trees = Worktrees {
        repo: &repo,
        created: Vec::new(),
    };
    let source = PathBuf::from(format!("{}.source", workspace.display()));
    let verifier = PathBuf::from(format!("{}.git", workspace.display()));
    trees.add(&source, pin)?;
    let (catalog_hash, problems) = catalog::read_catalog(&source, pin, credits)?;
    let p = problems
        .iter()
        .find(|p| p["id"] == id)
        .ok_or_else(|| format!("LeanEval problem is not in the pinned catalog: {id}"))?;
    if mode == "official" {
        let mut failures = Vec::new();
        for (ok, reason) in [
            (p["activeV1"] == true, "not_in_v1"),
            (p["status"] == "active", "inactive"),
            (p["visible"] == true, "hidden"),
            (p["acceptedCreditCount"] == 0, "accepted_credit_exists"),
        ] {
            if !ok {
                failures.push(reason);
            }
        }
        if !failures.is_empty() {
            return Err(format!(
                "LeanEval problem is not eligible: {}",
                failures.join(", ")
            ));
        }
    }
    let effective = host_config
        .as_deref()
        .map(|config| workspace::host_library(config, &source, &workspace, pin, p))
        .transpose()?;
    let pack = match &effective {
        Some(value) if !value["pack"].is_null() => {
            Some(serde_json::from_value(value["pack"].clone()).map_err(error)?)
        }
        _ => pack,
    };
    if verifier.try_exists().map_err(error)? {
        return Err(format!(
            "LeanEval verifier worktree already exists: {}",
            verifier.display()
        ));
    }
    trees.add(&verifier, pin)?;
    let generated = p["generatedPath"].as_str().unwrap();
    let project = workspace.join(generated);
    let mut view = workspace::materialize(
        &source,
        &project,
        p,
        pin,
        slots,
        theory,
        runtime
            .get("DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS")
            .and_then(Value::as_str)
            .unwrap_or(""),
    )?;
    let installed = if let Some(pack) = pack {
        let files = pack.install(&project, &view.trusted, &view.owned)?;
        view.owned
            .extend(files.as_object().unwrap().keys().cloned());
        view.owned
            .sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        Some(json!({"digest":pack.digest(),"files":files}))
    } else {
        None
    };
    let notes: toml::Table = toml::from_str(&git_text(
        &source,
        &["show", &format!("{pin}:manifests/problems/{id}.toml")],
    )?)
    .map_err(error)?;
    let binding = binding::bind(
        &verifier,
        p,
        pin,
        notes
            .get("notes")
            .and_then(toml::Value::as_str)
            .map(str::trim)
            .unwrap_or(""),
    )?;
    let receipt_file = workspace.join("active-problem.json");
    let receipt_id = digest(format!(
        "{catalog_hash}\0{}",
        binding.contract["leanStatementHash"].as_str().unwrap()
    ));
    let mut receipt = json!({"schema":"deepscientist.mathematics.lean-eval-bootstrap-receipt.v1","receiptId":format!("lean-eval-bootstrap:{id}:{}",&receipt_id[..24]),"problemId":id,"benchmarkCommit":pin});
    if pin == history::COMMIT {
        receipt["benchmarkProfile"] = history::PROFILE.into();
    }
    receipt["catalogHash"] = catalog_hash.clone().into();
    receipt["leaderboardSource"] = if generated_at.is_some() {
        BOARD
    } else {
        history::CREDITS
    }
    .into();
    receipt["evaluationMode"] = mode.into();
    if let Some((_, date)) = generated_at {
        receipt["leaderboardHash"] = digest(serde_json::to_string(credits).map_err(error)?).into();
        receipt["leaderboardGeneratedAt"] = date.into();
        let date = DateTime::<Utc>::from_timestamp_millis(date)
            .ok_or("Invalid leaderboard date")?
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        new_file(
            &workspace.join(".deepscientist/leaderboard.json"),
            canonical_json(&json!({"credits":credits,"generated_at":date})).as_bytes(),
            0o400,
        )?;
    }
    let fields = json!({"contract":binding.contract,"publicObligations":binding.obligations,"workspaceRoot":workspace,"projectRoot":project,"verifierProjectRoot":verifier,"sourceProjectRoot":source,"trustedFiles":view.trusted,"solverOwnedFiles":view.owned});
    receipt
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    if slots > 0 {
        receipt["certificateSlots"] = slots.into();
    }
    if theory > 0 {
        receipt["theoryModules"] = theory.into();
    }
    if let Some(installed) = installed {
        receipt["libraryPack"] = installed;
    }
    if let Some(effective) = effective {
        receipt["libraryBinding"] = effective["binding"].clone();
    }
    receipt["activeProblemPath"] = json!(receipt_file);
    receipt["createdAt"] = Utc::now().timestamp_millis().into();
    new_file(&receipt_file, canonical_json(&receipt).as_bytes(), 0o600)?;
    workspace::commit(&workspace, generated, &receipt, &view)?;
    // Once the solver workspace is published it owns both registered worktrees, even if exporting the optional report fails.
    trees.created.clear();
    let output = match get("--receipt").filter(|s| !s.is_empty()) {
        Some(file) => crate::build::resolve(Path::new(file)).map_err(error)?,
        None => workspace.join("bootstrap-result.json"),
    };
    let report = json!({"schema":"deepscientist.mathematics.lean-eval-held-out-bootstrap.v1","problemId":id,"family":classify(p),"benchmarkCommit":pin,"catalogHash":catalog_hash,"receipt":receipt,"obligationCount":binding.obligations.as_array().unwrap().len()});
    // An explicit report path, like the original CLI, must have an existing parent.
    if !output.parent().is_some_and(Path::is_dir) {
        return Err("Bootstrap receipt parent does not exist".into());
    }
    new_file(
        &output,
        (serde_json::to_string_pretty(&report).map_err(error)? + "\n").as_bytes(),
        0o600,
    )?;
    println!(
        "{}",
        json!({"problemId":id,"workspaceRoot":workspace,"projectRoot":project,"activeProblemPath":receipt_file,"receiptPath":output})
    );
    Ok(())
}
