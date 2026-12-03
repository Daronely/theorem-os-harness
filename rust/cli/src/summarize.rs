//! Aggregate saved host proof-run receipts. The evaluator, not the solver, owns acceptance.
//! Ported from mathProofRunReport.ts, copyright 2026 DeepScientist contributors (Apache-2.0).
use serde::Serialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
const USAGE: &str = "Usage: theorem-os summarize --input FILE --output FILE --benchmark-id ID --benchmark-commit SHA --catalog-hash SHA --random-seed SEED --problem-ids ID1,ID2 --repetitions N [--control-method METHOD --treatment-method METHOD] [--source-ledger-revision SHA --source-index-hash SHA --generator-version VERSION]";
const OPTIONS: &[&str] = &[
    "input",
    "output",
    "benchmark-id",
    "benchmark-commit",
    "catalog-hash",
    "random-seed",
    "problem-ids",
    "repetitions",
    "control-method",
    "treatment-method",
    "source-ledger-revision",
    "source-index-hash",
    "generator-version",
];
type Flags = HashMap<String, String>;

fn flags(args: &[String]) -> Result<Flags, String> {
    let mut result = HashMap::new();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if arg == "--" && it.len() == 0 {
            break;
        }
        let option = arg
            .strip_prefix("--")
            .ok_or_else(|| format!("Unexpected argument: {arg}"))?;
        let (name, inline) = option
            .split_once('=')
            .map_or((option, None), |(k, v)| (k, Some(v)));
        let value = if name == "help" && inline.is_none() {
            "true"
        } else if OPTIONS.contains(&name) {
            match inline {
                Some(v) => v,
                None => it
                    .next()
                    .map(String::as_str)
                    .filter(|s| !s.starts_with('-') || *s == "-")
                    .ok_or_else(|| format!("--{name} requires a value"))?,
            }
        } else {
            return Err(format!("Unknown option: --{name}"));
        };
        if result.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("Duplicate argument: --{name}"));
        }
    }
    Ok(result)
}

fn required<'a>(flags: &'a Flags, name: &str) -> Result<&'a str, String> {
    flags
        .get(name)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("--{name} is required"))
}

fn safe_int(n: f64) -> Option<i64> {
    (n.fract() == 0.0 && n.abs() <= MAX_SAFE).then_some(n as i64)
}
fn integer(v: &Value) -> Option<i64> {
    v.as_f64().and_then(safe_int)
}
fn js_number(n: f64) -> String {
    ryu_js::Buffer::new().format_finite(n).to_owned()
}

fn id(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js_number(n.as_f64().unwrap()),
        Value::Array(items) => items.iter().map(id).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".into(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metric {
    schema: &'static str,
    run_id: String,
    run_identity: String,
    problem_id: String,
    benchmark_method: String,
    repetition: i64,
    elapsed_ms: Option<f64>,
    infrastructure_failure: bool,
    verified_solve: bool,
    evaluation_disposition: &'static str,
    evaluable: bool,
    right_censored: bool,
    censor_reason: Option<String>,
    time_to_proof_ms: Option<f64>,
    right_censored_elapsed_ms: Option<f64>,
    tokens_to_proof: Option<i64>,
    token_usage_source: Option<&'static str>,
    estimated_input_tokens: Option<i64>,
    verifier_failure: Option<bool>,
    evaluator_failure: Option<bool>,
}

