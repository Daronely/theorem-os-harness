//! Freeze blinded reviewer inputs, verify their private source identities and score saved decisions.
mod cases;
pub mod isolation;
pub mod review_state;
pub mod role_workspace;
mod score;
pub mod structured;
use crate::{catalog::hash, io, knowledge::schema::parse_root};
pub use score::score;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use theoremos_lean::configuration::canonical_json;
type Result<T> = std::result::Result<T, String>;
const MAX_BYTES: usize = 64 << 20;
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn digest(v: &Value) -> String {
    hash(&canonical_json(v))
}
fn schema(name: &str, v: &Value) -> Result<Value> {
    parse_root(name, v).ok_or_else(|| format!("formalization_eval_invalid:{name}"))
}
fn decoded(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}
pub(crate) fn refinement(kind: &str, v: &Value) -> bool {
    match kind {
        "source" => !text(v)
            .bytes()
            .any(|b| matches!(b,0..=8|11..=12|14..=31|127)),
        "decisions" => (v["origin"]["kind"] == "model") == v["origin"].get("model").is_some(),
        "observation" => {
            if v["compileStatus"] == "unknown" {
                return v.get("compilation").is_none();
            }
            let c = &v["compilation"];
            !c.is_null()
                && (!c["exitCode"].is_null() || c["timedOut"] == true)
                && (v["compileStatus"] == "pass")
                    == (c["exitCode"].as_f64() == Some(0.) && c["timedOut"] == false)
        }
        _ => false,
    }
}
fn external(path: &Path, root: &Path) -> Result<PathBuf> {
    let path = io::resolve(path)?;
    if path.starts_with(root) || root.starts_with(&path) {
        return Err("formalization_eval_directory_must_be_external".into());
    }
    Ok(path)
}
pub fn frozen(file: &Path, bytes: &str) -> Result<()> {
    io::canonical(file)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o400)
        .custom_flags(libc::O_NOFOLLOW)
        .open(file)
        .map_err(|e| e.to_string())?;
    f.write_all(bytes.as_bytes())
        .and_then(|()| f.sync_all())
        .map_err(|e| e.to_string())
}
fn write_json(file: &Path, v: &Value) -> Result<()> {
    frozen(file, &(canonical_json(v) + "\n"))
}

