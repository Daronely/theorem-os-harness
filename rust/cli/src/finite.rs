//! Exhaustive replay of a supplied Boolean CNF; this is advisory, never a Lean receipt.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

const INPUT_BYTES: usize = 1_000_000;
const HELP: &str = r#"Usage: theorem-os check-finite (--input FILE | --json JSON) [--witnesses N]
Schema: {"schema":"theorem-os.finite-boolean-cnf.v1","variables":["A"],"fixed":[],"clauses":[[{"variable":"A","value":true}]]}.
Each clause requires at least one literal to match; all clauses must hold. Empty clauses are false; an empty clause set is true.
Returns canonical data and raw-input digests, exact assignment/witness counts and bounded complete assignments.
Results concern only the supplied constraints and remain advisory; they do not check their translation from a theorem or grant proof acceptance.
Limits: {"variables":64,"freeVariables":20,"clauses":4096,"literalsPerClause":64,"literalEvaluations":20000000,"witnesses":64,"inputBytes":1000000}. Unsupported enumeration sizes are inconclusive. No wall-clock cutoff."#;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Literal {
    variable: String,
    value: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cnf {
    schema: String,
    variables: Vec<String>,
    #[serde(default)]
    fixed: Vec<Literal>,
    clauses: Vec<Vec<Literal>>,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn valid_name(name: &str) -> bool {
    let b = name.as_bytes();
    (1..=64).contains(&b.len())
        && b[0].is_ascii_alphabetic()
        && b[1..]
            .iter()
            .all(|x| x.is_ascii_alphanumeric() || *x == b'_')
}

fn witness_limit(text: &str) -> Result<usize, String> {
    let n = text.trim();
    let value = match n.get(..2) {
        Some("0x" | "0X") => u64::from_str_radix(&n[2..], 16).ok().map(|n| n as f64),
        Some("0o" | "0O") => u64::from_str_radix(&n[2..], 8).ok().map(|n| n as f64),
        Some("0b" | "0B") => u64::from_str_radix(&n[2..], 2).ok().map(|n| n as f64),
        _ if n.is_empty() => Some(0.0),
        _ => n.parse::<f64>().ok(),
    };
    value
        .filter(|n| n.fract() == 0.0 && (0.0..=64.0).contains(n))
        .map(|n| n as usize)
        .ok_or_else(|| "math_finite_witness_limit_invalid".into())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    schema: &'static str,
    trust: &'static str,
    scope: &'static str,
    method: &'static str,
    input: Cnf,
    input_digest: String,
    variable_count: usize,
    free_variable_count: i32,
    constraint_count: usize,
    assignments_planned: u128,
    verdict: &'static str,
    assignments_checked: u64,
    satisfying_count: Option<usize>,
    witnesses: Vec<Value>,
    complete: bool,
    witnesses_complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    source_digest: String,
}

fn evaluate(text: &str, limit: &str) -> Result<(Report, u8), String> {
    if text.len() > INPUT_BYTES {
        return Err("math_finite_input_too_large".into());
    }
    // JSON.parse collapses duplicate object keys before schema validation.
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    if !value.is_object() {
        return Err("math_finite_constraints_invalid: expected object".into());
    }
    let literal_values = value["fixed"].as_array().into_iter().flatten().chain(
        value["clauses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .flatten(),
    );
    if literal_values.into_iter().any(|v| !v.is_object()) {
        return Err("math_finite_constraints_invalid: literal must be an object".into());
    }
    let input: Cnf = serde_json::from_value(value)
        .map_err(|e| format!("math_finite_constraints_invalid: {e}"))?;
    if input.schema != "theorem-os.finite-boolean-cnf.v1"
        || input.variables.len() > 64
        || input.fixed.len() > 64
        || input.clauses.len() > 4096
        || input.clauses.iter().any(|clause| clause.len() > 64)
        || !input.variables.iter().all(|s| valid_name(s))
    {
        return Err("math_finite_constraints_invalid: invalid schema, name or array length".into());
    }
    let limit = witness_limit(limit)?;
    let invalid =
        || "math_finite_constraints_invalid: duplicate or undeclared variable".to_string();
    let index: HashMap<&str, usize> = input
        .variables
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    if index.len() != input.variables.len() {
        return Err(invalid());
    }
    let mut fixed = vec![None; index.len()];
    for lit in &input.fixed {
        let &i = index.get(lit.variable.as_str()).ok_or_else(invalid)?;
        if fixed[i].replace(lit.value).is_some() {
            return Err(invalid());
        }
    }

    // Two bit fields represent each clause: matching a positive bit or clearing a
    // negative bit satisfies it. Mask order follows the *declared* free-variable order.
    let mut nfree = 0;
    let bits: Vec<u64> = fixed
        .iter()
        .map(|v| {
            if v.is_some() {
                0
            } else {
                let b = 1 << nfree;
                nfree += 1;
                b
            }
        })
        .collect();
    let mut clauses = Vec::new();
    let mut cost = 0usize;
    for clause in &input.clauses {
        cost += clause.len().max(1);
        let (mut yes, mut no, mut satisfied) = (0, 0, false);
        for lit in clause {
            let &i = index.get(lit.variable.as_str()).ok_or_else(invalid)?;
            match fixed[i] {
                Some(v) => satisfied |= v == lit.value,
                None if lit.value => yes |= bits[i],
                None => no |= bits[i],
            }
        }
        if !satisfied {
            clauses.push((yes, no));
        }
    }
    let mut canonical = serde_json::to_value(&input).map_err(|e| e.to_string())?;
    canonical.sort_all_objects();
    let input_digest = digest(canonical.to_string().as_bytes());
    // The wire format was defined by JavaScript's JSON number serialization. In
    // particular the decimal spelling above 2^53 need not be the exact integer.
    let planned = ryu_js::Buffer::new()
        .format(2_f64.powi(nfree))
        .parse::<u128>()
        .map_err(|e| e.to_string())?;
    let complete = nfree <= 20 && (1usize << nfree) * cost <= 20_000_000;
    let mut checked = 0;
    let mut count = 0;
    let mut witnesses = Vec::new();
    if complete {
        checked = 1u64 << nfree;
        for mask in 0..checked {
            if !clauses
                .iter()
                .all(|&(pos, neg)| (pos & mask) | (neg & !mask) != 0)
            {
                continue;
            }
            count += 1;
            if witnesses.len() < limit {
                let witness: Map<String, Value> = input
                    .variables
                    .iter()
                    .enumerate()
                    .map(|(i, k)| {
                        (
                            k.clone(),
                            Value::Bool(fixed[i].unwrap_or(mask & bits[i] != 0)),
                        )
                    })
                    .collect();
                witnesses.push(Value::Object(witness));
            }
        }
    }
    let verdict = if !complete {
        "unsupported"
    } else if count == 0 {
        "unsatisfiable"
    } else {
        "satisfiable"
    };
    let result = Report {
        schema: "theorem-os.finite-boolean-check.v1",
        trust: "advisory",
        scope: "supplied-boolean-cnf-only",
        method: "exhaustive-enumeration-v1",
        variable_count: index.len(),
        constraint_count: input.clauses.len(),
        free_variable_count: nfree,
        input,
        input_digest,
        source_digest: digest(text.as_bytes()),
        verdict,
        assignments_planned: planned,
        assignments_checked: checked,
        satisfying_count: complete.then_some(count),
        witnesses_complete: complete && count == witnesses.len(),
        witnesses,
        complete,
        reason: (!complete).then_some("enumeration-size-exceeds-declared-limit"),
    };
    Ok((result, if complete { 0 } else { 2 }))
}

fn identity(m: &Metadata) -> (u64, u64, u64, u32, i64, i64, i64, i64) {
    (
        m.dev(),
        m.ino(),
        m.len(),
        m.mode(),
        m.mtime(),
        m.mtime_nsec(),
        m.ctime(),
        m.ctime_nsec(),
    )
}

pub(crate) fn read_input(path: &str, max: usize) -> Result<String, String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| e.to_string())?;
    let before = file.metadata().map_err(|e| e.to_string())?;
    if !before.is_file() || before.nlink() != 1 {
        return Err("math_runtime_integrity".into());
    }
    if before.len() > max as u64 {
        return Err("math_runtime_file_too_large".into());
    }
    let mut text = String::new();
    (&mut file)
        .take(max as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > max {
        return Err("math_runtime_file_too_large".into());
    }
    let after = file.metadata().map_err(|e| e.to_string())?;
    let current = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if identity(&before) != identity(&after)
        || identity(&before) != identity(&current)
        || current.nlink() != 1
    {
        return Err("math_runtime_integrity".into());
    }
    // readMathText uses TextDecoder, which consumes an initial UTF-8 BOM for file inputs.
    if text.starts_with('\u{feff}') {
        text.drain(..3);
    }
    Ok(text)
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut args = args.iter().map(String::as_str).peekable();
    if args.peek() == Some(&"check-finite") {
        args.next();
    }
    let (mut input, mut json, mut limit, mut help) = (None, None, "16", false);
    while let Some(arg) = args.next() {
        if arg == "--help" {
            help = true;
            continue;
        }
        if arg == "--" && args.peek().is_none() {
            break;
        }
        let (name, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(name, "--input" | "--json" | "--witnesses") {
            return Err(format!("Unexpected argument '{arg}'"));
        }
        let val = inline
            .or_else(|| args.next().filter(|v| !v.starts_with('-')))
            .ok_or_else(|| format!("Missing value for {name}"))?;
        match name {
            "--input" => input = Some(val),
            "--json" => json = Some(val),
            _ => limit = val,
        }
    }
    if help {
        println!("{HELP}");
        return Ok(0);
    }
    let source = match (
        input.filter(|s| !s.is_empty()),
        json.filter(|s| !s.is_empty()),
    ) {
        (Some(path), None) => read_input(path, INPUT_BYTES)?,
        (None, Some(raw)) => raw.to_owned(),
        _ => return Err("Supply exactly one of --input or --json".into()),
    };
    let (report, status) = evaluate(&source, limit)?;
    println!(
        "{}",
        serde_json::to_string(&report).map_err(|e| e.to_string())?
    );
    Ok(status)
}