fn metric(row: &Value, i: usize) -> Result<Metric, String> {
    if !row.is_object() {
        return Err(format!("runs[{i}] must be an object"));
    }
    let r = &row["receipt"];
    if !r.is_object() {
        return Err(format!("runs[{i}].receipt must be an object"));
    }
    let verifier = row["verifierStatus"].as_str();
    if row.get("verifierStatus").is_some()
        && !matches!(
            verifier,
            Some("passed" | "failed" | "missing" | "unavailable")
        )
    {
        return Err(format!("runs[{i}].verifierStatus is invalid"));
    }
    let run_id = id(&row["runId"]);
    let problem_id = id(&row["problemId"]);
    let benchmark_method = id(&row["benchmarkMethod"]);
    if [&run_id, &problem_id, &benchmark_method]
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return Err("math_proof_run_metric_identity_invalid".into());
    }
    let repetition = integer(&row["repetition"])
        .or_else(|| integer(&r["repetition"]).filter(|x| *x >= 0))
        .unwrap_or(1);
    if repetition < 1 {
        return Err("math_proof_run_repetition_invalid".into());
    }
    let status = r["status"].as_str();
    let evaluator = r["evaluator"]["status"].as_str();
    let infrastructure_failure = status == Some("runtime_error")
        || r["startup_only"] == true
        || matches!(
            r["error_code"].as_str(),
            Some("toolchain" | "sandbox" | "aborted" | "comparator_failure")
        )
        || matches!(evaluator, Some("error" | "timeout" | "interrupted"))
        || verifier == Some("unavailable");
    let evaluable = !infrastructure_failure
        && matches!(status, Some("evaluated_passed" | "evaluated_failed"))
        && matches!(evaluator, Some("passed" | "failed"));
    let right_censored =
        !infrastructure_failure && matches!(status, Some("incomplete" | "limit_reached"));
    let verified_solve = evaluable
        && status == Some("evaluated_passed")
        && evaluator == Some("passed")
        && r["solver_ready_receipt_valid"] == true
        && r["completion_signal_valid"] == true
        && verifier != Some("failed");
    let duration = |key: &str| {
        [&r[key], &r["durations_ms"][key]]
            .into_iter()
            .find_map(|v| v.as_f64().filter(|n| *n >= 0.0))
    };
    let proof = duration("proof");
    let evaluator_time = duration("evaluator");
    let elapsed_ms = (proof.is_some() || evaluator_time.is_some())
        .then(|| proof.unwrap_or(0.0) + evaluator_time.unwrap_or(0.0));
    if elapsed_ms.is_some_and(|n| !n.is_finite()) {
        return Err("math_runtime_invalid_json".into());
    }
    let total = integer(&row["totalTokens"])
        .or_else(|| integer(&r["usage"]["totalTokens"]))
        .filter(|n| *n >= 0);
    let estimated = row["tokenUsageSource"].as_str() == Some("estimated");
    let estimate = integer(&row["estimatedInputTokens"]);
    Ok(Metric {
        schema: "deepscientist.math.proof-run-metrics.v1",
        run_identity: row["runIdentity"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&run_id)
            .into(),
        run_id,
        problem_id,
        benchmark_method,
        repetition,
        infrastructure_failure,
        verified_solve,
        evaluable,
        right_censored,
        evaluation_disposition: if evaluable {
            "evaluable"
        } else if right_censored {
            "right_censored"
        } else {
            "unavailable"
        },
        censor_reason: (!evaluable).then(|| {
            r["error_code"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or(status)
                .unwrap_or("missing_terminal_result")
                .to_owned()
        }),
        elapsed_ms,
        time_to_proof_ms: proof.filter(|_| verified_solve),
        right_censored_elapsed_ms: elapsed_ms.filter(|_| right_censored),
        tokens_to_proof: total.filter(|_| verified_solve && !estimated),
        token_usage_source: if total.is_some() {
            Some(if estimated { "estimated" } else { "provider" })
        } else {
            estimate.map(|_| "estimated")
        },
        estimated_input_tokens: estimate.filter(|n| *n >= 0),
        verifier_failure: match verifier {
            Some("failed") => Some(true),
            Some("passed") => Some(false),
            _ => None,
        },
        evaluator_failure: match evaluator {
            Some("failed" | "error" | "timeout" | "interrupted") => Some(true),
            Some("passed") => Some(false),
            _ => None,
        },
    })
}

fn average(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}
fn distribution(mut xs: Vec<f64>) -> (Option<f64>, Option<f64>, Option<f64>) {
    let mean = average(&xs);
    if xs.is_empty() {
        return (None, None, None);
    }
    xs.sort_by(f64::total_cmp);
    let q = |p| {
        let pos: f64 = (xs.len() - 1) as f64 * p;
        let a = xs[pos.floor() as usize];
        let b = xs[pos.ceil() as usize];
        a + (b - a) * pos.fract()
    };
    (mean, Some(q(0.5)), Some(q(0.75) - q(0.25)))
}