pub struct Prepared {
    pub directory: PathBuf,
    pub bundle: Value,
    pub digest: String,
    pub inputs: HashMap<String, Value>,
}
pub fn prepare(options: &Value, root: &Path) -> Result<Value> {
    let options = schema("evalOptions", options)?;
    let dir = external(Path::new(text(&options["directory"])), root)?;
    if dir.try_exists().map_err(|e| e.to_string())? {
        return Err("formalization_eval_directory_exists".into());
    }
    let input = io::resolve(Path::new(text(&options["inputFile"])))?;
    if input.starts_with(&dir) {
        return Err("formalization_eval_source_inside_output".into());
    }
    let generated = ["validationPercent", "splitSeed"]
        .iter()
        .any(|&k| options.get(k).is_some());
    let config = if options["format"] == "normalized" {
        if generated || options.get("sourceSplit").is_some() {
            return Err("formalization_eval_normalized_split_is_explicit".into());
        }
        json!({"method":"explicit-source-family"})
    } else if let Some(split) = options.get("sourceSplit") {
        if generated {
            return Err("formalization_eval_upstream_split_conflicts".into());
        }
        json!({"method":"supplied-upstream","split":split})
    } else {
        json!({"method":"sha256-source-family","seed":options["splitSeed"].as_str().unwrap_or("theorem-os-formalization-eval-v1"),
        "validationPercent":options["validationPercent"].as_u64().unwrap_or(20)})
    };
    let source = io::text(&input, MAX_BYTES)?;
    let records = cases::parse(&source, &options["format"], &options["provenance"], &config)?;
    let index = cases::index(&records);
    let created = chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let hash = hash(&source);
    let bundle = json!({"schema":"theorem-os.formalization-evaluation-bundle.v1","createdAt":created,"modelInvoked":false,
        "format":options["format"],"provenance":options["provenance"],"sourceSha256":hash,"sourceBytes":source.len(),"sourceRows":records.len(),
        "splitConfiguration":config,"reviewIndexDigest":digest(&index),"cases":records.iter().map(|r| &r.metadata).collect::<Vec<_>>()});
    let mkdir = |path: &Path, recursive| {
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(recursive)
            .create(path)
            .map_err(|e| e.to_string())
    };
    mkdir(
        dir.parent()
            .ok_or("formalization_eval_directory_must_be_external")?,
        true,
    )?;
    mkdir(&dir, false)?;
    mkdir(&dir.join("private"), false)?;
    mkdir(&dir.join("review/inputs"), true)?;
    frozen(&dir.join("private/source.jsonl"), &source)?;
    write_json(&dir.join("private/manifest.json"), &bundle)?;
    write_json(&dir.join("review/index.json"), &index)?;
    for r in &records {
        write_json(
            &dir.join("review").join(text(&r.metadata["inputFile"])),
            &r.input,
        )?
    }
    let validation = records
        .iter()
        .filter(|r| r.metadata["split"] == "validation")
        .count();
    Ok(
        json!({"schema":"theorem-os.formalization-evaluation-prepared.v1","directory":dir,"modelInvoked":false,"bundleDigest":digest(&bundle),
        "reviewerIndex":dir.join("review/index.json"),"sourceSha256":hash,"totalCases":records.len(),"splitConfiguration":config,
        "splits":{"validation":validation,"test":records.len()-validation},
        "sourceFamilies":records.iter().map(|r|text(&r.metadata["splitGroupSha256"])).collect::<HashSet<_>>().len()}),
    )
}
pub fn read(directory: &Path, root: &Path) -> Result<Prepared> {
    let directory = external(directory, root)?;
    let read = |relative: &str, limit| -> Result<String> {
        let file = directory.join(relative);
        io::canonical(&file)?;
        if fs::symlink_metadata(&file)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o222
            != 0
        {
            return Err("formalization_eval_bundle_not_frozen".into());
        }
        io::text(&file, limit)
    };
    let bundle = schema(
        "evalBundle",
        &decoded(&read("private/manifest.json", 128 << 20)?)?,
    )?;
    let source = read("private/source.jsonl", MAX_BYTES)?;
    if bundle["sourceSha256"] != hash(&source)
        || bundle["sourceBytes"].as_f64() != Some(source.len() as f64)
    {
        return Err("formalization_eval_source_changed".into());
    }
    let records = cases::parse(
        &source,
        &bundle["format"],
        &bundle["provenance"],
        &bundle["splitConfiguration"],
    )?;
    if bundle["sourceRows"].as_f64() != Some(records.len() as f64)
        || !bundle["cases"]
            .as_array()
            .unwrap()
            .iter()
            .eq(records.iter().map(|r| &r.metadata))
    {
        return Err("formalization_eval_metadata_changed".into());
    }
    let index = schema(
        "evalIndex",
        &decoded(&read("review/index.json", 16 << 20)?)?,
    )?;
    if bundle["reviewIndexDigest"] != digest(&index) || index != cases::index(&records) {
        return Err("formalization_eval_index_changed".into());
    }
    let mut inputs = HashMap::new();
    for r in records {
        let relative = format!("review/{}", text(&r.metadata["inputFile"]));
        let saved = schema("evalInput", &decoded(&read(&relative, 1 << 20)?)?)?;
        if saved != r.input || digest(&saved) != r.metadata["inputDigest"] {
            return Err("formalization_eval_reviewer_input_changed".into());
        }
        inputs.insert(text(&saved["caseId"]).to_owned(), saved);
    }
    Ok(Prepared {
        directory,
        digest: digest(&bundle),
        bundle,
        inputs,
    })
}
