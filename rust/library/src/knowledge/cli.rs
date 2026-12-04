//! Host entrypoint for direct reads of an archived theorem catalog.
use super::{Result, archive::Archive, pages};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const HELP: &str = include_str!("help.txt");
fn options(args: &[String]) -> Result<Value> {
    let mut result = json!({});
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        if matches!(key, "--metadata" | "--include-findings") {
            result[if key == "--metadata" {
                "metadata"
            } else {
                "includeFindings"
            }] = true.into();
            continue;
        }
        let key = match key {
            "--accepted-manifest" => "acceptedManifest",
            "--submitted-manifest" => "submittedManifest",
            "--accepted-enrichment" => "acceptedEnrichment",
            "--submitted-enrichment" => "submittedEnrichment",
            "--retry-enrichment" => "retryEnrichment",
            "--state" => "state",
            "--team-delivery" => "teamDelivery",
            "--format" => "format",
            "--report" => "report",
            "--merge" => "merge",
            "--catalog" => "catalog",
            "--sha256" => "sha256",
            "--id" => "id",
            "--output" => "output",
            "--source" => "source",
            "--field" => "field",
            "--file" => "file",
            "--name" => "name",
            "--offset" => "startOffset",
            "--lines" => "lines",
            "--start-line" => "startLine",
            "--max-bytes" => "maxBytes",
            "--limit" => "limit",
            "--depth" => "depth",
            "--workspace" => "workspace",
            "--receipt-file" => "receiptFile",
            "--query" => "query",
            "--goal" => "goal",
            "--environment" => "environmentDigest",
            "--problem" => "problemId",
            "--problem-receipt" => "problemReceiptDigest",
            _ => return Err(format!("Unexpected argument: {key}")),
        };
        let value = inline
            .or_else(|| {
                args.next()
                    .map(String::as_str)
                    .filter(|v| !v.starts_with('-'))
            })
            .ok_or_else(|| format!("Option {arg} needs a value"))?;
        if matches!(key, "query" | "state" | "teamDelivery") {
            if result.get(key).is_none() {
                result[key] = json!([]);
            }
            result[key].as_array_mut().unwrap().push(value.into());
        } else {
            result[key] = if matches!(
                key,
                "startOffset" | "startLine" | "lines" | "maxBytes" | "limit" | "depth"
            ) {
                json!(crate::number(value))
            } else {
                json!(value)
            };
        }
    }
    Ok(result)
}
fn receipt_file(opts: &Value, workspace: &Path) -> PathBuf {
    opts["receiptFile"]
        .as_str()
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace.join("active-problem.json"))
}

pub fn run(args: &[String]) -> Result<()> {
    let Some((command, args)) = args.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    if matches!(command.as_str(), "help" | "-h" | "--help") || args.iter().any(|v| v == "--help") {
        print!("{HELP}");
        return Ok(());
    }
    let mut opts = options(args)?;
    if opts.get("limit").is_none() {
        opts["limit"] = 10.into();
    }
    if opts.get("retryEnrichment").is_some() && command != "enrich" {
        return Err("--retry-enrichment requires enrich".into());
    }
    if opts.get("teamDelivery").is_some()
        && (command != "build"
            || super::archive::arr(&opts["state"]).len() != 1
            || opts["includeFindings"] == true)
    {
        return Err(
            "--team-delivery requires build, exactly one --state and no --include-findings".into(),
        );
    }
    let required = |name: &str| {
        opts[name]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .ok_or_else(|| format!("--{name} is required"))
    };
    let config = std::env::var("THEOREMOS_LIBRARY_HOST_CONFIG").ok();
    if let Some(config) = config.as_deref() {
        if !Path::new(config).is_absolute() {
            return Err("library_host_config_path_invalid".into());
        }
        if matches!(command.as_str(), "build" | "enrich" | "pack") {
            return Err("library_knowledge_history_unauthorized".into());
        }
        required("workspace")?;
    }
    if command == "enrich" {
        println!("{}", super::enrichment::collect::run(&opts)?);
        return Ok(());
    }
    if command == "build" {
        println!("{}", super::build::run(&opts)?);
        return Ok(());
    }
    let c = Archive::open(required("catalog")?, opts["sha256"].as_str())?;
    if let Some(config) = config {
        let workspace = std::fs::canonicalize(required("workspace")?).map_err(|e| e.to_string())?;
        let problem = crate::problem::read(
            &workspace,
            &receipt_file(&opts, &workspace),
            &std::env::vars().collect(),
        )?;
        if problem["libraryBinding"]["hostConfiguration"].is_null()
            || problem["libraryHostTask"].is_null()
        {
            return Err("library_knowledge_host_binding_required".into());
        }
        let expected = super::authorized::reconstruct(Path::new(&config), &problem)?;
        super::authorized::verify_loaded(&c, &expected)?;
    }
    if command == "search" {
        let goal = opts["goal"].as_str().unwrap_or("");
        let mut queries: Vec<_> = opts["query"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap())
            .collect();
        if queries.is_empty() && !goal.trim().is_empty() {
            queries.push("");
        }
        if !(1..=8).contains(&queries.len()) {
            return Err("supply 1..8 --query arguments or a nonempty --goal".into());
        }
        let requests = queries
            .iter()
            .map(|q| (q.to_string(), goal.to_owned()))
            .collect::<Vec<_>>();
        let mut rows = super::search_archived(&c.base, &requests, &opts)?;
        if opts["includeFindings"] == true {
            for (query, text) in queries.iter().zip(&mut rows) {
                let packet = super::findings::search(&c.base, query, goal, &opts)?;
                text.pop();
                text.push_str(&format!(r#","routeFindings":{packet}}}"#));
            }
        }
        if queries.len() == 1 {
            println!("{}", rows[0]);
        } else {
            let rows = queries
                .into_iter()
                .zip(rows)
                .map(|(q, r)| format!(r#"{{"query":{},{}"#, json!(q), &r[1..]))
                .collect::<Vec<_>>()
                .join(",");
            println!(r#"{{"queries":[{rows}]}}"#);
        }
        return Ok(());
    }
    let packet = match command.as_str() {
        "stats" => {
            let mut v = json!({"sha256":c.digest,"format":c.format});
            v.as_object_mut()
                .unwrap()
                .extend(c.stats().as_object().unwrap().clone());
            v
        }
        "pack" => c.pack(required("output")?)?,
        "get" if opts["metadata"] == true && opts.get("source").is_some() => {
            return Err("--metadata cannot be combined with --source".into());
        }
        "get"
            if opts["metadata"] != true
                && ["field", "startOffset", "maxBytes"]
                    .iter()
                    .any(|k| opts.get(k).is_some()) =>
        {
            return Err("get --field, --offset and --max-bytes require --metadata".into());
        }
        "get" | "source" | "finding" | "dependencies" | "consumers" => {
            pages::read(&c, command, required("id")?, &opts)?
        }
        _ => return Err(format!("Unknown knowledge command: {command}")),
    };
    println!("{packet}");
    Ok(())
}