fn summary(runs: &[&Metric]) -> Result<Value, String> {
    let valid = runs.iter().filter(|r| r.evaluable).count();
    let solved = runs.iter().filter(|r| r.verified_solve).count();
    let censored = runs.iter().filter(|r| r.right_censored).count();
    let n = valid as f64;
    let p = if valid == 0 { 0.0 } else { solved as f64 / n };
    let (lower, upper) = if valid == 0 {
        (0.0, 0.0)
    } else {
        let z = 1.96;
        let denominator = 1.0 + z * z / n;
        let center = (p + z * z / (2.0 * n)) / denominator;
        let radius = (z / denominator) * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
        ((center - radius).max(0.0), (center + radius).min(1.0))
    };
    let (time, median_time, iqr_time) =
        distribution(runs.iter().filter_map(|r| r.time_to_proof_ms).collect());
    let (tokens, median_tokens, iqr_tokens) = distribution(
        runs.iter()
            .filter_map(|r| r.tokens_to_proof.map(|t| t as f64))
            .collect(),
    );
    let elapsed = average(
        &runs
            .iter()
            .filter_map(|r| r.right_censored_elapsed_ms)
            .collect::<Vec<_>>(),
    );
    if [time, tokens, elapsed]
        .into_iter()
        .flatten()
        .any(|n| !n.is_finite())
    {
        return Err("math_runtime_invalid_json".into());
    }
    let rate = |f: fn(&Metric) -> Option<bool>| {
        let (yes, n) = runs
            .iter()
            .filter_map(|r| f(r))
            .fold((0, 0), |(yes, n), v| (yes + usize::from(v), n + 1));
        (n, (n != 0).then(|| yes as f64 / n as f64))
    };
    let (verifier_n, verifier_rate) = rate(|r| r.verifier_failure);
    let (evaluator_n, evaluator_rate) = rate(|r| r.evaluator_failure);
    Ok(json!({
        "totalRuns": runs.len(), "evaluableRuns": valid, "rightCensoredRuns": censored,
        "unavailableRuns": runs.len()-valid-censored, "verifiedSolves": solved, "verifiedSolveRate": p,
        "verifiedSolveConfidenceInterval":{"lower":lower,"upper":upper,"level":0.95},
        "averageTimeToProofMs":time,"medianTimeToProofMs":median_time,"iqrTimeToProofMs":iqr_time,
        "rightCensoredElapsedMs":elapsed,
        "averageTokensToProof":tokens,"medianTokensToProof":median_tokens,"iqrTokensToProof":iqr_tokens,
        "verifierFailureRate":verifier_rate,"evaluatorFailureRate":evaluator_rate,
        "observedVerifierRuns":verifier_n,"observedEvaluatorRuns":evaluator_n,"excludedRuns":runs.len()-valid
    }))
}

fn pair(runs: &[Metric], control: &str, treatment: &str) -> Value {
    let treatments: HashMap<_, _> = runs
        .iter()
        .filter(|r| r.benchmark_method == treatment)
        .map(|r| ((r.problem_id.as_str(), r.repetition), r))
        .collect();
    let (mut trials, mut censored, mut infra, mut unavailable) = (0, 0, 0, 0);
    let (mut both, mut neither, mut left_only, mut right_only) = (0, 0, 0, 0);
    // Keep first observation order for the same floating-point reduction as the stored reports.
    let mut problems = Vec::<(usize, usize, usize)>::new();
    let mut indices = HashMap::new();
    for left in runs.iter().filter(|r| r.benchmark_method == control) {
        let Some(right) = treatments.get(&(left.problem_id.as_str(), left.repetition)) else {
            continue;
        };
        trials += 1;
        if left.right_censored || right.right_censored {
            censored += 1;
            continue;
        }
        if left.infrastructure_failure || right.infrastructure_failure {
            infra += 1;
            continue;
        }
        if !left.evaluable || !right.evaluable {
            unavailable += 1;
            continue;
        }
        let index = *indices.entry(&left.problem_id).or_insert_with(|| {
            problems.push((0, 0, 0));
            problems.len() - 1
        });
        let (l, r, n) = &mut problems[index];
        *l += usize::from(left.verified_solve);
        *r += usize::from(right.verified_solve);
        *n += 1;
        match (left.verified_solve, right.verified_solve) {
            (true, true) => both += 1,
            (true, false) => left_only += 1,
            (false, true) => right_only += 1,
            (false, false) => neither += 1,
        }
    }
    let diff = (!problems.is_empty()).then(|| {
        problems
            .iter()
            .map(|&(l, r, n)| r as f64 / n as f64 - l as f64 / n as f64)
            .sum::<f64>()
            / problems.len() as f64
    });
    json!({"controlMethod":control,"treatmentMethod":treatment,"matchedTrials":trials,"matchedProblems":problems.len(),
        "rightCensoredPairs":censored,"infrastructurePairs":infra,"unavailablePairs":unavailable,
        "controlOnlySolved":left_only,"treatmentOnlySolved":right_only,"bothSolved":both,"neitherSolved":neither,
        "problemWeightedSolveRateDifference":diff})
}

