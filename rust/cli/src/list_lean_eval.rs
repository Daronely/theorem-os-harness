// Port of src/math/leanEvalCatalogAdapter.ts, derived from DeepScientist
// (Copyright 2026 DeepScientist contributors, Apache-2.0).
use chrono::{DateTime, NaiveDate};
use regex::Regex;
use serde_json::{Value as V, json};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

pub(super) const PIN: &str = "38361be884302c7edce1908c4aef8296eb2cb27e";
const SCHEMA: &str = "deepscientist.mathematics.lean-eval-catalog.v1";
pub(super) const REPOSITORY: &str = "https://github.com/leanprover/lean-eval";
pub(super) const BOARD: &str = "https://leanprover.github.io/lean-eval-leaderboard/site-data/v2/groups/formalization-evaluation.json";
const NOTE: &str = "Review the core obligations and library coverage before choosing. Public warnings are authors’ claims; absence of a warning does not establish library coverage or low difficulty.";
const HELP: &str = "Usage: theorem-os list-lean-eval [--repo DIR] [--problem ID] [--limit N] [--leaderboard]\nLists active V1 public obligations and formalization gap warnings. Library coverage needs review; model credits are only an auxiliary signal.";
type R<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn text(v: &V) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn alt<'a>(a: &'a V, b: &'a V) -> &'a V {
    if a.is_null() { b } else { a }
}
fn pos(v: &V, default: u64) -> u64 {
    v.as_f64()
        .filter(|n| n.fract() == 0. && *n > 0. && *n <= 9_007_199_254_740_991.)
        .map_or(default, |n| n as u64)
}
fn git(root: &Path, args: &[&str]) -> R<Vec<u8>> {
    let out = Command::new("git")
        .arg("--no-replace-objects")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(err)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("git {} failed", args[0]))
    }
}
fn safe_relative(s: &str) -> bool {
    let drive_prefix = s.as_bytes().get(1) == Some(&b':') && s.as_bytes()[0].is_ascii_alphabetic();
    !(drive_prefix
        || s.contains(['\0', '\\'])
        || s.split('/').any(|x| matches!(x, "" | "." | "..")))
}
struct Sources {
    root: PathBuf,
    blobs: HashMap<String, String>,
    checked: Vec<String>,
}
impl Sources {
    fn at(root: &Path, pin: &str) -> R<Self> {
        let root = root.canonicalize().map_err(err)?;
        let head = git(&root, &["rev-parse", "HEAD"]).unwrap_or_default();
        let head = std::str::from_utf8(&head).unwrap_or("").trim();
        if head != pin {
            return Err(format!(
                "LeanEval checkout must be at {pin}; got {}.",
                if head.is_empty() { "unknown" } else { head }
            ));
        }
        let records = git(&root, &["ls-tree", "-rz", pin])?;
        let blobs = records
            .split(|b| *b == 0)
            .filter_map(|line| {
                let (meta, name) = std::str::from_utf8(line).ok()?.split_once('\t')?;
                let oid = meta.split_whitespace().last()?;
                Some((name.to_owned(), oid.to_owned()))
            })
            .collect();
        Ok(Self {
            root,
            blobs,
            checked: vec![],
        })
    }
    fn bytes(&mut self, name: &str) -> R<Vec<u8>> {
        if !safe_relative(name) {
            return Err("LeanEval catalog generated_path must be repository-relative".into());
        }
        let path = self.root.join(name);
        if path.canonicalize().map_err(err)? != path {
            return Err(format!(
                "LeanEval catalog path must not traverse a symbolic link: {name}"
            ));
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(err)?;
        let meta = file.metadata().map_err(err)?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err("math_runtime_integrity".into());
        }
        let mut buf = Vec::new();
        if meta.len() > 16 * 1024 * 1024 {
            return Err("math_runtime_file_too_large".into());
        }
        file.take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut buf)
            .map_err(err)?;
        let mut sha = Sha1::new();
        sha.update(format!("blob {}\0", buf.len()));
        sha.update(&buf);
        if self.blobs.get(name) != Some(&format!("{:x}", sha.finalize())) {
            return Err(
                "LeanEval catalog source files differ from the pinned benchmark commit.".into(),
            );
        }
        self.checked.push(name.into());
        Ok(buf)
    }
    fn string(&mut self, name: &str) -> R<String> {
        let bytes = self.bytes(name)?;
        let text = std::str::from_utf8(&bytes).map_err(err)?;
        Ok(text.strip_prefix('\u{feff}').unwrap_or(text).to_owned())
    }
    fn json(&mut self, name: &str) -> R<V> {
        serde_json::from_str(&self.string(name)?)
            .map_err(|_| format!("LeanEval catalog JSON is invalid: {name}"))
    }
    fn toml(&mut self, name: &str) -> R<V> {
        toml::from_str::<V>(&self.string(name)?)
            .map_err(|_| format!("LeanEval catalog TOML is invalid: {name}"))
    }
    fn check_modes(&self, pin: &str) -> R<()> {
        for chunk in self.checked.chunks(200) {
            let mut args = vec!["diff", "--quiet", pin, "--"];
            args.extend(chunk.iter().map(String::as_str));
            git(&self.root, &args).map_err(|_| {
                "LeanEval catalog source files differ from the pinned benchmark commit.".to_string()
            })?;
        }
        Ok(())
    }
}
static GAPS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)open formalization target|not (?:yet )?(?:been )?formalized|(?:not|missing|lacks?).{0,50}(?:mathlib|formaliz)|mathlib.{0,80}(?:does not|not available|missing|lacks?)").unwrap()
});
static IS_INSTANCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*(?:(?:noncomputable\s+)?instance\b|@\[[^\]\n]*\binstance\b[^\]\n]*\])")
        .unwrap()
});
fn evidence(source: &str, notes: &str, file: &str) -> V {
    let mut gaps = vec![];
    for (location, contents) in [(file, source), ("manifest.notes", notes)] {
        let lines: Vec<_> = contents.split('\n').collect();
        let mut previous = None;
        for index in 0..lines.len() {
            let snippet = lines[index.saturating_sub(1)..(index + 3).min(lines.len())]
                .join(" ")
                .replace('*', "");
            if GAPS.is_match(&snippet) && previous.is_none_or(|i| index - i >= 4) {
                let snippet = String::from_utf16_lossy(
                    &snippet.trim().encode_utf16().take(1500).collect::<Vec<_>>(),
                );
                gaps.push(json!({"file":location,"line":index+1,"text":snippet}));
                previous = Some(index)
            }
        }
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(json!({"source":source,"notes":notes}).to_string())
    );
    json!({"libraryReview":"unreviewed","publicGapNotes":gaps,"publicSourceDigest":digest})
}
fn holes(input: &V, id: &str) -> Vec<V> {
    if text(&input["id"]) != Some(id) {
        return vec![];
    }
    input["holes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|hole| {
            let name = text(&hole["name"])?;
            let basename = text(&hole["basename"])
                .or_else(|| name.rsplit('.').next())
                .filter(|v| !v.is_empty())?;
            let kind = match text(&hole["kind"])
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "instance" => "instance",
                "def" if text(&hole["body"]).is_some_and(|s| IS_INSTANCE.is_match(s)) => "instance",
                "def" | "definition" => "definition",
                "theorem" => "theorem",
                _ => "unknown",
            };
            Some(json!({"name":name,"basename":basename,"kind":kind}))
        })
        .collect()
}
// The pinned catalog's IDs are ASCII. The JS catalog contract sorts these using
// localeCompare (punctuation precedes digits, then letters; case is a tiebreaker).
fn cmp_id(a: &str, b: &str) -> Ordering {
    let weight = |c: u8| match c {
        b'_' => 0,
        b'-' => 1,
        b'.' => 2,
        _ => 3 + c.to_ascii_lowercase() as u16,
    };
    a.bytes()
        .map(weight)
        .cmp(b.bytes().map(weight))
        .then_with(|| b.cmp(a))
}
pub(super) fn parsed_board(board: &V) -> R<(Vec<V>, i64)> {
    let records = board["credits"]
        .as_array()
        .ok_or("LeanEval leaderboard response is invalid")?;
    if text(&board["schema"]).is_some_and(|v| !v.to_lowercase().contains("leaderboard")) {
        return Err("LeanEval leaderboard schema is unsupported".into());
    }
    let date = text(alt(&board["generated_at"], &board["generatedAt"])).and_then(|s| {
        DateTime::parse_from_rfc3339(s)
            .or_else(|_| DateTime::parse_from_rfc2822(s))
            .ok()
            .map(|d| d.timestamp_millis())
            .or_else(|| {
                NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
                    .map(|d| d.and_utc().timestamp_millis())
            })
    });
    let date = date
        .filter(|n| *n > 0)
        .ok_or("LeanEval leaderboard generated_at is invalid")?;
    let mut seen = HashSet::new();
    let mut out = vec![];
    for item in records {
        let Some(id) = text(&item["problem_id"]).or_else(|| text(&item["problemId"])) else {
            continue;
        };
        let revision = pos(
            alt(&item["statement_revision"], &item["statementRevision"]),
            0,
        );
        if revision == 0 {
            continue;
        }
        let mut v = json!({"problemId":id,"statementRevision":revision});
        for (key, src) in [
            ("canonicalModelId", "canonical_model_id"),
            ("submitter", "submitter"),
            ("acceptedAt", "accepted_at"),
        ] {
            if let Some(s) = text(alt(&item[src], &item[key])) {
                v[key] = json!(s)
            }
        }
        if let Some(flag) = item["first_solve"]
            .as_bool()
            .or_else(|| item["firstSolve"].as_bool())
        {
            v["firstSolve"] = json!(flag)
        }
        let key = (
            id,
            revision,
            text(&v["canonicalModelId"]).unwrap_or("").to_string(),
            text(&v["submitter"]).unwrap_or("").to_string(),
            text(&v["acceptedAt"]).unwrap_or("").to_string(),
        );
        if seen.insert(key) {
            out.push(v)
        }
    }
    out.sort_by(|a, b| {
        cmp_id(
            a["problemId"].as_str().unwrap(),
            b["problemId"].as_str().unwrap(),
        )
        .then_with(|| {
            a["statementRevision"]
                .as_u64()
                .cmp(&b["statementRevision"].as_u64())
        })
        .then_with(|| {
            cmp_id(
                text(&a["acceptedAt"]).unwrap_or(""),
                text(&b["acceptedAt"]).unwrap_or(""),
            )
        })
    });
    Ok((out, date))
}
pub(super) fn fetch_board() -> R<(Vec<V>, i64)> {
    for attempt in 0..2 {
        let result = Command::new("curl")
            .args([
                "--disable",
                "--silent",
                "--show-error",
                "--fail",
                "--location",
                "--max-time",
                "10",
                "--max-filesize",
                "8388608",
                "--user-agent",
                "DeepScientist LeanEval catalog intake",
                "--header",
                "accept: application/json",
                BOARD,
            ])
            .output()
            .map_err(err)?;
        if result.status.code() == Some(28) && attempt == 0 {
            continue;
        }
        if !result.status.success() {
            return Err(format!(
                "LeanEval leaderboard request failed: {}",
                String::from_utf8_lossy(&result.stderr).trim()
            ));
        }
        if result.stdout.len() > 8 * 1024 * 1024 {
            return Err("LeanEval leaderboard response is too large".into());
        }
        return parsed_board(
            &serde_json::from_slice(&result.stdout)
                .map_err(|_| format!("LeanEval catalog JSON is invalid: {BOARD}"))?,
        );
    }
    Err("LeanEval leaderboard request exhausted retries".into())
}
pub(super) fn read_catalog(root: &Path, pin: &str, credit: &[V]) -> R<(String, Vec<V>)> {
    let mut src = Sources::at(root, pin)?;
    let index = src.json("generated/index.json")?;
    let index = index
        .as_array()
        .ok_or("LeanEval generated/index.json must contain an array")?;
    let set = src.toml("manifests/sets/v1.toml")?;
    let mut active = HashMap::new();
    for row in set["members"].as_array().into_iter().flatten() {
        if let Some(id) = text(alt(&row["problem_id"], &row["problemId"])) {
            active.insert(
                id,
                pos(
                    alt(&row["statement_revision"], &row["statementRevision"]),
                    1,
                ),
            );
        }
    }
    let mut all = vec![];
    for entry in index {
        let Some(dir) = text(alt(&entry["generated_path"], &entry["generatedPath"])) else {
            continue;
        };
        if !safe_relative(dir) {
            return Err("LeanEval catalog generated_path must be repository-relative".into());
        }
        let Some(id) = text(&entry["id"]) else {
            continue;
        };
        if !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err(format!("LeanEval catalog problem id is invalid: {id}"));
        }
        let meta = src.toml(&format!("manifests/problems/{id}.toml"))?;
        let field = |key: &str| alt(&meta[key], &entry[key]);
        let rev = pos(field("statement_revision"), 1);
        let relevant: Vec<_> = credit
            .iter()
            .filter(|c| c["problemId"] == id && c["statementRevision"] == rev)
            .collect();
        let mut ids: Vec<_> = relevant
            .iter()
            .filter_map(|c| text(&c["canonicalModelId"]))
            .collect();
        ids.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        ids.dedup();
        let obligations = holes(&src.json(&format!("{dir}/holes.json"))?, id);
        for f in [
            "Challenge.lean",
            "config.json",
            "lakefile.toml",
            "lean-toolchain",
            "README.md",
            "WorkspaceTest.lean",
        ] {
            let name = format!("{dir}/{f}");
            if src.root.join(&name).exists() {
                src.bytes(&name)?;
            }
        }
        let deps = format!("{dir}/ChallengeDeps.lean");
        let source = if src.root.join(&deps).exists() {
            src.string(&deps)?
        } else {
            String::new()
        };
        let notes = text(&meta["notes"]).unwrap_or("");
        all.push(json!({
            "id":id,"title":text(field("title")).unwrap_or(id),"group":text(field("group")).unwrap_or("formalization-evaluation"),
            "status":text(field("status")).unwrap_or("unknown"),"visible":meta["visible"]==true||entry["visible"]==true,"statementRevision":rev,
            "tags":field("tags").as_array().into_iter().flatten().filter_map(text).collect::<Vec<_>>(),"module":text(field("module")).unwrap_or(""),
            "holes":obligations,"generatedPath":dir,"activeV1":active.get(id)==Some(&rev),"acceptedCreditCount":relevant.len(),"acceptedModelIds":ids,"selectionEvidence":evidence(&source,notes,&deps)
        }));
    }
    src.check_modes(pin)?;
    all.sort_by(|a, b| cmp_id(a["id"].as_str().unwrap(), b["id"].as_str().unwrap()));
    let payload = json!({"schema":SCHEMA,"repositoryUrl":REPOSITORY,"benchmarkCommit":pin,"setId":"v1","problems":all.iter().map(V::to_string).collect::<Vec<_>>(),"credits":credit});
    let hash = format!("{:x}", Sha256::digest(payload.to_string()));
    Ok((hash, all))
}
fn catalog(
    root: &Path,
    pin: &str,
    credit: &[V],
    selected: Option<&str>,
    limit: usize,
    board: bool,
) -> R<V> {
    let (hash, all) = read_catalog(root, pin, credit)?;
    let mut selected_rows: Vec<_> = all
        .iter()
        .filter(|p| {
            p["activeV1"] == true
                && p["visible"] == true
                && p["status"] == "active"
                && selected.is_none_or(|id| p["id"] == id)
        })
        .collect();
    if selected.is_some() && selected_rows.is_empty() {
        return Err("No active V1 problem matches --problem".into());
    }
    selected_rows.sort_by_key(|p| {
        !p["selectionEvidence"]["publicGapNotes"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    let total = selected_rows.len();
    let rows:Vec<_>=selected_rows.into_iter().take(limit).map(|p|json!({"id":p["id"],"title":p["title"],"obligations":p["holes"],"acceptedModels":if board{json!(p["acceptedModelIds"].as_array().unwrap().len())}else{V::Null},"selectionEvidence":p["selectionEvidence"]})).collect();
    Ok(
        json!({"benchmarkCommit":pin,"catalogHash":hash,"total":total,"selectionNote":NOTE,"problems":rows}),
    )
}
const REQUIRED_ENV: &[&str] = &[
    "DEEPSCIENTIST_LEAN_EVAL_ROOT",
    "DEEPSCIENTIST_LEAN_EVAL_TOOLS_ROOT",
    "DEEPSCIENTIST_LEAN_EVAL_TOOL_MANIFEST",
    "DEEPSCIENTIST_MATH_TRUSTED_CACHE_ROOTS",
    "DEEPSCIENTIST_MATH_TRUSTED_ELAN_ROOTS",
    "DEEPSCIENTIST_MATH_SANDBOX_BACKEND",
    "DEEPSCIENTIST_MATH_SANDBOX_IMAGE",
    "DEEPSCIENTIST_MATH_ENV_FILE",
    "ELAN_HOME",
    "LAKE_HOME",
    "LEAN_PATH",
    "LEAN_SYSROOT",
    "PATH",
];
const EXTRA_ENV: &[&str] = &[
    "DEEPSCIENTIST_MATH_LEAN_LOCK",
    "DEEPSCIENTIST_MATH_VERIFIER_CONCURRENCY",
    "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT",
    "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SEED",
    "DEEPSCIENTIST_MATH_PROOF_ENVIRONMENT_SOURCE_SEED",
    "DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS",
    "DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256",
    "DEEPSCIENTIST_MATH_TOOLS_ROOT",
    "DEEPSCIENTIST_MATH_TOOLS_SHA256",
    "DEEPSCIENTIST_MATH_PANTOGRAPH_MANIFEST",
    "DEEPSCIENTIST_MATH_PANTOGRAPH_SHA256",
    "DEEPSCIENTIST_MATH_SANDBOX_READ_ROOTS",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];
fn env_repo() -> R<Option<String>> {
    const KEY: &str = "DEEPSCIENTIST_LEAN_EVAL_ROOT";
    let file = env::var("DEEPSCIENTIST_MATH_ENV_FILE")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}/.config/deepscientist-math/math.env",
                env::var("HOME").unwrap_or_default()
            )
        });
    let data = match fs::read_to_string(&file) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !file.ends_with(".json") => {
            String::new()
        }
        Err(e) => return Err(err(e)),
    };
    if file.ends_with(".json") {
        let invalid = "Invalid mathematics environment projection";
        let v: V = serde_json::from_str(&data).map_err(|_| invalid)?;
        let o = v.as_object().ok_or(invalid)?;
        if REQUIRED_ENV.iter().any(|k| !o.contains_key(*k))
            || v["DEEPSCIENTIST_MATH_ENV_FILE"] != file
            || o.iter().any(|(k, x)| {
                !x.is_string()
                    || (!REQUIRED_ENV.contains(&k.as_str()) && !EXTRA_ENV.contains(&k.as_str()))
            })
        {
            return Err(invalid.into());
        }
        return Ok(v[KEY].as_str().map(str::to_owned));
    }
    let assign = Regex::new(r"^\s*(?:export\s+)?([a-zA-Z_][a-zA-Z_0-9]*)\s*=\s*(.*?)\s*$").unwrap();
    let var = Regex::new(r"\$\{([a-zA-Z_][a-zA-Z_0-9]*)\}|\$([a-zA-Z_][a-zA-Z_0-9]*)").unwrap();
    let mut values = HashMap::<String, String>::new();
    for line in data.lines() {
        let Some(c) = assign.captures(line) else {
            continue;
        };
        let key = &c[1];
        if !REQUIRED_ENV.contains(&key) && !EXTRA_ENV.contains(&key) {
            continue;
        }
        let mut s = &c[2];
        for quote in ['\'', '"'] {
            if let Some(inner) = s.strip_prefix(quote).and_then(|v| v.strip_suffix(quote)) {
                s = inner;
                break;
            }
        }
        let expanded = var.replace_all(s, |cap: &regex::Captures<'_>| {
            let k = cap.get(1).or_else(|| cap.get(2)).unwrap().as_str();
            values
                .get(k)
                .cloned()
                .or_else(|| env::var(k).ok())
                .unwrap_or_default()
        });
        values.insert(key.into(), expanded.into_owned());
    }
    Ok(env::var(KEY).ok().or_else(|| values.remove(KEY)))
}
pub fn run(args: &[String]) -> R<()> {
    let (mut repo, mut problem, mut limit, mut leaderboard, mut help) =
        (None, None, "10".to_string(), false, false);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        let mut value = || -> R<String> {
            inline
                .map(str::to_owned)
                .or_else(|| it.next().filter(|s| !s.starts_with('-')).cloned())
                .ok_or_else(|| format!("Option '{key}' argument is missing"))
        };
        match key {
            "--repo" => repo = Some(value()?),
            "--problem" => problem = Some(value()?),
            "--limit" => limit = value()?,
            "--leaderboard" if inline.is_none() => leaderboard = true,
            "--help" if inline.is_none() => help = true,
            _ => return Err(format!("Unknown option '{arg}'")),
        }
    }
    if help {
        println!("{HELP}");
        return Ok(());
    }
    let repo = match repo.filter(|x| !x.is_empty()) {
        Some(x) => x,
        None => env_repo()?
            .filter(|x| !x.is_empty())
            .ok_or("--repo is required")?,
    };
    let limit = limit.trim();
    let n = if limit.starts_with("0x") || limit.starts_with("0X") {
        u64::from_str_radix(&limit[2..], 16).ok().map(|v| v as f64)
    } else if limit.starts_with("0b") || limit.starts_with("0B") {
        u64::from_str_radix(&limit[2..], 2).ok().map(|v| v as f64)
    } else if limit.starts_with("0o") || limit.starts_with("0O") {
        u64::from_str_radix(&limit[2..], 8).ok().map(|v| v as f64)
    } else {
        limit.parse::<f64>().ok()
    };
    let limit = n
        .filter(|n| n.fract() == 0. && *n >= 1. && *n <= 9_007_199_254_740_991.)
        .ok_or("--limit must be a positive integer")? as usize;
    let credit = if leaderboard {
        fetch_board()?.0
    } else {
        vec![]
    };
    let result = catalog(
        Path::new(&repo),
        PIN,
        &credit,
        problem.as_deref().filter(|x| !x.is_empty()),
        limit,
        leaderboard,
    )?;
    println!("{}", serde_json::to_string_pretty(&result).map_err(err)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_pinned_public_files_contribute_to_the_catalog() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        for (name, bytes) in [
            (
                "generated/index.json",
                "\u{feff}[{\"id\":\"item\",\"generated_path\":\"generated/item\"}]",
            ),
            ("manifests/sets/v1.toml", "[[members]]\nproblem_id = 'item'"),
            (
                "manifests/problems/item.toml",
                "status = 'active'\nvisible = true\nnotes = 'not yet formalized'",
            ),
            (
                "generated/item/holes.json",
                r#"{"id":"item","holes":[{"name":"A.b","kind":"def","body":"noncomputable instance xyz"}]}"#,
            ),
            ("generated/item/Challenge.lean", "public"),
            ("generated/item/Solution.lean", "protected"),
        ] {
            let p = root.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        }
        fs::write(root.join("bad-encoding"), [0xff]).unwrap();
        git(root, &["init", "-q"]).unwrap();
        git(root, &["add", "."]).unwrap();
        git(
            root,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "fixture",
            ],
        )
        .unwrap();
        let pin = String::from_utf8(git(root, &["rev-parse", "HEAD"]).unwrap()).unwrap();
        let pin = pin.trim();
        assert!(
            Sources::at(root, pin)
                .unwrap()
                .string("bad-encoding")
                .is_err()
        );
        fs::write(
            root.join("generated/item/Solution.lean"),
            "must never be read",
        )
        .unwrap();
        let result = catalog(root, pin, &[], None, 1, false).unwrap();
        assert_eq!(result["total"], 1);
        assert_eq!(result["problems"][0]["obligations"][0]["kind"], "instance");
        assert_eq!(
            result["problems"][0]["selectionEvidence"]["publicGapNotes"][0]["file"],
            "manifest.notes"
        );
        fs::write(root.join("generated/item/Challenge.lean"), "changed").unwrap();
        assert!(
            catalog(root, pin, &[], None, 1, false)
                .unwrap_err()
                .contains("differ from the pinned")
        );
    }
    #[test]
    fn leaderboard_deduplicates_by_model_revision_submitter_and_date() {
        let c = json!({"problem_id":"a","statement_revision":3,"canonical_model_id":"m","submitter":"s","accepted_at":"2026-10-01","first_solve":true});
        let mut later = c.clone();
        later["accepted_at"] = json!("2026-10-02");
        let board = json!({"credits":[later,{},c,c],"generated_at":"2026-12-01T09:00:01Z"});
        let result = parsed_board(&board).unwrap().0;
        assert_eq!(result.len(), 2);
        assert_eq!(
            result[0],
            json!({"problemId":"a","statementRevision":3,"canonicalModelId":"m","submitter":"s","acceptedAt":"2026-10-01","firstSolve":true})
        );
        assert!(parsed_board(&json!({"credits":[],"generated_at":"invalid"})).is_err());
    }
}
