//! Offline evaluation preparation and scoring, with blind case files and frozen provenance.
mod review;
use crate::{
    build,
    report_flags::{Flags, flags, required},
};
use serde_json::{Value, json};
use std::path::Path;
use theoremos_library::{formal_eval, io};
type Result<T> = std::result::Result<T, String>;
const PREPARE: &[&str] = &[
    "input",
    "format",
    "provenance",
    "validation-percent",
    "split-seed",
    "source-split",
];
const SCORE: &[&str] = &["decisions", "adjudications"];
const REVIEW: &[&str] = &[
    "run-directory",
    "execution",
    "replay",
    "environment",
    "protocol",
    "model",
    "effort",
    "profile",
    "codex",
    "harness",
    "harness-profile",
    "harness-executable",
    "build-manifest",
];
fn prepare(f: &Flags<'_>, directory: &Path, root: &Path) -> Result<Value> {
    let path = io::resolve(Path::new(required(f, "provenance")?))?;
    let provenance: Value =
        serde_json::from_str(&io::text(&path, 64 << 10)?).map_err(|e| e.to_string())?;
    let format = required(f, "format")?;
    if !matches!(format, "proofnetverif" | "normalized") {
        return Err("--format must be proofnetverif or normalized".into());
    }
    let mut options = json!({"directory":directory,"inputFile":required(f,"input")?,"format":format,"provenance":provenance});
    if let Some(&value) = f.get("validation-percent") {
        let n = value
            .parse::<u8>()
            .ok()
            .filter(|&n| (1..=99).contains(&n) && n.to_string() == value)
            .ok_or("--validation-percent must be an integer from 1 to 99")?;
        options["validationPercent"] = n.into();
    }
    if let Some(&value) = f.get("source-split") {
        if !matches!(value, "validation" | "test") {
            return Err("--source-split must be validation or test".into());
        }
        options["sourceSplit"] = value.into();
    }
    if f.contains_key("split-seed") {
        options["splitSeed"] = required(f, "split-seed")?.into()
    }
    formal_eval::prepare(&options, root)
}
pub fn supports(args: &[String]) -> bool {
    let options = [
        &["phase", "directory", "output"][..],
        PREPARE,
        SCORE,
        REVIEW,
    ]
    .concat();
    let Ok(f) = flags(args, &options) else {
        return true;
    };
    if f.get("phase") != Some(&"review") {
        return true;
    }
    review::supports(&f)
}
pub fn run(args: &[String]) -> Result<u8> {
    let common = ["phase", "directory", "output"];
    let allowed = [common.as_slice(), PREPARE, SCORE, REVIEW].concat();
    let f = flags(args, &allowed)?;
    if f.contains_key("help") {
        print!("{}", include_str!("help.txt"));
        return Ok(0);
    }
    let phase = required(&f, "phase")?;
    let allowed = match phase {
        "prepare" => PREPARE,
        "score" => SCORE,
        "review" => REVIEW,
        _ => return Err("Unknown formalization evaluation phase.".into()),
    };
    for k in f.keys() {
        if !common.contains(k) && !allowed.contains(k) {
            return Err(format!("--{k} is not valid for --phase {phase}"));
        }
    }
    let root = build::native_root().map_err(|e| e.to_string())?;
    let directory = io::absolute(Path::new(required(&f, "directory")?))?;
    let run = if phase == "review" {
        Some(io::absolute(Path::new(required(&f, "run-directory")?))?)
    } else {
        None
    };
    let output = f
        .get("output")
        .map(|_| required(&f, "output").and_then(|v| io::resolve(Path::new(v))))
        .transpose()?;
    if let Some(path) = &output {
        if path.starts_with(&root)
            || path.starts_with(&directory)
            || run.as_ref().is_some_and(|r| path.starts_with(r))
        {
            return Err("formalization_eval_report_must_be_external".into());
        }
        if path.exists() {
            return Err("formalization_eval_report_exists".into());
        }
        if path.parent().is_none_or(|p| !p.is_dir()) {
            return Err("formalization_eval_report_parent_missing".into());
        }
    }
    let (report, code) = match phase {
        "prepare" => (prepare(&f, &directory, &root)?, 0),
        "score" => {
            let prepared = formal_eval::read(&directory, &root)?;
            let path = Path::new(required(&f, "decisions")?);
            let annotations = if f.contains_key("adjudications") {
                Some(Path::new(required(&f, "adjudications")?))
            } else {
                None
            };
            (formal_eval::score(&prepared, path, annotations)?, 0)
        }
        _ if review::supports(&f) => review::run(&f, &directory, &root, run.as_deref().unwrap())?,
        _ => return Err("Use the package CLI entry for evaluation review.".into()),
    };
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n";
    if let Some(path) = output {
        formal_eval::frozen(&path, &text)?
    }
    print!("{text}");
    Ok(code)
}