// The historical format sorts keys as UTF-16 and then uses JSON.stringify, which
// enumerates array-index keys first and formats doubles according to ECMAScript.
fn canonical(v: &Value, out: &mut String) {
    fn js_index(s: &str) -> Option<u32> {
        let n = s.parse::<u32>().ok()?;
        (n != u32::MAX && n.to_string() == s).then_some(n)
    }
    match v {
        Value::Object(m) => {
            let mut entries: Vec<_> = m.iter().collect();
            entries.sort_by(|(a, _), (b, _)| match (js_index(a), js_index(b)) {
                (Some(l), Some(r)) => l.cmp(&r),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => a.encode_utf16().cmp(b.encode_utf16()),
            });
            out.push('{');
            for (i, (key, value)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap());
                out.push(':');
                canonical(value, out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(v, out);
            }
            out.push(']');
        }
        Value::Number(n) => out.push_str(&js_number(n.as_f64().unwrap())),
        _ => out.push_str(&v.to_string()),
    }
}

fn build(data: Value, flags: &Flags, at: u64) -> Result<Value, String> {
    let mut seen = HashSet::new();
    let problems: Vec<_> = required(flags, "problem-ids")?
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty() && seen.insert(*id))
        .collect();
    let repetitions = required(flags, "repetitions")?;
    let radix = [("0x", 16), ("0b", 2), ("0o", 8)]
        .into_iter()
        .find(|(p, _)| repetitions.to_ascii_lowercase().starts_with(p));
    let repetitions = match radix {
        Some((_, r)) => u64::from_str_radix(&repetitions[2..], r)
            .ok()
            .map(|n| n as f64),
        None => repetitions.parse::<f64>().ok(),
    }
    .and_then(safe_int)
    .filter(|n| *n >= 1 && !problems.is_empty())
    .ok_or("--problem-ids and --repetitions must describe a nonempty slate")?;
    let slate = json!({"problemIds":problems,"repetitions":repetitions,"benchmarkId":required(flags,"benchmark-id")?,
        "benchmarkCommit":required(flags,"benchmark-commit")?, "catalogHash":required(flags,"catalog-hash")?,
        "randomSeed":required(flags,"random-seed")?});
    let rows = match &data {
        Value::Array(rows) => rows,
        Value::Object(m) => m
            .get("runs")
            .and_then(Value::as_array)
            .ok_or("runs must be an array")?,
        _ => return Err("input must be an object".into()),
    };
    let runs = rows
        .iter()
        .enumerate()
        .map(|(i, v)| metric(v, i))
        .collect::<Result<Vec<_>, _>>()?;
    let mut trials = HashSet::new();
    let mut methods = BTreeMap::<&str, Vec<&Metric>>::new();
    for r in &runs {
        if !seen.contains(r.problem_id.as_str()) || r.repetition > repetitions {
            return Err("math_proof_run_outside_slate".into());
        }
        if !trials.insert((&r.problem_id, &r.benchmark_method, r.repetition)) {
            return Err("math_proof_run_duplicate_repetition".into());
        }
        methods.entry(&r.benchmark_method).or_default().push(r);
    }
    let by_method = methods
        .into_iter()
        .map(|(m, rs)| Ok((m.to_owned(), summary(&rs)?)))
        .collect::<Result<Map<String, Value>, String>>()?;
    let optional = |key| {
        if flags.contains_key(key) {
            required(flags, key).map(Some)
        } else {
            Ok(None)
        }
    };
    let comparisons = match (optional("control-method")?, optional("treatment-method")?) {
        (Some(c), Some(t)) => vec![pair(&runs, c, t)],
        _ => vec![],
    };
    let mut report = summary(&runs.iter().collect::<Vec<_>>())?;
    report.as_object_mut().unwrap().extend(json!({"schema":"deepscientist.math.proof-run-report.v1","generatedAt":at,
        "byMethod":by_method,"runs":runs,"slate":slate,"sourceLedgerRevision":optional("source-ledger-revision")?,
        "sourceIndexHash":optional("source-index-hash")?,"generatorVersion":optional("generator-version")?.unwrap_or("math-proof-run-report.v1"),
        "pairedComparisons":comparisons}).as_object().unwrap().clone());
    let mut bytes = String::new();
    canonical(&report, &mut bytes);
    report["reportHash"] = json!(format!("{:x}", Sha256::digest(bytes.as_bytes())));
    Ok(report)
}

