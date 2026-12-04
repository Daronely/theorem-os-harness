//! The worker's standalone query entry point, including its projected environment.
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::{
    env,
    path::{Path, PathBuf},
};
use theoremos_retrieval::{cache::Cache, search, single_text};

const HELP: &str = "Usage: theorem-os search-lean --workspace DIR --corpus FILE [--query TEXT ...] [--goal TEXT] [--limit 1..64 --sha256 HASH]\nProvide a query or a Lean goal. Queries use declaration names, theorem aliases, declaration documentation and supported mathematical terms in Chinese or English. A Lean goal (up to 16000 bytes) can find candidates by constants and supported notation in its conclusion. Include local types and hypotheses to improve ranking. Returns names, lines, headers and source variable/open context from verified installed packages. Test each application in Lean. Up to 8 queries share one library scan. Corpus and hash default to the pinned mathematics environment.";
const REQUIRED: &str = "--workspace, --corpus and at least one --query or --goal are required";
pub fn run(args: &[String]) -> Result<(), String> {
    let (mut workspace, mut corpus, mut queries, mut sha256, mut limit, mut goal, mut help) =
        (None, None, vec![], None, "15", None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if key == "--help" || key == "-h" {
            help = true;
            continue;
        }
        if !matches!(
            key,
            "--workspace" | "--corpus" | "--query" | "--sha256" | "--limit" | "--goal"
        ) {
            return Err(format!("Unknown argument: {key}"));
        }
        let v = inline
            .or_else(|| {
                args.next()
                    .map(String::as_str)
                    .filter(|s| !s.starts_with('-'))
            })
            .ok_or_else(|| format!("Option {key} needs a value"))?;
        match key {
            "--workspace" => workspace = Some(v),
            "--corpus" => corpus = Some(v),
            "--query" => queries.push(v.to_owned()),
            "--sha256" => sha256 = Some(v),
            "--limit" => limit = v,
            _ => goal = Some(v),
        }
    }
    if help {
        println!("{HELP}");
        return Ok(());
    }
    let home = env::var("HOME")
        .ok()
        .or_else(|| env::home_dir().and_then(|p| p.to_str().map(str::to_owned)))
        .unwrap_or_default();
    let environment = env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, Value::String(v.into_string().ok()?))))
        .collect::<Map<_, _>>();
    let file = env::var("DEEPSCIENTIST_MATH_ENV_FILE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map_or_else(
            || PathBuf::from(&home).join(".config/deepscientist-math/math.env"),
            |s| PathBuf::from(s.trim()),
        );
    let resolved = theoremos_lean::environment::resolve(
        environment,
        file.to_str().ok_or("invalid environment file")?,
        &[home],
    )?;
    let corpus = corpus
        .filter(|s| !s.is_empty())
        .or_else(|| {
            resolved
                .get("DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS")
                .and_then(Value::as_str)
        })
        .filter(|s| !s.is_empty())
        .ok_or(REQUIRED)?;
    let workspace = workspace.filter(|s| !s.is_empty()).ok_or(REQUIRED)?;
    if queries.is_empty() {
        if goal.is_none_or(str::is_empty) {
            return Err(REQUIRED.into());
        }
        queries.push(String::new());
    }
    let text = single_text(Path::new(corpus), u64::MAX)?;
    let expected = sha256.filter(|s| !s.is_empty()).or_else(|| {
        resolved
            .get("DEEPSCIENTIST_MATH_RETRIEVAL_CORPUS_SHA256")
            .and_then(Value::as_str)
    });
    if expected
        .filter(|s| !s.is_empty())
        .is_some_and(|s| s != format!("{:x}", Sha256::digest(text.as_bytes())))
    {
        return Err("math_corpus_identity_changed".into());
    }
    let cache = Cache::for_command(Path::new(corpus));
    println!(
        "{}",
        search::run(
            Path::new(workspace),
            &text,
            &queries,
            goal,
            super::library::number(limit),
            cache.as_ref(),
            false
        )?
    );
    Ok(())
}