pub fn run(args: &[String]) -> Result<(), String> {
    let opts = flags(args)?;
    if opts.contains_key("help") {
        println!("{USAGE}");
        return Ok(());
    }
    let input = required(&opts, "input")?;
    let output = Path::new(required(&opts, "output")?);
    let absolute = std::path::absolute(output).map_err(|e| e.to_string())?;
    let mut output = std::path::PathBuf::new();
    for c in absolute.components() {
        if c == std::path::Component::ParentDir {
            output.pop();
        } else {
            output.push(c);
        }
    }
    let data = fs::read(input).map_err(|e| format!("{input}: {e}"))?;
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_millis() as u64;
    let report = build(
        serde_json::from_slice(&data).map_err(|e| e.to_string())?,
        &opts,
        at,
    )?;
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&output)
        .map_err(|e| format!("{}: {e}", output.display()))?;
    serde_json::to_writer_pretty(&mut file, &report).map_err(|e| e.to_string())?;
    file.write_all(b"\n")
        .and_then(|_| file.sync_all())
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        json!({"output":output,"reportHash":report["reportHash"],"totalRuns":report["totalRuns"]})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Value, Flags) {
        let data = serde_json::from_str(include_str!("../tests/summarize-receipts.json")).unwrap();
        let flags = flags(&"--benchmark-id fixture --benchmark-commit abc --catalog-hash xyz --random-seed 42 --problem-ids p1,p2,p3,p4 --repetitions 1 --control-method control --treatment-method treatment"
            .split_whitespace().map(str::to_string).collect::<Vec<_>>()).unwrap();
        (data, flags)
    }

    #[test]
    fn matches_historical_report_including_hash() {
        let (data, flags) = fixture();
        let r = build(data, &flags, 1).unwrap();
        assert_eq!(r["verifiedSolves"], 2);
        assert_eq!(r["evaluableRuns"], 5);
        assert_eq!(r["runs"][3]["tokensToProof"], Value::Null);
        assert_eq!(r["pairedComparisons"][0]["rightCensoredPairs"], 1);
        // Generated by buildMathProofRunReportFromJson on this same fixture at t=1.
        assert_eq!(
            r["reportHash"],
            "1d8edcafd959368f14908f10d66523aa89720ab797f72f26bf8aaf48e9eb15dc"
        );
    }

    #[test]
    fn rejects_invalid_or_duplicate_trials() {
        let (data, flags) = fixture();
        let row = &data["runs"][0];
        assert_eq!(
            build(json!([row, row]), &flags, 1).unwrap_err(),
            "math_proof_run_duplicate_repetition"
        );
        let mut row = row.clone();
        row["problemId"] = json!("outside");
        assert_eq!(
            build(json!([row]), &flags, 1).unwrap_err(),
            "math_proof_run_outside_slate"
        );
        row["verifierStatus"] = json!("absent");
        assert!(
            build(json!([row]), &flags, 1)
                .unwrap_err()
                .contains("verifierStatus is invalid")
        );
    }

    #[test]
    fn creates_private_report_once() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("reports/output.json");
        let (_, mut opts) = fixture();
        opts.insert(
            "input".into(),
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/summarize-receipts.json").into(),
        );
        opts.insert("output".into(), output.to_str().unwrap().into());
        let args: Vec<_> = opts
            .into_iter()
            .flat_map(|(k, v)| [format!("--{k}"), v])
            .collect();
        run(&args).unwrap();
        let first = fs::read(&output).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&output).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(run(&args).is_err());
        assert_eq!(fs::read(output).unwrap(), first);
    }
}
